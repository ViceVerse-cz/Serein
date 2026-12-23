//! User settings modal in Discord's layout: a sidebar of pages on the left, the selected page
//! on the right, and a round close control with its Escape hint.
use crate::{MessagingUi, design, i18n::Language, icons};
use client_core::State;
use egui::RichText;

#[derive(Default)]
pub(super) struct Settings {
	pub open: bool,
	page: Page,
	query: String,
	language_time_format: Option<(model::TimeFormat, Language)>,
	pub(super) editor: crate::profile_edit::Editor,
	/// Sections of the open page, for the sidebar.
	outline: crate::settings_page::Outline,
	pub(super) messaging_permissions: crate::messaging_permissions::Navigation,
	pub(super) games: crate::registered_games::Page,
}

/// Keep the English aliases searchable independently of the active UI language.
struct PageQuery {
	language: Language,
	english: String,
	turkish: Option<String>,
}

impl PageQuery {
	fn new(raw: &str, language: Language) -> Self {
		Self {
			language,
			english: raw.to_lowercase(),
			turkish: (language.resolved() == Language::Turkish).then(|| turkish_lowercase(raw)),
		}
	}

	fn matches_local(&self, text: &str) -> bool {
		match &self.turkish {
			Some(query) => turkish_lowercase(text).contains(query),
			None => text.to_lowercase().contains(&self.english),
		}
	}
}

fn turkish_lowercase(text: &str) -> String {
	// Turkish has separate dotted and dotless I pairs; the dotted capital can be decomposed.
	if text.contains(['I', 'İ']) {
		text.replace("I\u{307}", "i")
			.replace('I', "ı")
			.replace('İ', "i")
			.to_lowercase()
	} else {
		text.to_lowercase()
	}
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
	/// The settings people change most, each a shortcut into its own page.
	#[default]
	Quick,
	Account,
	Profile,
	General,
	Network,
	Appearance,
	/// Text size, density and motion.
	Accessibility,
	Chat,
	MessagingPermissions,
	Notifications,
	/// Discord's Registered Games: activity sharing, the current game and Added Games.
	Activity,
	Voice,
	Keybinds,
	/// Display language and clock style.
	LanguageTime,
	Storage,
	Updates,
	Extensions,
	Themes,
}
impl Page {
	/// Every page in sidebar order; the narrow-window page picker lists them the same way.
	const ALL: [Self; 18] = [
		Self::Quick,
		Self::Account,
		Self::Profile,
		Self::Storage,
		Self::MessagingPermissions,
		Self::Notifications,
		Self::Voice,
		Self::Appearance,
		Self::Accessibility,
		Self::Chat,
		Self::LanguageTime,
		Self::Activity,
		Self::General,
		Self::Keybinds,
		Self::Network,
		Self::Updates,
		Self::Themes,
		Self::Extensions,
	];
	/// Sidebar sections: the account first, then how conversations look and sound, then the app
	/// itself, then community add-ons. Profile opens from the card above them, so it is listed
	/// only as a search result.
	const SECTIONS: [(Option<&'static str>, &'static [Self]); 4] = [
		(
			None,
			&[
				Self::Quick,
				Self::Account,
				Self::Profile,
				Self::Storage,
				Self::MessagingPermissions,
				Self::Notifications,
			],
		),
		(
			Some("section-experience"),
			&[
				Self::Voice,
				Self::Appearance,
				Self::Accessibility,
				Self::Chat,
				Self::LanguageTime,
				Self::Activity,
			],
		),
		(
			Some("section-app"),
			&[Self::General, Self::Keybinds, Self::Network, Self::Updates],
		),
		(
			Some("section-customization"),
			&[Self::Themes, Self::Extensions],
		),
	];
	fn icon(self) -> icons::Icon {
		use icons::Icon;
		match self {
			Self::Quick => Icon::Sparkle,
			Self::Account => Icon::User,
			Self::Profile => Icon::Pencil,
			Self::Storage => Icon::Shield,
			Self::MessagingPermissions => Icon::Envelope,
			Self::Notifications => Icon::Bell,
			Self::Voice => Icon::Microphone,
			Self::Appearance => Icon::Palette,
			Self::Accessibility => Icon::Accessibility,
			Self::Chat => Icon::Bubble,
			Self::LanguageTime => Icon::Translate,
			Self::Activity => Icon::GameController,
			Self::General => Icon::Monitor,
			Self::Keybinds => Icon::Keyboard,
			Self::Network => Icon::Globe,
			Self::Updates => Icon::Download,
			Self::Themes => Icon::Image,
			Self::Extensions => Icon::Puzzle,
		}
	}
	/// Pages that lay themselves out: an editor beside its preview, and the add-on galleries.
	fn own_layout(self) -> bool {
		matches!(self, Self::Profile | Self::Themes | Self::Extensions)
	}
	/// The pages that make sense before signing in: how the app looks and starts, its language
	/// and its updates. Everything else needs an account or a session.
	fn signed_out(self) -> bool {
		matches!(
			self,
			Self::Appearance
				| Self::Accessibility
				| Self::LanguageTime
				| Self::General
				| Self::Network
				| Self::Updates
		)
	}
	/// Whether the page is offered: every page when signed in, the few above when not.
	fn offered(self, signed_out: bool) -> bool {
		!signed_out || self.signed_out()
	}
	fn label_key(self) -> &'static str {
		match self {
			Self::Quick => "page-quick",
			Self::Accessibility => "page-accessibility",
			Self::Account => "page-account",
			Self::Profile => "page-profile",
			Self::General => "page-general",
			Self::Network => "page-network",
			Self::LanguageTime => "page-language-time",
			Self::Appearance => "page-appearance",
			Self::Chat => "page-chat",
			Self::MessagingPermissions => "page-messaging-permissions",
			Self::Notifications => "page-notifications",
			Self::Activity => "page-registered-games",
			Self::Voice => "page-voice",
			Self::Keybinds => "page-keybinds",
			Self::Storage => "page-storage",
			Self::Updates => "page-updates",
			Self::Extensions => "page-extensions",
			Self::Themes => "page-themes",
		}
	}
	fn label(self, language: Language) -> String {
		language.text(self.label_key())
	}
	fn description_key(self) -> &'static str {
		match self {
			Self::Quick => "description-quick",
			Self::Accessibility => "description-accessibility",
			Self::Account => "description-account",
			Self::Profile => "description-profile",
			Self::General => "description-general",
			Self::Network => "description-network",
			Self::LanguageTime => "description-language-time",
			Self::Appearance => "description-appearance",
			Self::Chat => "description-chat",
			Self::MessagingPermissions => "description-messaging-permissions",
			Self::Notifications => "description-notifications",
			Self::Activity => "description-registered-games",
			Self::Voice => "description-voice",
			Self::Keybinds => "description-keybinds",
			Self::Storage => "description-storage",
			Self::Updates => "description-updates",
			Self::Extensions => "description-extensions",
			Self::Themes => "description-themes",
		}
	}
	fn description(self, language: Language) -> String {
		language.text(self.description_key())
	}
	fn matches(self, query: &PageQuery) -> bool {
		let keywords = match self {
			Self::Quick => "quick settings common recommended popular basics",
			Self::Accessibility => {
				"accessibility text size font typography import ttf otf zoom scale density compact spacing motion animate animated gifs autoplay smooth scrolling reduce reset"
			}
			Self::Account => "my account profile logout",
			Self::Profile => "profile edit display name about me bio pronouns color colour",
			Self::General => {
				"general windows macos linux login menu bar startup autostart automatically open minimized minimize close tray background title bar caption window buttons decorations borderless tiling graphics gpu adapter render discrete integrated hardware acceleration performance battery vrr variable refresh rate steady refresh rate g-sync gsync freesync adaptive sync flicker flickering steady frame rate fps vsync"
			}
			Self::Network => {
				"network bypass proxy socks socks5 socks5h http https authentication password goodbyedpi dpi sni fragmentation cloudflare warp doh dns environment system"
			}
			Self::Appearance => {
				"appearance customization primary accent hex window effects transparency blur gradient names cosmetics decorations theme dark light system mode layout sidebar width people members member list reset colour color preset"
			}
			Self::Chat => {
				"chat messages media reading hide image links spoiler spoilers blur blurred reveal confirm confirmation external browser scrolling scroll speed trackpad wheel hidden channels channel list reset emoji emojis nitro fake suggestions autocomplete locked emoticons chat box automatically convert timestamps clock times replace find unindent code blocks usernames device indicator authors"
			}
			Self::MessagingPermissions => {
				"messaging permissions spam filters direct messages dm friend requests personalized connected games"
			}
			Self::Notifications => {
				"notifications desktop system alerts overview sounds badges message ring idle away afk timeout lock locked phone mobile push"
			}
			Self::Activity => {
				"game activity playing osu status presence sharing registered games added current game detection detected process program executable rename wrong add hide last played"
			}
			Self::Voice => {
				"voice video camera preview audio microphone speakers devices volume gain noise suppression push to talk confirm switch switching calls call leave join"
			}
			Self::LanguageTime => {
				"language time clock 12 hour 24 hour am pm format locale translation"
			}
			Self::Storage => "data privacy local storage clear cache drafts credentials",
			Self::Updates => {
				"updates auto update release channel production stable nightly download restart version check diagnostics issue bug system info debug"
			}
			Self::Keybinds => {
				"system keybinds keyboard shortcuts custom default formatting navigation"
			}
			Self::Extensions => "extensions plugins shop store catalog import community tools",
			Self::Themes => "themes shop store catalog import community appearance colors",
		};
		keywords.contains(&query.english)
			|| query.matches_local(&self.label(query.language))
			|| query.matches_local(&self.description(query.language))
			|| (self == Self::Accessibility
				&& query.matches_local(
					&query
						.language
						.text("settings-search-accessibility-keywords"),
				))
	}
}

fn gpu_label(language: Language, preference: model::GpuPreference) -> String {
	language.text(match preference {
		model::GpuPreference::Automatic => "gpu-automatic",
		model::GpuPreference::HighPerformance => "gpu-high-performance",
		model::GpuPreference::PowerSaving => "gpu-power-saving",
	})
}

fn graphics_api_label(language: Language, api: model::GraphicsApi) -> String {
	if api == model::GraphicsApi::Automatic {
		language.text("gpu-automatic")
	} else {
		api.label().to_owned()
	}
}

fn gpu_description(language: Language, preference: model::GpuPreference) -> String {
	language.text(match preference {
		model::GpuPreference::Automatic => "gpu-automatic-description",
		model::GpuPreference::HighPerformance => "gpu-high-performance-description",
		model::GpuPreference::PowerSaving => "gpu-power-saving-description",
	})
}

fn network_mode_label(language: Language, mode: model::NetworkBypassMode) -> String {
	language.text(match mode {
		model::NetworkBypassMode::Direct => "network-mode-direct",
		model::NetworkBypassMode::System => "network-mode-system",
		model::NetworkBypassMode::Auto => "network-mode-auto",
		model::NetworkBypassMode::DpiBypass => "network-mode-dpi",
		model::NetworkBypassMode::CloudflareWarp => "network-mode-warp",
		model::NetworkBypassMode::CustomProxy => "network-mode-custom",
	})
}

fn network_mode_description(language: Language, mode: model::NetworkBypassMode) -> String {
	language.text(match mode {
		model::NetworkBypassMode::Direct => "network-mode-direct-description",
		model::NetworkBypassMode::System => "network-mode-system-description",
		model::NetworkBypassMode::Auto => "network-mode-auto-description",
		model::NetworkBypassMode::DpiBypass => "network-mode-dpi-description",
		model::NetworkBypassMode::CloudflareWarp => "network-mode-warp-description",
		model::NetworkBypassMode::CustomProxy => "network-mode-custom-description",
	})
}

fn network_probe_text(probe: Option<&model::network_bypass::Probe>) -> String {
	use model::network_bypass::Probe;
	match probe {
		None => crate::i18n::translate("network-probe-idle"),
		Some(Probe::Checking) => crate::i18n::translate("network-probe-checking"),
		Some(Probe::Direct) => crate::i18n::translate("network-probe-direct"),
		Some(Probe::Dpi(settings)) => crate::i18n::translate_args(
			"network-probe-dpi",
			&[("size", &settings.dpi_chunk_size.to_string())],
		),
		Some(Probe::Warp) => crate::i18n::translate("network-probe-warp"),
		Some(Probe::Failed) => crate::i18n::translate("network-probe-failed"),
	}
}

impl MessagingUi {
	pub(super) fn open_extension_settings(&mut self, view: extensions::AppView) {
		self.settings.page = match view {
			extensions::AppView::Settings => Page::General,
			extensions::AppView::Account => Page::Account,
			extensions::AppView::ProfileSettings => Page::Profile,
			extensions::AppView::Appearance => Page::Appearance,
			extensions::AppView::MessagingPermissions => Page::MessagingPermissions,
			extensions::AppView::Notifications => Page::Notifications,
			extensions::AppView::Activity => Page::Activity,
			extensions::AppView::Extensions => Page::Extensions,
			extensions::AppView::Themes => Page::Themes,
			extensions::AppView::VoiceSettings => Page::Voice,
			extensions::AppView::Keybinds => Page::Keybinds,
			extensions::AppView::Storage => Page::Storage,
			extensions::AppView::Updates => Page::Updates,
			_ => return,
		};
		self.settings.query.clear();
		self.settings.open = true;
	}

	pub(super) fn theme_preview_navigation(&mut self, ui: &mut egui::Ui) {
		if self.extensions.begin_gallery_preview(ui.ctx()) {
			self.settings.open = false;
		}
		if self.settings.open {
			self.extensions.stop_theme_preview(ui.ctx());
		} else if self.extensions.theme_preview_bar(
			ui,
			if self.shows_title_bar() {
				design::TRAFFIC_LIGHT_INSET
			} else {
				0.0
			},
		) {
			self.settings.open = true;
			self.settings.page = Page::Themes;
			self.settings.query.clear();
		}
	}
	/// Opens settings on the last viewed page, as the macOS Settings menu item does.
	pub fn open_settings(&mut self) {
		self.settings.open = true;
	}
	/// Opens the settings modal on the sign-in screen, limited to the pages that work there.
	pub fn open_sign_in_settings(&mut self) {
		self.settings.open = true;
		if !self.settings.page.signed_out() {
			self.settings.page = Page::Appearance;
		}
		self.settings.query.clear();
	}
	/// Ends a shortcut recording whose recorder is no longer on screen, after a navigation click
	/// or any way of closing Settings. Only the Keybinds and Voice pages draw one, and a recording
	/// left behind would keep blocking the shortcuts that stand aside for it.
	pub(super) fn end_unseen_keybind_capture(&mut self) {
		if !(self.settings.open && matches!(self.settings.page, Page::Keybinds | Page::Voice)) {
			self.keybind_capture = None;
		}
	}

	pub fn close_settings(&mut self) {
		self.settings.open = false;
	}
	/// Draws the settings modal over the sign-in screen while it is open.
	pub fn show_sign_in_settings(&mut self, ctx: &egui::Context, state: &mut State) {
		if !self.settings.open {
			return;
		}
		if !self.settings.page.signed_out() {
			self.settings.page = Page::Appearance;
		}
		// The offered pages issue no commands.
		let mut commands = Vec::new();
		self.settings_modal(ctx, state, &mut commands, true);
	}
	pub fn open_update_settings(&mut self) {
		self.settings.open = true;
		self.settings.page = Page::Updates;
		self.settings.query.clear();
	}

	pub(super) fn keybinds_shortcut(&mut self, ctx: &egui::Context) {
		if !self.server_settings.is_open()
			&& !self.switcher.is_open()
			&& !self.ime_active
			&& !egui::Popup::is_any_open(ctx)
			&& ctx.memory(|memory| memory.top_modal_layer().is_none() || self.settings.open)
			&& ctx.input(|input| input.focused && !input.events.iter().any(crate::ime_updates_text))
			&& ctx.input_mut(|input| {
				self.keybinds
					.chords(model::KeybindAction::ShowShortcuts)
					.any(|chord| crate::keybinds::pressed(input, chord))
			}) {
			self.settings.open = true;
			self.settings.page = Page::Keybinds;
			self.settings.query.clear();
		}
	}

	pub fn extension_settings_page(&self) -> Option<extensions::ExtensionKind> {
		if !self.settings.open {
			return None;
		}
		match self.settings.page {
			Page::Themes => Some(extensions::ExtensionKind::Theme),
			Page::Extensions => Some(extensions::ExtensionKind::Plugin),
			_ => None,
		}
	}

	pub fn voice_settings_open(&self) -> bool {
		self.settings.open && self.settings.page == Page::Voice
	}

	pub(super) fn open_voice_settings(&mut self) {
		self.settings.open = true;
		self.settings.page = Page::Voice;
		self.settings.query.clear();
	}

	/// Fixture-only entry point: opens the theme maker on the requested editor tab.
	#[cfg(feature = "demo")]
	pub fn preview_theme_maker(&mut self, tab: &str) {
		self.preview_settings("themes");
		self.extensions.preview_theme_maker(tab);
	}
	/// Opens user settings directly on the Profile page, either global or for `guild`.
	pub fn open_profile_settings(&mut self, guild: Option<model::Id>) {
		self.settings.open = true;
		self.settings.page = Page::Profile;
		self.settings.query.clear();
		self.settings.editor.open_scope(guild);
	}
	/// Fixture-only entry point for the native offline settings preview.
	pub fn preview_settings(&mut self, page: &str) {
		self.settings.open = true;
		if page == "server-profile" {
			self.settings.page = Page::Profile;
			self.settings.editor.open_scope(Some(model::Id(10)));
			return;
		}
		// A label wins; keywords still reach pages that were merged or renamed ("activity").
		let query = PageQuery::new(page, Language::English);
		if let Some(page) = Page::ALL
			.into_iter()
			.find(|candidate| {
				candidate
					.label(Language::English)
					.to_lowercase()
					.contains(page)
			})
			.or_else(|| {
				Page::ALL
					.into_iter()
					.find(|candidate| candidate.matches(&query))
			}) {
			self.settings.page = page;
		}
	}
	pub(super) fn show_settings(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<client_core::Command>,
	) {
		self.settings_modal(ctx, state, commands, false);
	}

	fn settings_modal(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<client_core::Command>,
		signed_out: bool,
	) {
		let colors = design::palette_for(ctx);
		let size = ctx.content_rect().size() - egui::vec2(32.0, 40.0);
		let width = size.x.clamp(280.0, 1100.0);
		let height = size.y.clamp(240.0, 820.0);
		let wide = width >= 620.0;
		let modal = egui::Modal::new(egui::Id::unique("user-settings"))
			.backdrop_color(egui::Color32::from_black_alpha(180))
			.frame(
				egui::Frame::new()
					.fill(colors.chat.to_opaque())
					.corner_radius(crate::dialog::RADIUS)
					.shadow(ctx.style_of(ctx.theme()).visuals.window_shadow)
					.stroke(egui::Stroke::new(1.0, colors.border)),
			)
			.show(ctx, |ui| {
				ui.set_width(width);
				ui.set_height(height);
				if wide {
					let nav_panel = if crate::design::is_rtl() {
						egui::Panel::right("settings-navigation")
					} else {
						egui::Panel::left("settings-navigation")
					};
					nav_panel
						.exact_size(248.0)
						.resizable(false)
						.frame(
							egui::Frame::new()
								.fill(colors.sidebar.to_opaque())
								.corner_radius(if crate::design::is_rtl() {
									egui::CornerRadius {
										nw: 0,
										sw: 0,
										ne: crate::dialog::RADIUS,
										se: crate::dialog::RADIUS,
									}
								} else {
									egui::CornerRadius {
										nw: crate::dialog::RADIUS,
										sw: crate::dialog::RADIUS,
										ne: 0,
										se: 0,
									}
								})
								.inner_margin(egui::Margin {
									left: 12,
									right: 8,
									top: 20,
									bottom: 16,
								}),
						)
						.show(ui, |ui| self.settings_navigation(ui, state, signed_out));
				}
				egui::CentralPanel::default()
					.frame(egui::Frame::new().inner_margin(egui::Margin {
						left: 24,
						right: 16,
						top: 12,
						bottom: 0,
					}))
					.show(ui, |ui| {
						let editing_theme =
							self.settings.page == Page::Themes && self.extensions.editing_theme();
						let heading = if editing_theme {
							self.language.text("theme-maker")
						} else {
							self.settings.page.label(self.language)
						};
						let description = if editing_theme {
							self.language.text("theme-maker-description")
						} else {
							self.settings.page.description(self.language)
						};
						ui.horizontal_top(|ui| {
							let rtl = crate::design::is_rtl();
							let mut close = |ui: &mut egui::Ui| {
								if icons::button(
									ui,
									icons::Icon::Close,
									32.0,
									&crate::i18n::translate(
										"settings-close-control-close-settings-esc",
									),
								)
								.clicked()
								{
									self.settings.open = false;
								}
							};
							if rtl {
								close(ui);
							}
							ui.vertical(|ui| {
								ui.spacing_mut().item_spacing.y = 2.0;
								let align = if rtl {
									egui::Align::Max
								} else {
									egui::Align::Min
								};
								ui.with_layout(egui::Layout::top_down(align), |ui| {
									ui.label(
										design::semibold(ui, &heading, 20.0)
											.color(colors.text_strong),
									);
									ui.label(
										RichText::new(&description).size(13.0).color(colors.muted),
									);
								});
							});
							if !rtl {
								ui.with_layout(
									egui::Layout::right_to_left(egui::Align::Min),
									|ui| {
										close(ui);
									},
								);
							}
						});
						ui.add_space(12.0);
						let (rule, _) = ui.allocate_exact_size(
							egui::vec2(ui.available_width(), 1.0),
							egui::Sense::hover(),
						);
						ui.painter().hline(
							rule.x_range().expand(24.0),
							rule.center().y,
							egui::Stroke::new(1.0, colors.border),
						);
						if !wide {
							ui.add_space(8.0);
							self.settings_search(ui, signed_out);
							crate::design::Select::from_id_salt("settings-page")
								.selected_text(self.settings.page.label(self.language))
								.width(ui.available_width())
								.show_ui(ui, |ui| {
									let query = PageQuery::new(&self.settings.query, self.language);
									for page in Page::ALL {
										if page.offered(signed_out) && page.matches(&query) {
											ui.selectable_value(
												&mut self.settings.page,
												page,
												page.label(self.language),
											);
										}
									}
								});
						}
						ui.add_space(if self.settings.page.own_layout() {
							16.0
						} else {
							4.0
						});
						// Stays in view while the sliders under it change what it shows.
						if self.settings.page == Page::Accessibility {
							column(ui, |ui| {
								ui.add_space(12.0);
								self.message_preview(ui, state);
								ui.add_space(8.0);
							});
						}
						if self.settings.page == Page::Themes && self.extensions.editing_theme() {
							self.extensions.theme_editor_toolbar(ui);
							ui.add_space(12.0);
						}
						egui::ScrollArea::vertical()
							.id_salt((
								"settings-content",
								self.settings.page as u8,
								self.extensions.theme_editor_tab_key(),
							))
							.auto_shrink([false, false])
							.show(ui, |ui| {
								crate::dialog::page_fade(
									ui,
									egui::Id::unique((
										"settings-content",
										self.settings.page as u8,
									)),
								);
								let query = PageQuery::new(&self.settings.query, self.language);
								if !Page::ALL
									.into_iter()
									.any(|p| p.offered(signed_out) && p.matches(&query))
								{
									ui.label(
										design::semibold(
											ui,
											self.language.text("no-settings-found"),
											16.0,
										)
										.color(colors.text_strong),
									);
									ui.weak(self.language.text("search-suggestion"));
									return;
								}
								if self.settings.page.own_layout() {
									ui.set_width((ui.available_width() - 8.0).min(720.0));
									ui.spacing_mut().item_spacing.y = 12.0;
									if self.settings.page == Page::Profile {
										self.settings.editor.show(
											ui,
											state,
											&mut self.avatars,
											commands,
										);
									} else {
										self.extensions
											.select_themes(self.settings.page == Page::Themes);
										self.extensions.settings(ui, state);
									}
								} else {
									column(ui, |ui| {
										ui.add_space(20.0);
										ui.spacing_mut().item_spacing.y = 12.0;
										let mut outline =
											std::mem::take(&mut self.settings.outline);
										outline.show(ui, |ui| {
											self.settings_content(ui, state, commands, signed_out);
										});
										self.settings.outline = outline;
									});
								}
								if state.demo {
									ui.add_space(20.0);
									design::hint(ui, &self.language.text("offline-preview"));
								}
								ui.add_space(32.0);
							});
					});
			});
		if modal.should_close() {
			self.settings.open = false;
		}
		if self.keybind_capture.is_none()
			&& ctx.input_mut(|input| {
				self.keybinds
					.chords(model::KeybindAction::CloseOverlay)
					.any(|chord| crate::keybinds::pressed_exact(input, chord))
			}) {
			self.settings.open = false;
		}
		if !self.settings.open {
			self.settings.messaging_permissions.requested = false;
		}
	}

	fn settings_content(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<client_core::Command>,
		signed_out: bool,
	) {
		let related: &[Page] = match self.settings.page {
			Page::Quick => {
				self.quick_settings(ui, state);
				&[]
			}
			Page::General => {
				self.general_settings(ui, state.demo, signed_out);
				&[]
			}
			Page::Network => {
				self.network_settings(ui);
				&[Page::Updates]
			}
			Page::LanguageTime => {
				self.language_time_settings(ui);
				&[]
			}
			Page::Account => {
				self.account_page(ui, state);
				&[Page::Storage, Page::MessagingPermissions]
			}
			Page::Appearance => {
				self.appearance_settings(ui, state.demo);
				&[Page::Accessibility, Page::Themes]
			}
			Page::Accessibility => {
				self.accessibility_settings(ui, state.demo);
				&[Page::Appearance]
			}
			Page::Chat => {
				self.chat_settings(ui, state.demo);
				&[Page::Accessibility]
			}
			Page::MessagingPermissions => {
				self.messaging_permissions_settings(ui, state, commands);
				&[Page::Storage]
			}
			Page::Notifications => {
				self.notification_settings(ui, state.demo);
				&[Page::Voice]
			}
			Page::Activity => {
				self.activity_settings(ui, state);
				&[]
			}
			Page::Voice => {
				self.voice_settings_content(ui, state.demo, state.voice.active.is_some(), false);
				&[Page::Notifications]
			}
			Page::Storage => {
				self.storage_page(ui, state);
				&[Page::MessagingPermissions]
			}
			Page::Updates => {
				self.update_settings(ui, state.demo);
				&[]
			}
			Page::Keybinds => {
				crate::keybinds::show(
					ui,
					&mut self.keybinds,
					&mut self.keybind_capture,
					self.global_keybind_status,
				);
				&[]
			}
			// These lay themselves out; see `Page::own_layout`.
			Page::Profile | Page::Themes | Page::Extensions => &[],
		};
		let related: Vec<_> = related
			.iter()
			.copied()
			.filter(|page| page.offered(signed_out))
			.collect();
		if !related.is_empty() {
			ui.add_space(24.0);
			ui.label(
				design::medium(ui, crate::i18n::translate("settings-related"), 14.0)
					.color(design::palette(ui).muted),
			);
			for page in related {
				self.related_page(ui, page);
			}
		}
	}

	fn related_page(&mut self, ui: &mut egui::Ui, page: Page) {
		if crate::settings_page::related(
			ui,
			page.icon(),
			&page.label(self.language),
			&page.description(self.language),
		) {
			self.open_page(page);
		}
	}

	fn open_page(&mut self, page: Page) {
		if self.settings.page != page {
			self.settings.messaging_permissions.requested = false;
			self.settings.outline = Default::default();
			self.settings.page = page;
		}
	}

	/// The handful of settings most people change, with a way into each full page.
	fn quick_settings(&mut self, ui: &mut egui::Ui, state: &State) {
		let mut value = self.reading_preferences;
		design::group(ui, Page::Appearance.label_key(), |ui| {
			theme_preference_cards(ui);
			ui.add_space(4.0);
			self.message_preview(ui, state);
			ui.add_space(4.0);
			design::slider_row(
				ui,
				"settings-text-size-chat",
				None,
				&mut self.text_sizes.chat,
				model::TextSizes::RANGE,
				"%",
			);
			design::card_divider(ui);
			self.zoom_row(ui, &mut value);
			design::card_divider(ui);
			design::switch(
				ui,
				"reading-chat-reading-settings-compact-message-spacing",
				Some("reading-chat-reading-settings-tighter-gaps-between-message-groups"),
				&mut value.compact_messages,
			);
			design::card_divider(ui);
			design::switch(
				ui,
				"reading-chat-reading-settings-animate-gifs",
				Some("reading-chat-reading-settings-visible-chat-gifs-play-automatically"),
				&mut value.animate_gifs,
			);
			self.related_page(ui, Page::Appearance);
		});
		self.reading_save_notice(ui, state.demo);
		if value != self.reading_preferences {
			self.apply_reading_preferences(ui.ctx(), value);
		}
		design::group(ui, Page::Voice.label_key(), |ui| {
			ui.add_enabled_ui(!state.demo && self.voice_available, |ui| {
				self.voice_audio_controls(ui);
				design::card_divider(ui);
				design::switch(
					ui,
					"voice-voice-processing-controls-push-to-talk",
					Some(
						"voice-voice-processing-controls-hold-your-configured-shortcut-when-you-want-to-speak",
					),
					&mut self.voice_push_to_talk,
				);
			});
			self.related_page(ui, Page::Voice);
		});
		design::group(ui, Page::Notifications.label_key(), |ui| {
			design::switch(
				ui,
				"notification-settings-notification-settings-enable-desktop-notifications",
				None,
				&mut self.notifications_enabled,
			);
			design::card_divider(ui);
			design::slider_row(
				ui,
				"notification-settings-notification-settings-sound-volume",
				None,
				&mut self.notification_options.volume,
				0..=100,
				"%",
			);
			self.related_page(ui, Page::Notifications);
		});
		design::group(ui, Page::General.label_key(), |ui| {
			self.startup_switches(ui);
			self.related_page(ui, Page::General);
		});
	}

	fn settings_navigation(&mut self, ui: &mut egui::Ui, state: &State, signed_out: bool) {
		let colors = design::palette(ui);
		let language = self.language;
		if !signed_out && self.settings_profile_card(ui, state) {
			self.open_page(Page::Profile);
			self.settings.editor.open_scope(None);
		}
		self.settings_search(ui, signed_out);
		ui.add_space(8.0);
		egui::ScrollArea::vertical()
			.id_salt("settings-navigation-scroll")
			.auto_shrink([false, false])
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing.y = 2.0;
				let query = PageQuery::new(&self.settings.query, self.language);
				let mut open = None;
				let mut first = true;
				for (heading, pages) in Page::SECTIONS {
					let visible: Vec<Page> = pages
						.iter()
						.copied()
						.filter(|page| {
							page.offered(signed_out)
								&& page.matches(&query)
								&& (*page != Page::Profile || !self.settings.query.is_empty())
						})
						.collect();
					if visible.is_empty() {
						continue;
					}
					if !std::mem::take(&mut first) {
						ui.add_space(8.0);
						ui.separator();
						ui.add_space(8.0);
					}
					if let Some(heading) = heading {
						if design::is_rtl() {
							ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
								ui.add_space(10.0);
								ui.label(
									design::medium(ui, language.text(heading), 13.0)
										.color(colors.muted),
								);
							});
						} else {
							ui.horizontal(|ui| {
								ui.add_space(10.0);
								ui.label(
									design::medium(ui, language.text(heading), 13.0)
										.color(colors.muted),
								);
							});
						}
						ui.add_space(2.0);
					}
					for page in visible {
						let selected = self.settings.page == page;
						let item = nav_icon_item(ui, &page.label(language), page.icon(), selected);
						if item.clicked() {
							open = Some(page);
						}
						if selected && !page.own_layout() {
							outline_tree(ui, &mut self.settings.outline);
							if std::mem::take(&mut self.settings.outline.reveal) {
								ui.scroll_to_rect(
									item.rect.with_max_y(ui.min_rect().bottom()),
									None,
								);
							}
						}
					}
				}
				if let Some(page) = open {
					self.open_page(page);
				}
				ui.add_space(8.0);
				ui.separator();
				ui.add_space(4.0);
				if !signed_out {
					self.settings_logout(ui, state.demo);
				}
				ui.add_space(12.0);
				ui.label(
					RichText::new(format!("Serein {}", self.build.version))
						.size(12.0)
						.color(colors.muted),
				);
				ui.label(
					RichText::new(language.text("unofficial"))
						.size(11.0)
						.color(colors.muted),
				);
			});
	}

	fn settings_search(&mut self, ui: &mut egui::Ui, signed_out: bool) {
		let width = ui.available_width();
		let response = design::search_input(
			ui,
			&mut self.settings.query,
			&self.language.text("search"),
			width,
		);
		if response.changed() {
			let query = PageQuery::new(&self.settings.query, self.language);
			if !self.settings.page.matches(&query)
				&& let Some(page) = Page::ALL
					.into_iter()
					.find(|p| p.offered(signed_out) && p.matches(&query))
			{
				self.open_page(page);
			}
		}
	}

	/// Who is signed in, and the way into their profile. Returns whether it was clicked.
	fn settings_profile_card(&mut self, ui: &mut egui::Ui, state: &State) -> bool {
		let Some(user) = &state.user else {
			return false;
		};
		let colors = design::palette(ui);
		let (rect, response) =
			ui.allocate_exact_size(egui::vec2(ui.available_width(), 56.0), egui::Sense::click());
		let label = crate::i18n::translate("settings-account-page-edit-profile");
		response.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Button,
				ui.is_enabled(),
				format!("{}, {label}", user.name),
			)
		});
		let selected = self.settings.page == Page::Profile;
		let hot = response.hovered() || response.has_focus();
		if selected || hot {
			ui.painter().rect_filled(
				rect,
				8,
				if selected {
					colors.selected
				} else {
					colors.hover
				},
			);
		}
		let face = egui::Rect::from_center_size(
			rect.left_center() + egui::vec2(28.0, 0.0),
			egui::Vec2::splat(40.0),
		);
		self.avatars.show_quiet(
			&mut ui.new_child(egui::UiBuilder::new().max_rect(face)),
			user,
			40.0,
			state.demo,
		);
		let mut text = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(egui::Rect::from_min_max(
					egui::pos2(rect.left() + 58.0, rect.center().y - 19.0),
					egui::pos2(rect.right() - 6.0, rect.bottom()),
				))
				.layout(egui::Layout::top_down(egui::Align::Min)),
		);
		text.spacing_mut().item_spacing = egui::vec2(6.0, 2.0);
		text.add(
			egui::Label::new(design::semibold(ui, &user.name, 15.0).color(colors.text_strong))
				.truncate()
				.selectable(false),
		);
		text.horizontal(|ui| {
			let ink = if hot { colors.text } else { colors.muted };
			ui.add(
				egui::Label::new(RichText::new(&label).size(13.0).color(ink))
					.truncate()
					.selectable(false),
			);
			icons::inline(ui, icons::Icon::Pencil, 12.0, ink);
		});
		ui.add_space(8.0);
		response
			.on_hover_cursor(egui::CursorIcon::PointingHand)
			.clicked()
	}

	fn settings_logout(&mut self, ui: &mut egui::Ui, demo: bool) {
		let colors = design::palette(ui);
		let rtl = design::is_rtl();
		let label = self
			.language
			.text(if demo { "exit-preview" } else { "log-out" });
		let (rect, response) =
			ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
		if response.hovered() || response.has_focus() {
			ui.painter().rect_filled(rect, 4, colors.hover);
		}
		let (text_pos, align, icon_x) = if rtl {
			(
				egui::pos2(rect.right() - 10.0, rect.center().y),
				egui::Align2::RIGHT_CENTER,
				rect.left() + 18.0,
			)
		} else {
			(
				egui::pos2(rect.left() + 10.0, rect.center().y),
				egui::Align2::LEFT_CENTER,
				rect.right() - 18.0,
			)
		};
		ui.painter().text(
			text_pos,
			align,
			&label,
			egui::FontId::new(15.0, design::medium_family(ui.ctx())),
			colors.danger,
		);
		icons::paint(
			ui.painter(),
			icons::Icon::External,
			egui::Rect::from_center_size(
				egui::pos2(icon_x, rect.center().y),
				egui::Vec2::splat(16.0),
			),
			colors.danger,
		);
		if response.clicked() {
			self.logout_requested = true;
			self.settings.open = false;
		}
	}

	fn account_page(&mut self, ui: &mut egui::Ui, state: &State) {
		let colors = design::palette(ui);
		let name = state.user.as_ref().map_or_else(
			|| crate::i18n::translate("your-account"),
			|u| u.name.clone(),
		);
		egui::Frame::new()
			.fill(colors.raised)
			.stroke(egui::Stroke::new(1.0, colors.border))
			.corner_radius(8)
			.show(ui, |ui| {
				ui.set_width(ui.available_width());
				ui.spacing_mut().item_spacing.y = 0.0;
				let (banner, _) = ui.allocate_exact_size(
					egui::vec2(ui.available_width(), 96.0),
					egui::Sense::hover(),
				);
				ui.painter().rect_filled(
					banner,
					egui::CornerRadius {
						nw: 8,
						ne: 8,
						sw: 0,
						se: 0,
					},
					colors.accent,
				);
				egui::Frame::new()
					.inner_margin(egui::Margin {
						left: 16,
						right: 16,
						top: 12,
						bottom: 16,
					})
					.show(ui, |ui| {
						ui.set_width(ui.available_width());
						ui.horizontal(|ui| {
							let rtl = crate::design::is_rtl();
							let avatar_space = 96.0;
							if rtl {
								ui.set_max_width((ui.available_width() - avatar_space).max(0.0));
							} else {
								ui.add_space(avatar_space);
							}
							ui.vertical(|ui| {
								ui.spacing_mut().item_spacing.y = 2.0;
								ui.with_layout(
									egui::Layout::top_down(if rtl {
										egui::Align::Max
									} else {
										egui::Align::Min
									}),
									|ui| {
										ui.add(
											egui::Label::new(
												design::semibold(ui, name.clone(), 20.0)
													.color(colors.text_strong),
											)
											.truncate(),
										);
										ui.label(
											RichText::new(crate::i18n::translate_if_key(
												if state.demo {
													"settings-account-page-offline-preview-synthetic-account"
												} else {
													"settings-account-page-signed-in-with-your-discord-account"
												},
											))
											.size(13.0)
											.color(colors.muted),
										);
									},
								);
							});
						});
						ui.add_space(16.0);
						egui::Frame::new()
							.fill(colors.chat)
							.corner_radius(8)
							.inner_margin(egui::Margin::symmetric(16, 12))
							.show(ui, |ui| {
								ui.set_width(ui.available_width());
								ui.spacing_mut().item_spacing.y = 10.0;
								account_row(ui, "settings-account-page-display-name", &name);
								ui.separator();
								account_row(
									ui,
									"settings-account-page-email-password-and-security",
									&crate::i18n::translate(
										"settings-account-page-managed-in-discord",
									),
								);
							});
						ui.add_space(12.0);
						ui.horizontal(|ui| {
							ui.with_layout(crate::design::end_layout(egui::Align::Center), |ui| {
								if design::button(
									ui,
									&crate::i18n::translate("settings-account-page-edit-profile"),
									design::ButtonKind::Outline,
								)
								.clicked()
								{
									self.settings.page = Page::Profile;
									self.settings.editor.open_scope(None);
								}
							});
						});
					});
				// Avatar overlapping the banner edge, ringed by the card surface.
				let rtl = crate::design::is_rtl();
				let avatar = egui::Rect::from_min_size(
					if rtl {
						banner.right_bottom() + egui::vec2(-16.0 - 80.0, -40.0)
					} else {
						banner.left_bottom() + egui::vec2(16.0, -40.0)
					},
					egui::Vec2::splat(80.0),
				);
				ui.painter()
					.circle_filled(avatar.center(), 44.0, colors.raised);
				ui.scope_builder(egui::UiBuilder::new().max_rect(avatar), |ui| {
					if let Some(user) = &state.user {
						self.avatars.with_avatar_animation(true, |avatars| {
							avatars.show(ui, user, 80.0, state.demo)
						});
					} else {
						design::avatar(ui, &name, 80.0);
					}
				});
			});
		let label = if state.demo {
			"settings-account-page-exit-preview"
		} else {
			"log-out"
		};
		design::group(
			ui,
			&crate::i18n::translate("settings-account-page-session"),
			|ui| {
				if design::row(
					ui,
					label,
					Some(if state.demo {
						"settings-account-page-closes-the-offline-fixture-nothing-is-stored-for-the-preview"
					} else {
						"settings-account-page-removes-the-saved-login-and-clears-this-account-s-local"
					}),
					|ui| design::button(ui, label, design::ButtonKind::Danger),
				)
				.clicked()
				{
					self.logout_requested = true;
					self.settings.open = false;
				}
			},
		);
	}

	fn language_time_settings(&mut self, ui: &mut egui::Ui) {
		let language = self.language;
		let title = language.text("language-group");
		design::group(ui, &title, |ui| {
			let label = language.text("language-label");
			let description = language.text("language-description");
			design::row(ui, &label, Some(&description), |ui| {
				crate::design::Select::from_id_salt("display-language")
					.selected_text(self.language.name(language))
					.width(ui.available_width().min(220.0))
					.show_ui(ui, |ui| {
						for candidate in Language::ALL {
							ui.selectable_value(
								&mut self.language,
								candidate,
								candidate.name(language),
							);
						}
					});
			});
		});
		let title = language.text("time-format-group");
		design::group(ui, &title, |ui| {
			for (format, key) in [
				(model::TimeFormat::Auto, "time-format-auto"),
				(model::TimeFormat::TwelveHour, "time-format-12-hour"),
				(model::TimeFormat::TwentyFourHour, "time-format-24-hour"),
			] {
				if design::radio_row(ui, self.time_format == format, &language.text(key), None)
					.clicked()
				{
					self.time_format = format;
				}
			}
		});
		let format = (self.time_format, self.language);
		if self.settings.language_time_format != Some(format) {
			crate::local_time::set_format(self.time_format, self.language);
			self.settings.language_time_format = Some(format);
		}
	}

	/// Open at login and start minimised; shared by Settings > General and setup.
	pub(crate) fn startup_switches(&mut self, ui: &mut egui::Ui) {
		let language = self.language;
		ui.add_enabled_ui(self.startup_available && !self.startup_busy, |ui| {
			let label = language.text("general-open-at-startup");
			let description = language.text("general-open-at-startup-description");
			design::switch(ui, &label, Some(&description), &mut self.startup_enabled);
			design::card_divider(ui);
			ui.add_enabled_ui(self.startup_enabled, |ui| {
				let label = language.text("general-start-minimized");
				let description = language.text("general-start-minimized-description");
				design::switch(ui, &label, Some(&description), &mut self.startup_minimized);
			});
		});
		if !self.startup_available {
			design::hint(ui, &language.text("general-startup-unavailable"));
		} else if !self.startup_status.is_empty() {
			design::hint(ui, self.startup_status);
		}
	}

	/// Title bar and tray switches; shared by Settings > General and setup.
	pub(crate) fn window_switches(&mut self, ui: &mut egui::Ui) {
		let language = self.language;
		#[cfg(target_os = "linux")]
		{
			// Hiding every decoration and drawing Serein's own bar contradict each other:
			// whichever switch was just turned on wins. The "no title bar" switch is at the
			// bottom of this group, since it is only for tiling window managers.
			let label = language.text("general-custom-title-bar");
			let description = language.text("general-custom-title-bar-description");
			if design::switch(ui, &label, Some(&description), &mut self.custom_title_bar).changed()
				&& self.custom_title_bar
			{
				self.hide_window_decorations = false;
			}
			design::card_divider(ui);
		}
		#[cfg(any(target_os = "windows", target_os = "macos"))]
		{
			let label = language.text("general-hide-title-bar");
			let description = language.text(if self.native_title_bar_required {
				"general-hide-title-bar-driver-required"
			} else {
				"general-hide-title-bar-description"
			});
			let mut shown = self.uses_native_title_bar();
			ui.add_enabled_ui(!self.native_title_bar_required, |ui| {
				if design::switch(ui, &label, Some(&description), &mut shown).changed() {
					self.hide_title_bar = shown;
				}
			});
			design::card_divider(ui);
		}
		ui.add_enabled_ui(self.tray_available, |ui| {
			let label = language.text(if cfg!(target_os = "macos") {
				"general-keep-menu-bar"
			} else {
				"general-keep-system-tray"
			});
			let description = language.text(if cfg!(target_os = "macos") {
				"general-menu-bar-description"
			} else if cfg!(target_os = "linux") {
				"general-linux-tray-description"
			} else {
				"general-windows-tray-description"
			});
			design::switch(ui, &label, Some(&description), &mut self.minimize_to_tray);
		});
		if !self.tray_available {
			design::hint(ui, &language.text("general-tray-unavailable"));
		} else if !self.tray_status.is_empty() {
			design::hint(ui, self.tray_status);
		}
		#[cfg(target_os = "linux")]
		{
			design::card_divider(ui);
			let label = language.text("general-hide-decorations");
			let description = language.text("general-hide-decorations-description");
			if design::switch(
				ui,
				&label,
				Some(&description),
				&mut self.hide_window_decorations,
			)
			.changed()
				&& self.hide_window_decorations
			{
				self.custom_title_bar = false;
			}
		}
	}

	fn general_settings(&mut self, ui: &mut egui::Ui, _demo: bool, signed_out: bool) {
		let language = self.language;
		let title = language.text("general-startup");
		design::group(ui, &title, |ui| self.startup_switches(ui));
		let title = language.text("general-window");
		design::group(ui, &title, |ui| self.window_switches(ui));
		let title = language.text("general-graphics");
		design::group(ui, &title, |ui| {
			let restart = language.text("general-gpu-restart");
			let detail = if self.gpu_adapter.is_empty() {
				restart
			} else {
				format!(
					"{} {}. {}",
					language.text("general-gpu-current-prefix"),
					self.gpu_adapter,
					restart
				)
			};
			let label = language.text("general-render-with");
			design::row(ui, &label, Some(&detail), |ui| {
				crate::design::Select::from_id_salt("gpu-preference")
					.selected_text(gpu_label(language, self.gpu_preference))
					.width(ui.available_width().min(220.0))
					.show_ui(ui, |ui| {
						for preference in model::GpuPreference::ALL {
							ui.selectable_value(
								&mut self.gpu_preference,
								preference,
								gpu_label(language, preference),
							)
							.on_hover_text(gpu_description(language, preference));
						}
					});
			});
			design::card_divider(ui);
			let label = language.text("general-graphics-api");
			let description = language.text(if self.graphics_api_env_override {
				"general-graphics-api-env-override"
			} else {
				"general-graphics-api-description"
			});
			design::row(ui, &label, Some(&description), |ui| {
				ui.add_enabled_ui(!self.graphics_api_env_override, |ui| {
					crate::design::Select::from_id_salt("graphics-api")
						.selected_text(graphics_api_label(language, self.graphics_api))
						.width(ui.available_width().min(220.0))
						.show_ui(ui, |ui| {
							for api in std::iter::once(model::GraphicsApi::Automatic).chain(
								self.available_graphics_apis
									.iter()
									.copied()
									.filter(|api| *api != model::GraphicsApi::Automatic),
							) {
								ui.selectable_value(
									&mut self.graphics_api,
									api,
									graphics_api_label(language, api),
								);
							}
						});
				});
			});
			design::card_divider(ui);
			let label = language.text("general-steady-refresh-rate");
			let description = language.text("general-steady-refresh-rate-description");
			design::switch(
				ui,
				&label,
				Some(&description),
				&mut self.steady_refresh_rate,
			);
		});
		// The setup walkthrough runs inside the signed-in app.
		if !signed_out {
			design::card(ui, |ui| {
				design::row(
					ui,
					"setup-run-again",
					Some("setup-run-again-description"),
					|ui| {
						if design::button(ui, "setup-run-again-action", design::ButtonKind::Outline)
							.clicked()
						{
							self.preview_setup(0);
							self.settings.open = false;
						}
					},
				);
			});
		}
	}

	fn network_settings(&mut self, ui: &mut egui::Ui) {
		let language = self.language;
		let mode = self.network_draft.mode;
		design::group(ui, &language.text("network-mode-group"), |ui| {
			let label = language.text("network-mode-label");
			let detail = network_mode_description(language, mode);
			design::row(ui, &label, Some(&detail), |ui| {
				crate::design::Select::from_id_salt("network-bypass-mode")
					.selected_text(network_mode_label(language, mode))
					.width(ui.available_width().min(240.0))
					.show_ui(ui, |ui| {
						for mode in model::NetworkBypassMode::ALL {
							ui.selectable_value(
								&mut self.network_draft.mode,
								mode,
								network_mode_label(language, mode),
							)
							.on_hover_text(network_mode_description(language, mode));
						}
					});
			});
		});

		match mode {
			model::NetworkBypassMode::Direct | model::NetworkBypassMode::System => {}
			model::NetworkBypassMode::Auto => {
				design::group(ui, &language.text("network-auto-group"), |ui| {
					let status = network_probe_text(self.network_probe.as_ref());
					let active = self.network_bypass.mode == model::NetworkBypassMode::Auto;
					design::row(
						ui,
						&language.text("network-auto-status"),
						Some(&status),
						|ui| {
							let checking = matches!(
								self.network_probe,
								Some(model::network_bypass::Probe::Checking)
							);
							ui.add_enabled_ui(active && !checking, |ui| {
								if design::button(
									ui,
									&language.text("network-auto-recheck-action"),
									design::ButtonKind::Outline,
								)
								.clicked()
								{
									self.network_recheck = true;
								}
							});
						},
					);
				});
			}
			model::NetworkBypassMode::DpiBypass => {
				design::group(ui, &language.text("network-dpi-group"), |ui| {
					design::switch(
						ui,
						&language.text("network-dpi-split"),
						Some(&language.text("network-dpi-split-description")),
						&mut self.network_draft.dpi_split_sni,
					);
					design::card_divider(ui);
					let chunk_label = language.text("network-dpi-chunk");
					let chunk_desc = language.text("network-dpi-chunk-description");
					design::row(ui, &chunk_label, Some(&chunk_desc), |ui| {
						ui.add(
							egui::Slider::new(&mut self.network_draft.dpi_chunk_size, 1..=64)
								.suffix(" B"),
						);
					});
					design::card_divider(ui);
					design::switch(
						ui,
						&language.text("network-doh-enabled"),
						Some(&language.text("network-doh-description")),
						&mut self.network_draft.doh_enabled,
					);
					if self.network_draft.doh_enabled {
						design::card_divider(ui);
						let endpoint_label = language.text("network-doh-url");
						let endpoint_desc = language.text("network-doh-url-description");
						design::row(ui, &endpoint_label, Some(&endpoint_desc), |ui| {
							ui.add(
								egui::TextEdit::singleline(&mut self.network_draft.doh_url)
									.hint_text(model::network_bypass::DEFAULT_DOH_URL)
									.char_limit(model::network_bypass::MAX_URL_LEN)
									.desired_width(ui.available_width().min(260.0)),
							);
						});
					}
				});
			}
			model::NetworkBypassMode::CloudflareWarp | model::NetworkBypassMode::CustomProxy => {
				let warp = mode == model::NetworkBypassMode::CloudflareWarp;
				design::group(ui, &language.text("network-proxy-group"), |ui| {
					let url_label = language.text("network-proxy-url");
					let url_desc = language.text(if warp {
						"network-warp-url-description"
					} else {
						"network-proxy-url-description"
					});
					design::row(ui, &url_label, Some(&url_desc), |ui| {
						ui.add(
							egui::TextEdit::singleline(&mut self.network_draft.proxy_url)
								.hint_text(if warp {
									model::network_bypass::DEFAULT_WARP_SOCKS_URL
								} else {
									"socks5h://127.0.0.1:1080"
								})
								.char_limit(model::network_bypass::MAX_URL_LEN)
								.desired_width(ui.available_width().min(260.0)),
						);
					});
				});
				if !warp {
					// Credentials attach to the applied proxy only, so they never reach a URL
					// that is still being typed.
					let applied = self
						.network_bypass
						.proxy_endpoint()
						.ok()
						.flatten()
						.filter(|_| self.network_bypass.mode == mode)
						.filter(|endpoint| {
							self.network_draft
								.proxy_endpoint()
								.is_ok_and(|draft| draft.as_ref() == Some(endpoint))
						});
					design::group(ui, &language.text("network-auth-group"), |ui| {
						self.network_auth
							.show(ui, applied.as_ref().map(|endpoint| endpoint.url.as_str()));
					});
				}
			}
		}

		if let Some(error) = self.network_error {
			ui.add_space(6.0);
			let colors = design::palette(ui);
			ui.label(RichText::new(language.text(error)).color(colors.danger));
		}
		ui.add_space(6.0);
		let changed = self.network_draft != self.network_bypass;
		ui.horizontal(|ui| {
			ui.add_enabled_ui(changed, |ui| {
				if design::button(
					ui,
					&language.text("network-apply"),
					design::ButtonKind::Primary,
				)
				.clicked()
				{
					self.network_apply = true;
				}
				if design::button(
					ui,
					&language.text("network-revert"),
					design::ButtonKind::Neutral,
				)
				.clicked()
				{
					self.network_draft = self.network_bypass.clone();
					self.network_error = None;
				}
			});
		});
		ui.add_space(6.0);
		design::hint(ui, &language.text("network-isolation-note"));
	}

	fn appearance_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		design::group(ui, "settings-appearance-settings-theme", |ui| {
			theme_preference_cards(ui);
			ui.add_space(8.0);
			ui.label(
				design::medium(
					ui,
					crate::i18n::translate("settings-colour-preset-settings-colour-preset"),
					15.0,
				)
				.color(design::palette(ui).text_strong),
			);
			self.colour_presets(ui);
			design::card_divider(ui);
			self.primary_color_row(ui);
		});
		self.layout_settings(ui, demo);
		design::group(ui, "settings-appearance-settings-window-effects", |ui| {
			design::switch(
				ui,
				"settings-appearance-settings-transparency-blur",
				Some(
					"settings-appearance-settings-restart-serein-after-changing-this-themes-can-customize-effects-while",
				),
				&mut self.transparency_blur,
			);
			if self.transparency_blur {
				design::card_divider(ui);
				design::slider_row(
					ui,
					"settings-appearance-settings-transparency",
					None,
					&mut self.transparency,
					0..=100,
					"%",
				);
				ui.add_space(8.0);
				design::blur_control(
					ui,
					"settings-appearance-settings-blur",
					"settings-appearance-settings-the-system-applies-its-standard-blur-strength",
					&mut self.blur,
				);
			}
		});
		self.cosmetic_settings(ui);
	}

	/// Primary colour picker with its reset; shared by Settings > Appearance and setup.
	pub(crate) fn primary_color_row(&mut self, ui: &mut egui::Ui) {
		let themed_accent = design::theme_sets_accent(ui.visuals().dark_mode);
		design::row(
			ui,
			"settings-appearance-settings-primary-color",
			Some(if themed_accent {
				"settings-appearance-settings-the-active-theme-brings-its-own-accent-it-takes-over"
			} else {
				"settings-appearance-settings-used-for-buttons-selection-and-message-highlights"
			}),
			|ui| {
				ui.add_enabled_ui(!themed_accent, |ui| {
					if self.primary_color.is_some()
						&& design::text_action(
							ui,
							&crate::i18n::translate("settings-appearance-settings-reset"),
						)
						.clicked()
					{
						self.primary_color = None;
					}
					let mut color = self.primary_color.unwrap_or(design::DEFAULT_PRIMARY_COLOR);
					if design::color_edit(ui, &mut color)
						.on_hover_text(crate::i18n::translate(
							"settings-appearance-settings-choose-primary-color",
						))
						.changed()
					{
						self.primary_color = Some(color);
					}
				});
			},
		);
	}

	/// Device-local switches for profile cosmetics. Hidden ones are neither drawn nor loaded.
	fn cosmetic_settings(&mut self, ui: &mut egui::Ui) {
		design::group(ui, &crate::i18n::translate("settings-cosmetics"), |ui| {
			cosmetic_switches(ui, &mut self.cosmetics, true);
			design::hint(
				ui,
				&crate::i18n::translate("settings-cosmetics-hidden-are-not-downloaded"),
			);
		});
	}

	/// Shows device-local reading, composer and channel-list preferences.
	fn chat_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		self.chat_reading_settings(ui, demo);
		design::group(ui, &crate::i18n::translate("settings-chat-box"), |ui| {
			design::switch(
				ui,
				"settings-convert-emoticons",
				Some("settings-convert-emoticons-description"),
				&mut self.convert_emoticons,
			);
			design::card_divider(ui);
			design::switch(
				ui,
				"settings-send-timestamps",
				Some("settings-send-timestamps-description"),
				&mut self.send_time_timestamps,
			);
			design::card_divider(ui);
			design::switch(
				ui,
				"settings-unindent-code-blocks",
				Some("settings-unindent-code-blocks-description"),
				&mut self.unindent_code_blocks,
			);
			design::card_divider(ui);
			let mut suggest = !self.hide_nitro_emojis;
			design::switch(
				ui,
				"settings-chat-settings-suggest-nitro-emojis",
				Some("settings-chat-settings-suggest-nitro-emojis-description"),
				&mut suggest,
			);
			self.hide_nitro_emojis = !suggest;
		});
		design::group(
			ui,
			&crate::i18n::translate("settings-chat-settings-channel-list"),
			|ui| {
				design::switch(
					ui,
					"settings-chat-settings-show-hidden-channels",
					Some("settings-chat-settings-show-channels-you-cannot-currently-access"),
					&mut self.show_hidden_channels,
				);
				design::switch(
					ui,
					"settings-preload-on-hover",
					Some("settings-preload-on-hover-description"),
					&mut self.preload_on_hover,
				);
			},
		);
		self.text_replace_settings(ui);
	}

	/// Literal find/replace rules for outgoing text, applied outside code in list order.
	fn text_replace_settings(&mut self, ui: &mut egui::Ui) {
		design::group(ui, "settings-text-replace", |ui| {
			design::switch(
				ui,
				"settings-text-replace-on-edits",
				Some("settings-text-replace-on-edits-description"),
				&mut self.text_replace_on_edits,
			);
			design::card_divider(ui);
			if self.text_replace_rules.is_empty() {
				ui.label(
					RichText::new(crate::i18n::translate("settings-text-replace-empty"))
						.size(13.0)
						.color(design::palette(ui).muted),
				);
			}
			// One reorder/delete per frame, applied after the rows are drawn: removing
			// a rule mid-loop would shrink the indices the loop already fixed.
			let mut pending: Option<(usize, usize)> = None;
			let before = self.text_replace_rules.clone();
			let rules = &mut self.text_replace_rules;
			for index in 0..rules.len() {
				let mut action: Option<usize> = None;
				ui.horizontal_wrapped(|ui| {
					ui.add(
						egui::TextEdit::singleline(&mut rules[index].find)
							.desired_width(110.0)
							.char_limit(model::MAX_TEXT_REPLACE_FIND_CHARS)
							.hint_text(crate::i18n::translate("settings-text-replace-find")),
					);
					ui.label("→");
					ui.add(
						egui::TextEdit::singleline(&mut rules[index].replace)
							.desired_width(110.0)
							.char_limit(model::MAX_TEXT_REPLACE_REPLACEMENT_CHARS)
							.hint_text(crate::i18n::translate("settings-text-replace-with")),
					);
					ui.checkbox(
						&mut rules[index].whole_word,
						crate::i18n::translate("settings-text-replace-whole-word"),
					);
					ui.add_enabled_ui(index > 0, |ui| {
						if icons::button(
							ui,
							icons::Icon::ArrowUp,
							24.0,
							&crate::i18n::translate("settings-text-replace-move-up"),
						)
						.clicked()
						{
							action = Some(index - 1);
						}
					});
					ui.add_enabled_ui(index + 1 < rules.len(), |ui| {
						if icons::button(
							ui,
							icons::Icon::ArrowDown,
							24.0,
							&crate::i18n::translate("settings-text-replace-move-down"),
						)
						.clicked()
						{
							action = Some(index + 1);
						}
					});
					if icons::button(
						ui,
						icons::Icon::Trash,
						24.0,
						&crate::i18n::translate("settings-text-replace-delete"),
					)
					.clicked()
					{
						action = Some(usize::MAX);
					}
				});
				if let Some(op) = action {
					pending = Some((index, op));
					break;
				}
			}
			if let Some((index, op)) = pending {
				if op == usize::MAX {
					rules.remove(index);
				} else {
					rules.swap(index, op);
				}
			}
			// Refused edits revert with a reason kept until an edit is accepted.
			let control_characters = rules.iter().any(|rule| {
				rule.find.chars().any(char::is_control)
					|| rule.replace.chars().any(char::is_control)
			});
			if control_characters {
				*rules = before.clone();
				self.text_replace_rejection = Some("settings-text-replace-control-chars");
			} else if rules.len() > model::MAX_TEXT_REPLACE_RULES
				|| rules.iter().map(|rule| rule.bytes()).sum::<usize>()
					> model::MAX_TEXT_REPLACE_TOTAL_BYTES
			{
				*rules = before.clone();
				self.text_replace_rejection = Some("settings-text-replace-budget");
			} else if *rules != before {
				self.text_replace_rejection = None;
			}
			if let Some(key) = self.text_replace_rejection {
				ui.label(
					RichText::new(crate::i18n::translate(key))
						.size(13.0)
						.color(design::palette(ui).danger),
				);
			}
			ui.add_space(8.0);
			let mut added = false;
			ui.add_enabled_ui(rules.len() < model::MAX_TEXT_REPLACE_RULES, |ui| {
				if design::button(ui, "settings-text-replace-add", design::ButtonKind::Neutral)
					.clicked()
				{
					rules.push(model::TextReplaceRule::default());
					added = true;
				}
			});
			if added {
				self.text_replace_rejection = None;
			}
			design::hint(ui, "settings-text-replace-description");
		});
	}

	/// How message author rows show account usernames and devices.
	pub(super) fn message_author_rows(&mut self, ui: &mut egui::Ui) {
		let colors = design::palette(ui);
		ui.vertical(|ui| {
			ui.spacing_mut().item_spacing.y = 2.0;
			let title = crate::i18n::translate("settings-username-display");
			ui.label(design::medium(ui, title, 15.0).color(colors.text_strong));
			let detail = crate::i18n::translate("settings-username-display-description");
			ui.label(RichText::new(detail).size(13.0).color(colors.muted));
			ui.add_space(8.0);
			// Three choices do not fit beside the text without wrapping.
			if let Some(selected) = design::segmented(
				ui,
				&[
					"settings-username-off",
					"settings-username-beside",
					"settings-username-replace",
				],
				self.username_display.index(),
			) && let Some(mode) = model::UsernameDisplay::from_index(selected)
			{
				self.username_display = mode;
			}
		});
		design::card_divider(ui);
		design::switch(
			ui,
			"settings-show-device-indicator",
			Some("settings-show-device-indicator-description"),
			&mut self.show_device_indicator,
		);
	}

	/// Built-in presets plus enabled community themes, one swatch each.
	pub(crate) fn colour_preset_settings(&mut self, ui: &mut egui::Ui) {
		design::group(ui, "settings-colour-preset-settings-colour-preset", |ui| {
			self.colour_presets(ui);
		});
	}
	fn colour_presets(&mut self, ui: &mut egui::Ui) {
		let current = design::variant();
		let mut presets: Vec<_> = design::Variant::ALL
			.into_iter()
			.map(|variant| {
				(
					Some(variant),
					None,
					variant.label().to_owned(),
					design::builtin_colors(ui.visuals().dark_mode, variant),
				)
			})
			.collect();
		presets.extend(self.extensions.entries.iter().filter_map(|entry| {
			if !entry.enabled || entry.manifest.kind != extensions::ExtensionKind::Theme {
				return None;
			}
			Some((
				None,
				Some(entry.manifest.id.clone()),
				entry.manifest.name.clone(),
				design::theme_preview_palette(ui, entry.theme_preview.as_ref()?),
			))
		}));
		ui.horizontal_wrapped(|ui| {
			ui.spacing_mut().item_spacing = egui::vec2(12.0, 10.0);
			for (variant, id, label, swatch) in presets {
				let selected = if let Some(active) = &self.extensions.active_theme {
					id.as_ref() == Some(active)
				} else {
					variant == Some(current)
				};
				let response = preset_swatch(ui, &label, &swatch, selected);
				if response.on_hover_text(&label).clicked() && !selected && !self.extensions.busy {
					if let Some(variant) = variant {
						design::set_variant(variant);
						design::apply(ui.ctx());
						self.theme_variant_changed = Some(variant);
					}
					self.extensions
						.queue(ui.ctx(), crate::ExtensionRequest::SelectTheme { id });
				}
			}
		});
	}

	fn activity_settings(&mut self, ui: &mut egui::Ui, state: &State) {
		design::card(ui, |ui| {
			design::switch(
				ui,
				"settings-activity-settings-share-game-activity",
				Some(
					"settings-activity-settings-detect-running-games-and-ask-discord-to-share-them-as",
				),
				&mut self.share_game_activity,
			);
			design::card_divider(ui);
			let playing = self.own_game.is_some() || self.running_game.is_some();
			let action = if self.share_game_activity && state.gateway_connected && !state.demo {
				if self.discord_activity_sharing == Some(false) {
					Some(("settings-activity-enable-on-discord", true))
				} else if self.discord_activity_sharing_retry {
					Some(("settings-activity-check-again", false))
				} else {
					None
				}
			} else {
				None
			};
			// The game itself is shown under Current Game; this row is about sharing it.
			let title = if !self.share_game_activity {
				"settings-activity-sharing-is-off"
			} else if playing {
				"settings-activity-sharing-your-game"
			} else {
				"settings-activity-looking"
			};
			let detail = if state.demo {
				"settings-activity-demo-detail"
			} else {
				self.game_activity_status
			};
			design::row(ui, title, (!detail.is_empty()).then_some(detail), |ui| {
				if let Some((label, enable)) = action {
					ui.add_enabled_ui(!self.discord_activity_sharing_busy, |ui| {
						if design::button(ui, label, design::ButtonKind::Outline).clicked() {
							self.discord_activity_sharing_request = Some(enable);
						}
					});
				}
			});
		});
		self.registered_games_settings(ui, state.demo);
	}

	fn storage_page(&mut self, ui: &mut egui::Ui, state: &State) {
		design::group(
			ui,
			&crate::i18n::translate("settings-storage-page-local-storage"),
			|ui| {
				design::row(
					ui,
					"settings-storage-page-clear-cache",
					Some(
						"settings-storage-page-removes-cached-messages-and-media-drafts-and-your-login-stay",
					),
					|ui| {
						ui.add_enabled_ui(!state.demo, |ui| {
							if design::button(
								ui,
								&crate::i18n::translate("settings-storage-page-clear-cache"),
								design::ButtonKind::Outline,
							)
							.clicked()
							{
								self.clear_cache_requested = true;
							}
						});
					},
				);
				if !state.demo && !self.storage_status.is_empty() {
					design::hint(ui, self.storage_status);
				}
				design::card_divider(ui);
				design::hint(
					ui,
					&crate::i18n::translate(
						"settings-storage-page-messages-and-drafts-are-cached-on-this-device-inside-bounded",
					),
				);
			},
		);
		self.image_cache_settings(ui, state.demo);
		design::group(
			ui,
			&crate::i18n::translate("settings-storage-page-your-privacy"),
			|ui| {
				design::hint(
					ui,
					&crate::i18n::translate(
						"settings-storage-page-serein-does-not-collect-telemetry-or-upload-diagnostics-discord-retains",
					),
				);
			},
		);
	}
}

impl MessagingUi {
	/// Disk budgets for downloaded images, their measured use, and per-cache removal.
	fn image_cache_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		let usage = self.image_cache_usage;
		let detail = |description: &str, partition: model::CachePartition, limit: u32| {
			let used = match usage {
				Some(usage) => crate::i18n::translate_args(
					"settings-image-cache-usage",
					&[
						(
							"used",
							&crate::attachments::format_size(usage[partition as usize].bytes),
						),
						("limit", &cache_size_label(limit)),
					],
				),
				None => crate::i18n::translate("settings-image-cache-usage-unavailable"),
			};
			format!("{} {used}", crate::i18n::translate(description))
		};
		let media = detail(
			"settings-image-cache-media-description",
			model::CachePartition::Media,
			self.image_cache.media_mib,
		);
		let artwork = detail(
			"settings-image-cache-artwork-description",
			model::CachePartition::Artwork,
			self.image_cache.artwork_mib,
		);
		let mut clear = None;
		let cache = &mut self.image_cache;
		design::group(ui, &crate::i18n::translate("settings-image-cache"), |ui| {
			for (index, (title, detail, partition, value, presets)) in [
				(
					"settings-image-cache-media",
					&media,
					model::CachePartition::Media,
					&mut cache.media_mib,
					&model::MEDIA_CACHE_MIB[..],
				),
				(
					"settings-image-cache-artwork",
					&artwork,
					model::CachePartition::Artwork,
					&mut cache.artwork_mib,
					&model::ARTWORK_CACHE_MIB[..],
				),
			]
			.into_iter()
			.enumerate()
			{
				if index > 0 {
					design::card_divider(ui);
				}
				let limit = u64::from(*value) * 1024 * 1024;
				design::row(ui, title, Some(detail), |ui| {
					preset_combo(ui, title, value, presets, |mib| cache_size_label(*mib));
					ui.add_enabled_ui(!demo, |ui| {
						if design::text_action(
							ui,
							&crate::i18n::translate("settings-image-cache-clear"),
						)
						.on_hover_text(crate::i18n::translate(
							"settings-image-cache-clear-description",
						))
						.clicked()
						{
							clear = Some(partition);
						}
					});
				});
				if let Some(usage) = usage {
					crate::settings_page::meter(ui, usage[partition as usize].bytes, limit);
				}
			}
			design::card_divider(ui);
			design::row(
				ui,
				"settings-image-cache-retention",
				Some("settings-image-cache-retention-description"),
				|ui| {
					preset_combo(
						ui,
						"settings-image-cache-retention",
						&mut cache.retention_days,
						&model::CACHE_RETENTION_DAYS,
						|days| {
							crate::i18n::translate_count(
								"settings-image-cache-days",
								usize::from(*days),
								&[],
							)
						},
					);
				},
			);
		});
		if clear.is_some() {
			self.clear_image_cache = clear;
		}
	}
}

/// Compact picker for one bounded preset list.
fn preset_combo<T: Copy + PartialEq>(
	ui: &mut egui::Ui,
	id: &str,
	value: &mut T,
	presets: &[T],
	label: impl Fn(&T) -> String,
) {
	crate::design::Select::from_id_salt(id)
		.selected_text(label(value))
		.width(ui.available_width().min(120.0))
		.show_ui(ui, |ui| {
			for preset in presets {
				ui.selectable_value(value, *preset, label(preset));
			}
		});
}

fn cache_size_label(mib: u32) -> String {
	if mib >= 1024 && mib.is_multiple_of(1024) {
		format!("{} GB", mib / 1024)
	} else {
		format!("{mib} MB")
	}
}

fn account_row(ui: &mut egui::Ui, label: &str, value: &str) {
	let label = crate::i18n::translate_if_key(label);
	let colors = design::palette(ui);
	ui.horizontal(|ui| {
		ui.vertical(|ui| {
			ui.set_width((ui.available_width() - 160.0).max(100.0));
			ui.spacing_mut().item_spacing.y = 2.0;
			ui.label(design::eyebrow(ui, label, colors.muted));
			ui.add(
				egui::Label::new(RichText::new(value).size(15.0).color(colors.text_strong))
					.truncate(),
			);
		});
	});
}

/// Sidebar entry in the settings modal; the selected page uses the strong surface and text.
pub(super) fn nav_icon_item(
	ui: &mut egui::Ui,
	label: &str,
	icon: crate::icons::Icon,
	selected: bool,
) -> egui::Response {
	nav_entry(ui, label, Some(icon), selected)
}
fn nav_entry(
	ui: &mut egui::Ui,
	label: &str,
	icon: Option<crate::icons::Icon>,
	selected: bool,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let colors = design::palette(ui);
	let rtl = design::is_rtl();
	let (rect, response) =
		ui.allocate_exact_size(egui::vec2(ui.available_width(), 34.0), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, &label)
	});
	let hot = response.hovered() || response.has_focus();
	// Hover and selection ease in instead of snapping; idle rows cost no repaint.
	let time = ui.style().animation_time;
	let lit = ui
		.ctx()
		.animate_bool_with_time(response.id.with("nav-hover"), hot, time);
	let chosen =
		ui.ctx()
			.animate_bool_with_time(response.id.with("nav-selected"), selected, time * 1.5);
	if chosen > 0.0 || lit > 0.0 {
		let fill = colors
			.hover
			.gamma_multiply(lit.max(chosen))
			.lerp_to_gamma(colors.selected, chosen);
		ui.painter().rect_filled(rect, 8, fill);
	}
	if chosen > 0.0 {
		let height = 16.0 * egui::emath::easing::cubic_out(chosen);
		let x = if rtl { rect.right() - 3.0 } else { rect.left() };
		ui.painter().rect_filled(
			egui::Rect::from_min_size(
				egui::pos2(x, rect.center().y - height * 0.5),
				egui::vec2(3.0, height),
			),
			2,
			colors.accent,
		);
	}
	if response.has_focus() {
		ui.painter().rect_stroke(
			rect.shrink(1.0),
			8,
			egui::Stroke::new(1.0, colors.accent),
			egui::StrokeKind::Inside,
		);
	}
	let color = if selected {
		colors.text_strong
	} else if hot {
		colors.text
	} else {
		colors.muted
	};
	let mut inset = 12.0;
	if let Some(icon) = icon {
		let center = egui::pos2(rect.left() + 21.0, rect.center().y);
		let glyph = egui::Rect::from_center_size(center, egui::Vec2::splat(18.0));
		crate::icons::paint(ui.painter(), icon, glyph, color);
		inset = 40.0;
	}
	// Long localized page names elide inside the row; hovering shows the full name.
	let mut job = egui::text::LayoutJob::simple_singleline(
		label.clone(),
		egui::FontId::new(15.0, design::medium_family(ui.ctx())),
		color,
	);
	job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - inset - 12.0);
	let galley = ui.painter().layout_job(job);
	let elided = galley.elided;
	let x = if rtl {
		rect.right() - 12.0 - galley.size().x
	} else {
		rect.left() + 12.0
	};
	ui.painter().galley(
		egui::pos2(x, rect.center().y - galley.size().y / 2.0),
		galley,
		color,
	);
	if elided {
		response.on_hover_text(label)
	} else {
		response
	}
}

/// Discord's round close button with the "ESC" hint underneath.
pub(super) fn close_control(ui: &mut egui::Ui) -> egui::Response {
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::vec2(40.0, 56.0), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::labeled(
			egui::Role::Button,
			ui.is_enabled(),
			crate::i18n::translate("settings-close-control-close-settings-esc"),
		)
	});
	let hot = response.hovered() || response.has_focus();
	let center = egui::pos2(rect.center().x, rect.top() + 18.0);
	ui.painter().circle(
		center,
		18.0,
		if hot {
			colors.hover
		} else {
			egui::Color32::TRANSPARENT
		},
		egui::Stroke::new(2.0, if hot { colors.text } else { colors.muted }),
	);
	icons::paint(
		ui.painter(),
		icons::Icon::Close,
		egui::Rect::from_center_size(center, egui::Vec2::splat(16.0)),
		if hot {
			colors.text_strong
		} else {
			colors.muted
		},
	);
	ui.painter().text(
		egui::pos2(rect.center().x, rect.bottom() - 6.0),
		egui::Align2::CENTER_CENTER,
		"ESC",
		egui::FontId::new(11.0, design::semibold_family(ui.ctx())),
		colors.muted,
	);
	response.on_hover_text(crate::i18n::translate(
		"settings-close-control-close-settings-esc",
	))
}

/// Dark, light or system cards with a miniature of each palette and a radio marker.
/// One colour-preset cell: the palette circles, the selection ring and the caption.
fn preset_swatch(
	ui: &mut egui::Ui,
	label: &str,
	swatch: &design::Palette,
	selected: bool,
) -> egui::Response {
	let label = crate::i18n::translate_if_key(label);
	let colors = design::palette(ui);
	let (rect, response) = ui.allocate_exact_size(egui::vec2(76.0, 70.0), egui::Sense::click());
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, &label)
	});
	let painter = &ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
	if response.hovered() || response.has_focus() {
		painter.rect_filled(rect, 6, colors.hover);
	}
	let center = egui::pos2(rect.center().x, rect.top() + 24.0);
	let [top, bottom] = swatch.backdrop.unwrap_or_else(|| {
		// Opaque presets run from their lightest surface to their darkest one.
		let mut surfaces = [swatch.chat, swatch.selected, swatch.base];
		surfaces.sort_by(|a, b| design::luminance(*b).total_cmp(&design::luminance(*a)));
		[surfaces[0], surfaces[2]]
	});
	gradient_circle(painter, center, 20.0, top, bottom);
	painter.circle_stroke(
		center,
		20.0,
		egui::Stroke::new(
			if selected { 2.5 } else { 1.0 },
			if selected {
				colors.accent
			} else {
				colors.border
			},
		),
	);
	if selected {
		painter.circle_filled(center, 10.0, colors.accent);
		icons::paint(
			painter,
			icons::Icon::Check,
			egui::Rect::from_center_size(center, egui::Vec2::splat(12.0)),
			colors.accent_text,
		);
	}
	painter.text(
		egui::pos2(rect.center().x, rect.bottom() - 10.0),
		egui::Align2::CENTER_CENTER,
		&label,
		egui::FontId::proportional(11.0),
		if selected {
			colors.text_strong
		} else {
			colors.muted
		},
	);
	response
}

/// Diagonal gradient from `top` (top-left) to `bottom` (bottom-right), like the window backdrop.
fn gradient_circle(
	painter: &egui::Painter,
	center: egui::Pos2,
	radius: f32,
	top: egui::Color32,
	bottom: egui::Color32,
) {
	const SEGMENTS: u32 = 48;
	let color_at = |offset: egui::Vec2| {
		let t = (offset.x + offset.y) / (2.0 * std::f32::consts::SQRT_2 * radius) + 0.5;
		top.lerp_to_gamma(bottom, t)
	};
	let mut mesh = egui::Mesh::default();
	mesh.colored_vertex(center, color_at(egui::Vec2::ZERO));
	for i in 0..SEGMENTS {
		let offset =
			egui::Vec2::angled(i as f32 * std::f32::consts::TAU / SEGMENTS as f32) * radius;
		mesh.colored_vertex(center + offset, color_at(offset));
		mesh.add_triangle(0, 1 + i, 1 + (i + 1) % SEGMENTS);
	}
	painter.add(egui::Shape::mesh(mesh));
}

/// One switch per cosmetic under a master that shows everything or nothing; Settings and
/// first-run setup share it; setup leaves out the per-cosmetic `details` to fit one screen.
pub(crate) fn cosmetic_switches(
	ui: &mut egui::Ui,
	cosmetics: &mut model::CosmeticPreferences,
	details: bool,
) {
	let mut all = *cosmetics == model::CosmeticPreferences::SHOWN;
	if design::switch(
		ui,
		"settings-cosmetics-all",
		Some("settings-cosmetics-all-description"),
		&mut all,
	)
	.changed()
	{
		*cosmetics = if all {
			model::CosmeticPreferences::SHOWN
		} else {
			model::CosmeticPreferences {
				solid_names: true,
				hide_clan_tags: true,
				..Default::default()
			}
		};
	}
	let mut gradients = !cosmetics.solid_names;
	let mut clan_tags = !cosmetics.hide_clan_tags;
	let switches = [
		(
			"settings-cosmetics-decorations",
			"settings-cosmetics-decorations-description",
			&mut cosmetics.decorations,
		),
		(
			"settings-cosmetics-nameplates",
			"settings-cosmetics-nameplates-description",
			&mut cosmetics.nameplates,
		),
		(
			"settings-cosmetics-effects",
			"settings-cosmetics-effects-description",
			&mut cosmetics.effects,
		),
		(
			"settings-cosmetics-frames",
			"settings-cosmetics-frames-description",
			&mut cosmetics.frames,
		),
		(
			"settings-cosmetics-name-styles",
			"settings-cosmetics-name-styles-description",
			&mut cosmetics.name_styles,
		),
		(
			"settings-cosmetics-gradient-names",
			"settings-cosmetics-gradient-names-description",
			&mut gradients,
		),
		(
			"settings-cosmetics-clan-tags",
			"settings-cosmetics-clan-tags-description",
			&mut clan_tags,
		),
	];
	if details {
		design::card_divider(ui);
		crate::settings_page::more(
			ui,
			"cosmetics",
			"settings-cosmetics-choose",
			"settings-cosmetics-choose-description",
			|ui| {
				for (label, detail, value) in switches {
					design::card_divider(ui);
					design::switch(ui, label, Some(detail), value);
				}
			},
		);
	} else {
		// Labels alone fit two to a row; each row is its own pair so a wrapped label keeps
		// its neighbour level with it.
		design::card_divider(ui);
		ui.spacing_mut().item_spacing.x = 24.0;
		let mut switches = switches.into_iter();
		while let Some((label, _, value)) = switches.next() {
			let next = switches.next();
			ui.columns(2, |columns| {
				design::switch(&mut columns[0], label, None, value);
				if let Some((label, _, value)) = next {
					design::switch(&mut columns[1], label, None, value);
				}
			});
		}
	}
	cosmetics.solid_names = !gradients;
	cosmetics.hide_clan_tags = !clan_tags;
}

pub(crate) fn theme_preference_cards(ui: &mut egui::Ui) {
	const TILE: f32 = 100.0;
	let colors = design::palette(ui);
	let current = ui.ctx().options(|options| options.theme_preference);
	let mut chosen = None;
	ui.horizontal(|ui| {
		ui.spacing_mut().item_spacing.x = 12.0;
		let width = ((ui.available_width() - 24.0) / 3.0).clamp(88.0, 240.0);
		// Narrow tiles (the signed-out appearance popup) cannot hold the long system label.
		for (preference, label) in [
			(
				egui::ThemePreference::Dark,
				"theme-editor-appearance-switch-dark",
			),
			(
				egui::ThemePreference::Light,
				"theme-editor-appearance-switch-light",
			),
			(
				egui::ThemePreference::System,
				if width < 170.0 {
					"language-system"
				} else {
					"settings-appearance-sync-with-system"
				},
			),
		] {
			let label = crate::i18n::translate_if_key(label);
			let selected = current == preference;
			let (rect, response) =
				ui.allocate_exact_size(egui::vec2(width, TILE + 28.0), egui::Sense::click());
			response.widget_info(|| {
				egui::WidgetInfo::selected(egui::Role::RadioButton, true, selected, &label)
			});
			let hot = response.hovered() || response.has_focus();
			let tile = rect.with_max_y(rect.top() + TILE).shrink(3.0);
			let variant = design::variant();
			let painter = ui.painter();
			let half = |dark: bool, clip: egui::Rect| {
				crate::settings_page::window(
					&painter.with_clip_rect(clip.intersect(painter.clip_rect())),
					tile,
					&design::control_colors(dark, variant),
					Default::default(),
				);
			};
			match preference {
				egui::ThemePreference::Dark => half(true, tile),
				egui::ThemePreference::Light => half(false, tile),
				egui::ThemePreference::System => {
					half(true, tile.with_max_x(tile.center().x));
					half(false, tile.with_min_x(tile.center().x));
				}
			}
			painter.rect_stroke(
				tile,
				8,
				if selected {
					egui::Stroke::new(2.0, colors.accent)
				} else {
					egui::Stroke::new(1.0, if hot { colors.muted } else { colors.border })
				},
				egui::StrokeKind::Outside,
			);
			if selected {
				let badge = tile.right_top() + egui::vec2(-4.0, 4.0);
				painter.circle_filled(badge, 9.0, colors.accent);
				icons::paint(
					painter,
					icons::Icon::Check,
					egui::Rect::from_center_size(badge, egui::Vec2::splat(11.0)),
					colors.accent_text,
				);
			}
			painter.text(
				egui::pos2(rect.center().x, rect.bottom() - 11.0),
				egui::Align2::CENTER_CENTER,
				&label,
				egui::FontId::new(13.0, design::medium_family(ui.ctx())),
				if selected || hot {
					colors.text_strong
				} else {
					colors.muted
				},
			);
			if response.clicked() {
				chosen = Some(preference);
			}
		}
	});
	if let Some(preference) = chosen {
		ui.ctx().set_theme(preference);
	}
}

/// The centred column a settings page reads in.
fn column<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
	let room = ui.available_width() - 8.0;
	let width = room.min(crate::settings_page::COLUMN);
	ui.horizontal_top(|ui| {
		ui.spacing_mut().item_spacing.x = 0.0;
		ui.add_space(((room - width) / 2.0).max(0.0));
		ui.vertical(|ui| {
			ui.set_width(width);
			add(ui)
		})
		.inner
	})
	.inner
}

/// The open page's sections under its sidebar entry, joined by a rail that marks the current one.
fn outline_tree(ui: &mut egui::Ui, outline: &mut crate::settings_page::Outline) {
	const ROW: f32 = 28.0;
	if outline.titles.len() < 2 {
		return;
	}
	let colors = design::palette(ui);
	let mut jump = None;
	ui.scope(|ui| {
		ui.spacing_mut().item_spacing.y = 0.0;
		for (index, title) in outline.titles.iter().enumerate() {
			let (rect, response) =
				ui.allocate_exact_size(egui::vec2(ui.available_width(), ROW), egui::Sense::click());
			let selected = outline.active == index;
			response.widget_info(|| {
				egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, title)
			});
			let rail = rect.left() + 21.0;
			ui.painter().vline(
				rail,
				rect.y_range(),
				egui::Stroke::new(2.0, colors.selected),
			);
			if selected {
				ui.painter().vline(
					rail,
					rect.y_range().shrink(5.0),
					egui::Stroke::new(2.0, colors.text_strong),
				);
			}
			let mut job = egui::text::LayoutJob::simple_singleline(
				title.clone(),
				egui::FontId::new(14.0, design::medium_family(ui.ctx())),
				if selected || response.hovered() || response.has_focus() {
					colors.text_strong
				} else {
					colors.muted
				},
			);
			job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 48.0);
			let galley = ui.painter().layout_job(job);
			ui.painter().galley(
				egui::pos2(rect.left() + 40.0, rect.center().y - galley.size().y / 2.0),
				galley,
				colors.muted,
			);
			if response.clicked() {
				jump = Some(index);
			}
		}
	});
	ui.add_space(4.0);
	if let Some(section) = jump {
		outline.jump(section);
	}
}

#[cfg(test)]
mod search_tests {
	use super::{Language, Page, PageQuery};

	#[test]
	fn accessibility_search_uses_local_terms_without_losing_english_aliases() {
		for term in [
			"czcionka",
			"przewijanie",
			"animacje",
			"odstępy",
			"otf",
			"CZCIONKA",
		] {
			assert!(
				Page::Accessibility.matches(&PageQuery::new(term, Language::Polish)),
				"{term}"
			);
		}
		assert!(!Page::Accessibility.matches(&PageQuery::new("czcionka", Language::English)));
		assert!(!Page::Account.matches(&PageQuery::new("czcionka", Language::Polish)));
	}

	#[test]
	fn turkish_accessibility_search_distinguishes_dotted_and_dotless_i() {
		for term in [
			"KAYDIRMA",
			"kaydırma",
			"YAZI TİPİ",
			"YAZI TI\u{307}PI\u{307}",
			"MOTION",
		] {
			assert!(
				Page::Accessibility.matches(&PageQuery::new(term, Language::Turkish)),
				"{term}"
			);
		}
		assert!(Page::MessagingPermissions.matches(&PageQuery::new("izinleri", Language::Turkish)));
		assert!(!Page::Accessibility.matches(&PageQuery::new("KAYDİRMA", Language::Turkish)));
		assert!(!Page::Account.matches(&PageQuery::new("KAYDIRMA", Language::Turkish)));
	}
}

#[cfg(test)]
mod keybind_tests {
	use super::*;

	#[test]
	fn keybinds_shortcut_opens_page_and_respects_ime() {
		let ctx = egui::Context::default();
		let mut view = MessagingUi::default();
		for ime in [true, false] {
			view.ime_active = ime;
			view.settings.query = "theme".into();
			let mut output = ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Key {
						key: egui::Key::Slash,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::COMMAND,
					}],
					..Default::default()
				},
				|ui| view.keybinds_shortcut(ui.ctx()),
			);
			output.textures_delta.clear();
			assert_eq!(view.settings.open, !ime);
			if !ime {
				assert!(view.settings.page == Page::Keybinds);
				assert!(view.settings.query.is_empty());
			}
		}
	}

	/// Recording only lasts while a recorder is on screen. One left behind by closing Settings,
	/// or by leaving the page, kept blocking the in-app mute and deafen shortcuts.
	#[test]
	fn a_recording_ends_once_no_page_shows_its_recorder() {
		let ctx = egui::Context::default();
		let mut view = MessagingUi::default();
		let mut state = State::default();
		let target = crate::keybinds::CaptureTarget::Custom(0);
		for (case, (open, page, kept)) in [
			(true, Page::Keybinds, true),
			(true, Page::Voice, true),
			(true, Page::General, false),
			(false, Page::Keybinds, false),
		]
		.into_iter()
		.enumerate()
		{
			view.settings.open = open;
			view.settings.page = page;
			view.keybind_capture = Some(target);
			let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
				view.show(ui, &mut state);
			});
			output.textures_delta.clear();
			assert_eq!(view.keybind_capture.is_some(), kept, "case {case}");
		}
	}
}
