//! Device update preferences and host-owned status. No transport or filesystem work lives here.
use crate::{MessagingUi, design, icons};

/// One release in the update log, already reduced to plain text by the host.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LogEntry {
	pub version: String,
	/// `YYYY-MM-DD`, empty when the release has no publish date.
	pub date: String,
	/// Section headings ("Features", "Bug Fixes") with their bullet points.
	pub sections: Vec<(String, Vec<String>)>,
}

/// Host-owned update status, kept semantic so changing the UI language also changes
/// an already displayed status. Worker diagnostics remain data, not translation keys.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateStatus {
	#[default]
	NotChecked,
	ChannelNotChecked,
	DemoAvailable,
	DemoReady,
	DemoRestart,
	DebugDisabled,
	PreferencesRequired,
	Downloaded,
	Ready,
	WorkerStopped,
	Preparing,
	RateLimited,
	Checking,
	UpToDate,
	Downloading(String),
	AvailableFlatpak(String),
	AvailableNix(String),
	AvailableCommand {
		version: String,
		command: String,
	},
	Available(String),
	Failed(String),
}

impl UpdateStatus {
	pub fn localized(&self) -> String {
		use crate::i18n::{translate, translate_args};
		let key = match self {
			Self::NotChecked => "updates-not-checked",
			Self::ChannelNotChecked => "updates-status-channel-not-checked",
			Self::DemoAvailable => "updates-status-demo-available",
			Self::DemoReady => "updates-status-demo-ready",
			Self::DemoRestart => "updates-status-demo-restart",
			Self::DebugDisabled => {
				"updates-update-settings-update-checks-are-disabled-in-debug-builds"
			}
			Self::PreferencesRequired => "updates-status-preferences-required",
			Self::Downloaded => "updates-status-downloaded",
			Self::Ready => "updates-status-ready",
			Self::WorkerStopped => "updates-status-worker-stopped",
			Self::Preparing => "updates-status-preparing",
			Self::RateLimited => "updates-status-rate-limited",
			Self::Checking => "updates-status-checking",
			Self::UpToDate => "updates-status-up-to-date",
			Self::Downloading(version) => {
				return translate_args("updates-status-downloading", &[("version", version)]);
			}
			Self::AvailableFlatpak(version) => {
				return translate_args(
					"updates-status-available-flatpak",
					&[("version", version), ("command", "flatpak update")],
				);
			}
			Self::AvailableNix(version) => {
				return translate_args("updates-status-available-nix", &[("version", version)]);
			}
			Self::AvailableCommand { version, command } => {
				return translate_args(
					"updates-status-available-command",
					&[("version", version), ("command", command)],
				);
			}
			Self::Available(version) => {
				return translate_args("updates-status-available", &[("version", version)]);
			}
			Self::Failed(detail) => {
				return translate_args("updates-status-failed", &[("detail", detail)]);
			}
		};
		translate(key)
	}
}

pub struct Updates {
	pub auto_update: bool,
	pub nightly: bool,
	pub status: UpdateStatus,
	pub busy: bool,
	pub available: bool,
	pub ready: bool,
	pub supported: bool,
	pub flatpak: bool,
	pub linux_update_cmd: Option<String>,
	pub progress: Option<f32>,
	pub check_requested: bool,
	pub download_requested: bool,
	pub restart_requested: bool,
	pub copied_diagnostics: Option<f64>,
	/// Feedback for the copy button of the update status in the settings page.
	pub copied_status: Option<f64>,
	/// Feedback for the copy button of the diagnostic log's recent lines.
	pub copied_log: Option<f64>,
	pub copied_command: Option<f64>,
	/// Ready flag the sidebar banner was dismissed at, so a later stage prompts again.
	pub banner_dismissed: Option<bool>,
	/// Recent releases on the selected channel, newest first.
	pub log: Vec<LogEntry>,
	/// Expanded-entry choice for the log: outer None = no choice yet (the
	/// newest entry expands), Some(None) = all collapsed by the visitor,
	/// Some(Some(version)) = that version is expanded.
	pub log_expanded: Option<Option<String>>,
}
impl Default for Updates {
	fn default() -> Self {
		Self {
			auto_update: false,
			nightly: true,
			status: UpdateStatus::default(),
			busy: false,
			available: false,
			ready: false,
			supported: false,
			flatpak: false,
			linux_update_cmd: None,
			progress: None,
			check_requested: false,
			download_requested: false,
			restart_requested: false,
			copied_diagnostics: None,
			copied_status: None,
			copied_log: None,
			copied_command: None,
			banner_dismissed: None,
			log: Vec::new(),
			log_expanded: None,
		}
	}
}
impl MessagingUi {
	/// Whether the account card grows an update row, which it does only while Serein's own
	/// title bar is hidden: the title-bar button is the only other place the prompt appears.
	pub(super) fn shows_update_banner(&mut self) -> bool {
		if self.shows_title_bar() {
			return false;
		}
		if !self.updates.available && !self.updates.ready {
			self.updates.banner_dismissed = None;
			return false;
		}
		self.updates.banner_dismissed != Some(self.updates.ready)
	}

	/// Update prompt stacked into the account card, the way a call grows its own section.
	/// Tinted with the accent colour (rather than plain link-coloured text on the card's flat
	/// background) so it reads as a distinct, tappable banner instead of a stray line of text.
	pub(super) fn update_banner(&mut self, ui: &mut egui::Ui) {
		let ready = self.updates.ready;
		let colors = design::palette(ui);
		let (label, icon) = if ready {
			(
				"updates-shows-update-banner-restart-to-update",
				icons::Icon::Reload,
			)
		} else if self.updates.busy {
			(
				"updates-shows-update-banner-updating",
				icons::Icon::Download,
			)
		} else {
			(
				"updates-shows-update-banner-update-available",
				icons::Icon::Download,
			)
		};
		let label = crate::i18n::translate_if_key(label);
		let status = self.updates.status.localized();
		// Reserve the row and interact with it *before* the dismiss button below is added, so
		// that button (registered after, "updates-shows-update-banner-on-top") keeps first claim on an overlapping click.
		let (rect, response) =
			ui.allocate_exact_size(egui::vec2(ui.available_width(), 32.0), egui::Sense::click());
		let hovered = response.hovered() || response.has_focus();
		ui.painter().rect_filled(
			rect,
			egui::CornerRadius {
				nw: 8,
				ne: 8,
				sw: 0,
				se: 0,
			},
			colors
				.accent
				.gamma_multiply(if hovered { 0.18 } else { 0.12 }),
		);
		let mut content = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(rect.shrink2(egui::vec2(10.0, 0.0)))
				.layout(egui::Layout::left_to_right(egui::Align::Center)),
		);
		let ui = &mut content;
		ui.spacing_mut().item_spacing.x = 8.0;
		let (mark, _) = ui.allocate_exact_size(egui::vec2(15.0, 15.0), egui::Sense::hover());
		icons::paint(ui.painter(), icon, mark, colors.accent);
		ui.add(
			egui::Label::new(design::medium(ui, &label, 12.0).color(colors.accent))
				.truncate()
				.selectable(false),
		);
		let mut dismiss = false;
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
			dismiss = icons::button(
				ui,
				icons::Icon::Close,
				18.0,
				&crate::i18n::translate("updates-update-banner-dismiss-update"),
			)
			.clicked();
		});
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &label));
		let open = !dismiss && response.on_hover_text(status).clicked();
		if dismiss {
			self.updates.banner_dismissed = Some(ready);
		}
		if open {
			self.open_update_settings();
		}
	}

	/// Gateway-recovery notice stacked into the account card, styled like the update banner but
	/// tinted with the warning colour. The whole row requests an immediate reconnect.
	/// `connecting`: the saved navigation is shown while the first connection is still being
	/// made, which a reconnect request cannot speed up, so the row is a plain status.
	pub(super) fn reconnecting_banner(&mut self, ui: &mut egui::Ui, first: bool, connecting: bool) {
		let colors = design::palette(ui);
		let label = if connecting {
			format!(
				"{}…",
				crate::i18n::translate("main-restoring-connecting-to-discord")
			)
		} else {
			crate::i18n::translate("reconnecting")
		};
		let action = crate::i18n::translate("reconnect-now");
		let tint = if connecting {
			colors.muted
		} else {
			colors.warning
		};
		let (rect, response) = ui.allocate_exact_size(
			egui::vec2(ui.available_width(), if connecting { 46.0 } else { 32.0 }),
			if connecting {
				egui::Sense::hover()
			} else {
				egui::Sense::click()
			},
		);
		let hovered = !connecting && (response.hovered() || response.has_focus());
		let top = if first { 8 } else { 0 };
		ui.painter().rect_filled(
			rect,
			egui::CornerRadius {
				nw: top,
				ne: top,
				sw: 0,
				se: 0,
			},
			tint.gamma_multiply(if hovered { 0.18 } else { 0.12 }),
		);
		let mut content = ui.new_child(
			egui::UiBuilder::new()
				.max_rect(rect.shrink2(egui::vec2(10.0, 0.0)))
				.layout(egui::Layout::left_to_right(egui::Align::Center)),
		);
		let ui = &mut content;
		ui.spacing_mut().item_spacing.x = 8.0;
		let (mark, _) = ui.allocate_exact_size(egui::vec2(15.0, 15.0), egui::Sense::hover());
		icons::paint(ui.painter(), icons::Icon::Reload, mark, tint);
		if connecting {
			ui.vertical(|ui| {
				ui.add(
					egui::Label::new(design::medium(ui, &label, 12.0).color(tint))
						.truncate()
						.selectable(false),
				);
				ui.add(
					egui::Label::new(
						design::medium(
							ui,
							crate::i18n::translate("startup-snapshot-saved-view"),
							11.0,
						)
						.color(colors.muted),
					)
					.truncate()
					.selectable(false),
				);
			});
		} else {
			ui.add(
				egui::Label::new(design::medium(ui, &label, 12.0).color(tint))
					.truncate()
					.selectable(false),
			);
		}
		if connecting {
			response.widget_info(|| {
				egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), &label)
			});
			return;
		}
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
			let color = if hovered {
				colors.warning
			} else {
				colors.warning.gamma_multiply(0.75)
			};
			ui.add(
				egui::Label::new(design::medium(ui, &action, 11.0).color(color))
					.truncate()
					.selectable(false),
			);
		});
		response.widget_info(|| {
			egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &action)
		});
		if response.clicked() {
			self.reconnect_requested = true;
		}
	}

	/// Formats system and client environment details for GitHub issue reports.
	pub fn diagnostic_info(&self, ctx: &egui::Context) -> String {
		let os = std::env::consts::OS;
		let arch = std::env::consts::ARCH;
		let channel = match self.build.channel {
			design::Channel::Stable => "Stable",
			design::Channel::Nightly => "Nightly",
			design::Channel::Dev => "Dev",
		};
		let theme_mode = match ctx.theme() {
			egui::Theme::Dark => "Dark",
			egui::Theme::Light => "Light",
		};
		let theme_variant = design::variant().label();
		let scale = ctx.pixels_per_point();
		let update_channel = if self.updates.nightly {
			"Nightly"
		} else {
			"Production"
		};

		#[cfg(target_os = "linux")]
		let session_type = std::env::var("XDG_SESSION_TYPE")
			.map(|s| format!(" ({s})"))
			.unwrap_or_default();
		#[cfg(not(target_os = "linux"))]
		let session_type = "";

		#[cfg(target_os = "linux")]
		let package_type = if self.updates.flatpak {
			"\n- **Packaging:** Flatpak".to_owned()
		} else if let Some(cmd) = &self.updates.linux_update_cmd {
			let mgr = if cmd.contains("dnf") {
				"DNF (RPM)"
			} else if cmd.contains("apt") {
				"APT (DEB)"
			} else if cmd.contains("pacman") {
				"Pacman (Arch)"
			} else if cmd.contains("zypper") {
				"Zypper (RPM)"
			} else {
				"Native Package"
			};
			format!("\n- **Packaging:** {mgr}")
		} else {
			"\n- **Packaging:** Native / AppImage".to_owned()
		};
		#[cfg(not(target_os = "linux"))]
		let package_type = "";

		// The adapter and the preference that chose it are what graphics reports hinge on.
		let graphics = if self.gpu_adapter.is_empty() {
			String::new()
		} else {
			format!(
				"\n- **Graphics:** {} ({} preference; requested API: {}{})",
				self.gpu_adapter,
				self.gpu_preference.label(),
				self.startup_graphics_api.label(),
				if self.graphics_api_env_override {
					"; WGPU_BACKEND override"
				} else {
					""
				}
			)
		};

		format!(
			"- **Serein Version:** {} ({channel})\n- **Operating System:** {os} ({arch}){session_type}{package_type}{graphics}\n- **Display Scale:** {scale:.2}\n- **Theme:** {theme_mode} ({theme_variant})\n- **Update Channel:** {update_channel}\n- **Auto Update:** {}",
			self.build.version,
			if self.updates.auto_update {
				"Enabled"
			} else {
				"Disabled"
			}
		)
	}

	/// Copies formatted diagnostics to clipboard and sets a temporary feedback countdown.
	pub fn copy_diagnostic_info(&mut self, ctx: &egui::Context) {
		let info = self.diagnostic_info(ctx);
		ctx.copy_text(info);
		self.updates.copied_diagnostics = Some(ctx.input(|i| i.time) + 2.5);
		ctx.request_repaint_after(std::time::Duration::from_secs(3));
	}

	/// Version, update controls and support tools: the Updates settings page, also offered on the
	/// sign-in screen.
	pub(super) fn update_settings(&mut self, ui: &mut egui::Ui, demo: bool) {
		let colors = design::palette(ui);
		design::card(ui, |ui| {
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 14.0;
				let (badge, _) =
					ui.allocate_exact_size(egui::Vec2::splat(44.0), egui::Sense::hover());
				ui.painter()
					.rect_filled(badge, 12, colors.accent.gamma_multiply(0.16));
				crate::icons::paint(
					ui.painter(),
					crate::icons::Icon::Serein,
					badge.shrink(10.0),
					colors.accent,
				);
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					if self.updates.ready {
						ui.add_enabled_ui(!self.updates.busy, |ui| {
							if design::button(
								ui,
								&crate::i18n::translate(
									"updates-update-settings-restart-to-update",
								),
								design::ButtonKind::Primary,
							)
							.clicked()
							{
								self.updates.restart_requested = true;
							}
						});
					} else if self.updates.available && self.updates.supported {
						ui.add_enabled_ui(!self.updates.busy, |ui| {
							if design::button(
								ui,
								&crate::i18n::translate("updates-update-settings-download-update"),
								design::ButtonKind::Primary,
							)
							.clicked()
							{
								self.updates.download_requested = true;
							}
						});
					} else {
						let allowed = (!cfg!(debug_assertions) || demo) && !self.updates.busy;
						ui.add_enabled_ui(allowed, |ui| {
							if design::button(
								ui,
								&crate::i18n::translate(
									"updates-update-settings-check-for-updates",
								),
								design::ButtonKind::Outline,
							)
							.on_disabled_hover_text(crate::i18n::translate_if_key(
								if cfg!(debug_assertions) && !demo {
									"updates-update-settings-update-checks-are-disabled-in-debug-builds"
								} else {
									"updates-update-settings-finish-the-current-update-before-checking-again"
								},
							))
							.clicked()
							{
								self.updates.check_requested = true;
							}
						});
					}
					if self.updates.busy {
						ui.add(egui::Spinner::new().size(16.0));
					}
					ui.vertical(|ui| {
						ui.spacing_mut().item_spacing.y = 2.0;
						ui.label(
							design::semibold(ui, format!("Serein {}", self.build.version), 17.0)
								.color(colors.text_strong),
						);
						// The status can carry the helper's exit details and a long log tail,
						// so it is truncated on screen but full on hover and copyable.
						// Lay the button out first so the label truncates in the space
						// left after the button instead of running underneath it.
						ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
							ui.spacing_mut().item_spacing.x = 8.0;
							let status = self.updates.status.localized();
							let copied = self
								.updates
								.copied_status
								.is_some_and(|until| ui.input(|i| i.time) < until);
							if design::button(
								ui,
								&crate::i18n::translate(if copied {
									"updates-update-settings-copied"
								} else {
									"updates-update-settings-copy"
								}),
								design::ButtonKind::Outline,
							)
							.clicked()
							{
								let now = ui.input(|i| i.time);
								ui.ctx().copy_text(status.clone());
								let until = now + 2.5;
								self.updates.copied_status = Some(until);
								ui.ctx()
									.request_repaint_after(std::time::Duration::from_secs_f64(
										(until - now).max(0.0),
									));
							}
							ui.add(
								egui::Label::new(
									egui::RichText::new(&status).size(13.0).color(colors.muted),
								)
								.truncate(),
							)
							.on_hover_text(&status);
						});
					});
				});
			});
			if let Some(progress) = self.updates.progress {
				ui.add_space(10.0);
				ui.add(
					egui::ProgressBar::new(progress)
						.desired_height(6.0)
						.corner_radius(3)
						.fill(colors.accent),
				);
			}
			if self.updates_save_failed && !demo {
				ui.add_space(10.0);
				design::notice(
					ui,
					design::Level::Warning,
					&crate::i18n::translate(
						"updates-update-settings-could-not-load-or-save-update-preferences-changes-may-not",
					),
				);
			}
			self.update_log(ui);
		});
		design::group(
			ui,
			&crate::i18n::translate("updates-update-settings-preferences"),
			|ui| {
				ui.add_enabled_ui(self.updates.supported || demo, |ui| {
					design::switch(
						ui,
						"updates-update-settings-auto-update",
						Some(
							"updates-update-settings-download-updates-in-the-background-restart-when-you-are-ready",
						),
						&mut self.updates.auto_update,
					);
				});
				design::card_divider(ui);
				design::row(
					ui,
					"updates-update-settings-release-channel",
					Some(if self.updates.nightly {
						"updates-update-settings-early-builds-with-the-newest-changes-nightly-releases-can-be"
					} else {
						"updates-update-settings-published-stable-releases-switching-channels-never-installs-an-older-ver"
					}),
					|ui| {
						crate::design::Select::from_id_salt("update-release-channel")
							.selected_text(crate::i18n::translate_if_key(
								&(if self.updates.nightly {
									crate::i18n::translate("updates-update-settings-nightly")
								} else {
									crate::i18n::translate("updates-update-settings-production")
								}),
							))
							.width(ui.available_width().min(160.0))
							.show_ui(ui, |ui| {
								ui.selectable_value(
									&mut self.updates.nightly,
									false,
									crate::i18n::translate("updates-update-settings-production"),
								);
								ui.selectable_value(
									&mut self.updates.nightly,
									true,
									crate::i18n::translate("updates-update-settings-nightly"),
								);
							});
					},
				);
				if !demo {
					if self.updates.flatpak {
						design::hint(
							ui,
							&crate::i18n::translate(
								"updates-update-settings-flatpak-manages-updates-via-its-repository-run-flatpak-update-or",
							),
						);
					} else if !self.updates.supported {
						if let Some(cmd) = &self.updates.linux_update_cmd {
							design::card_divider(ui);
							let copied_cmd = self
								.updates
								.copied_command
								.is_some_and(|until| ui.input(|i| i.time) < until);
							let cmd = cmd.clone();
							design::row(
								ui,
								"updates-update-settings-package-manager-updates",
								Some(
									"updates-update-settings-serein-was-installed-via-your-distribution-run-this-in-a",
								),
								|ui| {
									if design::button(
										ui,
										&crate::i18n::translate_if_key(if copied_cmd {
											"updates-update-settings-copied"
										} else {
											"updates-update-settings-copy-command"
										}),
										design::ButtonKind::Outline,
									)
									.clicked()
									{
										ui.ctx().copy_text(cmd.clone());
										self.updates.copied_command =
											Some(ui.input(|i| i.time) + 2.5);
										ui.ctx().request_repaint_after(
											std::time::Duration::from_secs(3),
										);
									}
								},
							);
							ui.add_space(6.0);
							egui::Frame::new()
								.fill(colors.base)
								.corner_radius(6)
								.inner_margin(egui::Margin::symmetric(10, 6))
								.show(ui, |ui| {
									ui.set_width(ui.available_width());
									ui.monospace(&cmd);
								});
						} else {
							design::hint(
								ui,
								&crate::i18n::translate(
									"updates-update-settings-in-app-installation-requires-a-macos-or-windows-release-package",
								),
							);
						}
					}
				}
			},
		);
		design::group(
			ui,
			&crate::i18n::translate("updates-update-settings-support-diagnostics"),
			|ui| {
				let copied = self
					.updates
					.copied_diagnostics
					.is_some_and(|until| ui.input(|i| i.time) < until);
				let mut copying = false;
				let mut saving = false;
				design::row(
					ui,
					"updates-update-settings-issue-diagnostics",
					Some(
						"updates-update-settings-copy-system-and-client-environment-details-formatted-for-github-issue",
					),
					|ui| {
						if design::button(
							ui,
							&crate::i18n::translate("updates-update-settings-save-diagnostics"),
							design::ButtonKind::Outline,
						)
						.clicked()
						{
							saving = true;
						}
						if design::button(
							ui,
							&crate::i18n::translate_if_key(if copied {
								"updates-update-settings-copied"
							} else {
								"updates-update-settings-copy"
							}),
							design::ButtonKind::Outline,
						)
						.clicked()
						{
							copying = true;
						}
					},
				);
				if copying {
					self.copy_diagnostic_info(ui.ctx());
				}
				if saving {
					self.diagnostics_save_requested = true;
				}
				if let Some(path) = &self.diagnostics_saved_path {
					// The file the owner should attach; naming it is enough, no new copy needed.
					let colors = design::palette(ui);
					ui.add_space(4.0);
					ui.add(
						egui::Label::new(egui::RichText::new(path).size(12.0).color(colors.muted))
							.wrap(),
					);
				}
				design::card_divider(ui);
				let copied_log = self
					.updates
					.copied_log
					.is_some_and(|until| ui.input(|i| i.time) < until);
				design::row(
					ui,
					"updates-update-settings-diagnostic-log",
					Some(if self.diagnostics_log_failed {
						"updates-update-settings-the-log-folder-could-not-be-written"
					} else {
						"updates-update-settings-timings-stages-and-failures-in-one-local-file-no-account-channel-or"
					}),
					|ui| {
						crate::design::Select::from_id_salt("diagnostic-log-level")
							.selected_text(log_level_label(self.diagnostics_log))
							.width(ui.available_width().min(160.0))
							.show_ui(ui, |ui| {
								for level in diagnostics::Level::ALL {
									ui.selectable_value(
										&mut self.diagnostics_log,
										level,
										log_level_label(level),
									);
								}
							});
					},
				);
				if self.diagnostics_log != diagnostics::Level::Off
					&& let Some(path) = &self.diagnostics_log_path
				{
					// The file is named where the owner enables the log, so a report can be found
					// without guessing which of Serein's folders holds it; a warning colour marks
					// a folder the system refused to open, whose path the host copied instead.
					let colors = design::palette(ui);
					let color = if self.diagnostics_log_open_failed {
						colors.warning
					} else {
						colors.muted
					};
					ui.add_space(4.0);
					ui.add(
						egui::Label::new(egui::RichText::new(path).size(12.0).color(color)).wrap(),
					);
				}
				design::card_divider(ui);
				design::row(
					ui,
					"updates-update-settings-copy-recent-lines",
					None,
					|ui| {
						if design::button(
							ui,
							&crate::i18n::translate_if_key(if copied_log {
								"updates-update-settings-copied"
							} else {
								"updates-update-settings-copy"
							}),
							design::ButtonKind::Outline,
						)
						.clicked()
						{
							ui.ctx().copy_text(diagnostics::recent(200));
							self.updates.copied_log = Some(ui.input(|i| i.time) + 2.5);
							ui.ctx()
								.request_repaint_after(std::time::Duration::from_secs(3));
						}
						if design::button(
							ui,
							&crate::i18n::translate("updates-update-settings-open-folder"),
							design::ButtonKind::Outline,
						)
						.clicked()
						{
							self.open_log_folder_requested = true;
						}
					},
				);
			},
		);
	}
}

/// The interface name of each diagnostic log level.
fn log_level_label(level: diagnostics::Level) -> String {
	crate::i18n::translate(match level {
		diagnostics::Level::Off => "updates-update-settings-log-off",
		diagnostics::Level::Error => "updates-update-settings-log-errors",
		diagnostics::Level::Warn => "updates-update-settings-log-warnings",
		diagnostics::Level::Info => "updates-update-settings-log-events",
		diagnostics::Level::Debug => "updates-update-settings-log-everything",
	})
}

/// Resolves the expanded log entry from the stored choice: no choice yet
/// expands the newest entry, an explicit collapse expands nothing, and a
/// stale choice falls back to the newest entry.
fn expanded_log_entry<'a>(log: &'a [LogEntry], choice: &Option<Option<String>>) -> Option<&'a str> {
	match choice {
		Some(Some(version)) => log
			.iter()
			.find(|entry| &entry.version == version)
			.or_else(|| log.first())
			.map(|entry| entry.version.as_str()),
		Some(None) => None,
		None => log.first().map(|entry| entry.version.as_str()),
	}
}

impl MessagingUi {
	/// Recent releases on the channel with their notes, rendered inside the
	/// updater card under its header. Entries form an accordion: the newest
	/// (or the visitor's last choice) is expanded and expanding another entry
	/// collapses the rest. The running build's entry is titled by its
	/// relationship to this installation instead of repeating its version,
	/// which the card header already shows.
	fn update_log(&mut self, ui: &mut egui::Ui) {
		if self.updates.log.is_empty() {
			self.updates.log_expanded = None;
			return;
		}
		let expanded =
			expanded_log_entry(&self.updates.log, &self.updates.log_expanded).map(str::to_owned);
		self.updates.log_expanded = Some(expanded.clone());
		let mut requested: Option<Option<String>> = None;
		let colors = design::palette(ui);
		design::card_divider(ui);
		for (index, entry) in self.updates.log.iter().enumerate() {
			if index > 0 {
				design::card_divider(ui);
			}
			let open = expanded.as_deref() == Some(entry.version.as_str());
			let title = if entry.version == self.build.version {
				crate::i18n::translate("updates-update-log-in-this-update")
			} else {
				format!("Serein {}", entry.version)
			};
			let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(
				ui.ctx(),
				ui.make_persistent_id(("update-log", &entry.version)),
				open,
			);
			state.set_open(open);
			let mut toggle = false;
			let mut header = state.show_header(ui, |ui| {
				toggle |= ui
					.add(
						egui::Label::new(
							design::semibold(ui, title, 14.0).color(colors.text_strong),
						)
						.sense(egui::Sense::click()),
					)
					.clicked();
			});
			if toggle {
				header.toggle();
			}
			if header.is_open() != open {
				requested = Some(header.is_open().then(|| entry.version.clone()));
			}
			header.body(|ui| {
				if !entry.date.is_empty() {
					ui.label(
						egui::RichText::new(&entry.date)
							.size(12.0)
							.color(colors.muted),
					);
				}
				for (heading, items) in &entry.sections {
					if !heading.is_empty() {
						ui.add_space(4.0);
						ui.label(design::semibold(ui, heading, 13.0).color(colors.text_strong));
					}
					for item in items {
						ui.horizontal_top(|ui| {
							ui.label(
								egui::RichText::new("\u{2022}")
									.size(13.0)
									.color(colors.muted),
							);
							ui.add(egui::Label::new(egui::RichText::new(item).size(13.0)).wrap());
						});
					}
				}
			});
		}
		if let Some(requested) = requested {
			self.updates.log_expanded = Some(requested);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::UpdateStatus;
	use crate::{MessagingUi, State, i18n, updates::LogEntry};

	#[test]
	fn existing_update_statuses_follow_language_changes_and_preserve_arguments() {
		let version = "99.1.0-nightly.123.1";
		let command = "sudo dnf upgrade serein";
		let detail = "diagnostic { $version }: updates-not-checked";
		let cases = [
			(UpdateStatus::NotChecked, vec![]),
			(UpdateStatus::ChannelNotChecked, vec![]),
			(UpdateStatus::DemoAvailable, vec!["99.0.0"]),
			(UpdateStatus::DemoReady, vec![]),
			(UpdateStatus::DemoRestart, vec![]),
			(UpdateStatus::DebugDisabled, vec![]),
			(UpdateStatus::PreferencesRequired, vec![]),
			(UpdateStatus::Downloaded, vec![]),
			(UpdateStatus::Ready, vec![]),
			(UpdateStatus::WorkerStopped, vec![]),
			(UpdateStatus::Preparing, vec![]),
			(UpdateStatus::RateLimited, vec![]),
			(UpdateStatus::Checking, vec![]),
			(UpdateStatus::UpToDate, vec![]),
			(UpdateStatus::Downloading(version.into()), vec![version]),
			(
				UpdateStatus::AvailableFlatpak(version.into()),
				vec![version, "flatpak update"],
			),
			(
				UpdateStatus::AvailableNix(version.into()),
				vec![version, "Nix"],
			),
			(
				UpdateStatus::AvailableCommand {
					version: version.into(),
					command: command.into(),
				},
				vec![version, command],
			),
			(UpdateStatus::Available(version.into()), vec![version]),
			(UpdateStatus::Failed(detail.into()), vec![detail]),
		];
		for (status, arguments) in cases {
			i18n::set_current(i18n::Language::English);
			let english = status.localized();
			assert!(!english.starts_with("Unknown localization key:"));
			for language in i18n::Language::ALL
				.into_iter()
				.filter(|l| !matches!(*l, i18n::Language::System | i18n::Language::English))
			{
				i18n::set_current(language);
				let localized = status.localized();
				assert_ne!(localized, english, "{language:?}: {status:?}");
				assert!(!localized.trim().is_empty());
				assert!(!localized.starts_with("Unknown localization key:"));
				for arg in &arguments {
					assert!(localized.contains(*arg), "{language:?}: {localized}");
				}
			}
			i18n::set_current(i18n::Language::English);
			assert_eq!(status.localized(), english);
		}
	}

	/// Rectangles of the banner's text and icon shapes, in paint order.
	fn scan(
		ctx: &egui::Context,
		view: &mut MessagingUi,
		state: &mut State,
	) -> (Vec<(String, egui::Rect)>, Vec<egui::Rect>) {
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1200.0, 760.0),
				)),
				focused: true,
				..Default::default()
			},
			|ui| {
				view.show(ui, state);
			},
		);
		let mut text = Vec::new();
		let mut images = Vec::new();
		fn walk(
			shape: &egui::Shape,
			text: &mut Vec<(String, egui::Rect)>,
			images: &mut Vec<egui::Rect>,
		) {
			match shape {
				egui::Shape::Text(shape) => text.push((
					shape.galley.job.text.clone(),
					egui::Rect::from_min_size(shape.pos, shape.galley.size()),
				)),
				egui::Shape::Mesh(mesh) => images.push(mesh.calc_bounds()),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						walk(shape, text, images);
					}
				}
				_ => {}
			}
		}
		for shape in &output.shapes {
			walk(&shape.shape, &mut text, &mut images);
		}
		output.drop_without_applying_deltas();
		(text, images)
	}

	fn banner(entries: &[(String, egui::Rect)]) -> Option<egui::Rect> {
		entries
			.iter()
			.find(|(label, rect)| label == "Update available" && rect.top() > 100.0)
			.map(|(_, rect)| *rect)
	}

	#[test]
	fn dismissing_the_banner_hides_it_until_the_update_is_ready() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut state = test_support::demo_state();
		let mut view = MessagingUi {
			hide_title_bar: true,
			..Default::default()
		};
		view.updates.available = true;
		scan(&ctx, &mut view, &mut state);
		let (text, images) = scan(&ctx, &mut view, &mut state);
		let prompt = banner(&text).expect("sidebar update prompt");
		let close = images
			.iter()
			.filter(|rect| {
				rect.width() < 24.0
					&& rect.center().x < 400.0
					&& (rect.center().y - prompt.center().y).abs() < 14.0
			})
			.max_by(|a, b| a.center().x.total_cmp(&b.center().x))
			.copied()
			.expect("dismiss button");
		assert!(close.center().x > prompt.right(), "{close:?} {prompt:?}");
		let click = |ctx: &egui::Context, view: &mut MessagingUi, state: &mut State, pos| {
			for pressed in [true, false] {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(1200.0, 760.0),
						)),
						focused: true,
						events: vec![
							egui::Event::PointerMoved(pos),
							egui::Event::PointerButton {
								pos,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
						..Default::default()
					},
					|ui| {
						view.show(ui, state);
					},
				);
				output.drop_without_applying_deltas();
			}
		};
		click(&ctx, &mut view, &mut state, close.center());
		assert!(banner(&scan(&ctx, &mut view, &mut state).0).is_none());
		assert!(!view.settings.open, "dismissing must not open settings");
		// A finished download is a new prompt, so it speaks up again.
		view.updates.ready = true;
		let (text, _) = scan(&ctx, &mut view, &mut state);
		assert!(
			text.iter()
				.any(|(label, rect)| label == "Restart to update" && rect.top() > 100.0)
		);
	}

	#[test]
	fn expanding_a_log_entry_collapses_the_others_and_can_close_all() {
		let ctx = egui::Context::default();
		crate::fonts::install(&ctx);
		crate::design::apply(&ctx);
		let mut state = test_support::demo_state();
		let mut view = MessagingUi {
			hide_title_bar: true,
			..Default::default()
		};
		view.updates.log = ["3.0.0", "2.0.0", "1.0.0"]
			.into_iter()
			.map(|version| LogEntry {
				version: version.into(),
				sections: vec![("Features".into(), vec![format!("notes for {version}")])],
				..Default::default()
			})
			.collect();
		view.open_update_settings();
		let (text, _) = scan(&ctx, &mut view, &mut state);
		assert!(
			text.iter().any(|(label, _)| label == "notes for 3.0.0"),
			"newest entry starts expanded"
		);
		assert!(!text.iter().any(|(label, _)| label == "notes for 2.0.0"));
		let second = text
			.iter()
			.find(|(label, _)| label == "Serein 2.0.0")
			.map(|(_, rect)| rect.center())
			.expect("second entry title");
		let click = |ctx: &egui::Context, view: &mut MessagingUi, state: &mut State, pos| {
			for pressed in [true, false] {
				let output = ctx.run_ui(
					egui::RawInput {
						screen_rect: Some(egui::Rect::from_min_size(
							egui::Pos2::ZERO,
							egui::vec2(1200.0, 760.0),
						)),
						focused: true,
						events: vec![
							egui::Event::PointerMoved(pos),
							egui::Event::PointerButton {
								pos,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
						..Default::default()
					},
					|ui| {
						view.show(ui, state);
					},
				);
				output.drop_without_applying_deltas();
			}
		};
		click(&ctx, &mut view, &mut state, second);
		assert_eq!(view.updates.log_expanded, Some(Some("2.0.0".into())));
		click(&ctx, &mut view, &mut state, second);
		assert_eq!(view.updates.log_expanded, Some(None));
		scan(&ctx, &mut view, &mut state);
		assert_eq!(
			view.updates.log_expanded,
			Some(None),
			"a closed accordion stays closed on later frames"
		);
	}
}
