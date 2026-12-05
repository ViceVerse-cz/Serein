//! One permission-checked, session-only server settings draft.
use crate::skeleton::form as pending;
use crate::{MessagingUi, avatars::Avatars, design, dialog};
use client_core::{Command, State};
use egui::Color32;
use model::{
	Id, Patch,
	server_settings::{Edit, Settings, Trait},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Page {
	#[default]
	Profile,
	Engagement,
	Safety,
	Emoji,
	Stickers,
	Members,
	Roles,
	Invites,
	Integrations,
	AuditLog,
}
impl Page {
	/// Title and supporting line of the pages laid out here; the other pages head themselves.
	fn heading(self) -> Option<(&'static str, &'static str)> {
		match self {
			Self::Profile => Some((
				"server-settings-profile-form-server-profile",
				"server-settings-profile-form-customize-how-your-server-appears-in-invite-links-and-if",
			)),
			Self::Engagement => Some((
				"server-settings-engagement-engagement",
				"server-settings-engagement-manage-settings-that-help-keep-your-server-active",
			)),
			Self::Safety => Some((
				"server-settings-page-safety",
				"server-settings-safety-subtitle",
			)),
			_ => None,
		}
	}
	fn allowed(self, state: &State, guild: Id) -> bool {
		match self {
			Self::Profile | Self::Engagement | Self::Safety => state.can_manage_guild(guild),
			Self::Emoji => state.can_open_emoji_settings(guild),
			Self::Stickers => state.can_open_sticker_settings(guild),
			Self::Members => state.can_open_member_settings(guild),
			Self::Roles => state.can_open_role_settings(guild),
			Self::Invites => state.can_open_invite_settings(guild),
			Self::Integrations => state.can_open_integration_settings(guild),
			Self::AuditLog => state.can_open_audit_log_settings(guild),
		}
	}
	fn label(self) -> &'static str {
		match self {
			Self::Profile => "server-settings-page-profile",
			Self::Engagement => "server-settings-page-engagement",
			Self::Safety => "server-settings-page-safety",
			Self::Emoji => "server-settings-page-emoji",
			Self::Stickers => "server-settings-page-stickers",
			Self::Members => "server-settings-page-members",
			Self::Roles => "server-settings-page-roles",
			Self::Invites => "server-settings-page-invites",
			Self::Integrations => "server-settings-page-integrations",
			Self::AuditLog => "server-settings-page-audit-log",
		}
	}
}

#[derive(Default)]
pub(super) struct Editor {
	scope: Option<(u64, Id)>,
	page: Page,
	draft: Option<Settings>,
	baseline: Option<Settings>,
	revision: u64,
	submitted: bool,
	discard: bool,
	icon: Patch<String>,
	icon_preview: Option<egui::TextureHandle>,
	icon_request: u64,
	icon_requested: bool,
	icon_pending: bool,
	icon_error: Option<&'static str>,
	form_error: Option<&'static str>,
	delete: bool,
	delete_name: String,
	emoji_picker: crate::emoji_picker::Picker,
	pub(super) admin: crate::server_admin::Admin,
	stickers: crate::server_stickers::StickersUi,
	roles: crate::server_roles::RolesUi,
	invites: crate::server_invites::InvitesUi,
	integrations: crate::server_integrations::IntegrationsUi,
	audit_log: crate::server_audit_log::AuditLogUi,
}

impl MessagingUi {
	/// Select the engagement page in the offline preview harness.
	pub fn preview_server_engagement(&mut self) {
		self.server_settings.page = Page::Engagement;
	}
	/// Select the safety page in the offline preview harness.
	pub fn preview_server_safety(&mut self) {
		self.server_settings.page = Page::Safety;
	}
	pub fn preview_server_roles(
		&mut self,
		state: &mut State,
		guild: Id,
		role: Option<Id>,
	) -> Option<Command> {
		if !state.can_open_role_settings(guild) {
			return None;
		}
		self.settings.open = false;
		self.server_settings = Editor {
			scope: Some((state.generation, guild)),
			page: Page::Roles,
			..Editor::default()
		};
		self.server_settings.roles.select(role, guild);
		self.server_settings.roles.load(state, guild)
	}
	pub fn take_server_role_icon_request(&mut self) -> Option<(u64, Id, Id, u64)> {
		let (generation, guild) = self.server_settings.scope?;
		let role = self.server_settings.roles.take_icon_request()?;
		self.server_role_icon_sequence = self.server_role_icon_sequence.wrapping_add(1);
		self.server_settings.roles.icon_request = self.server_role_icon_sequence;
		Some((generation, guild, role, self.server_role_icon_sequence))
	}
	pub fn accept_server_role_icon(
		&mut self,
		ctx: &egui::Context,
		scope: (u64, Id, Id, u64),
		result: Result<Option<(String, egui::ColorImage)>, &'static str>,
	) {
		if self.server_settings.scope == Some((scope.0, scope.1)) {
			self.server_settings
				.roles
				.accept_icon(ctx, scope.2, scope.3, result);
		}
	}
	pub fn preview_server_admin(
		&mut self,
		state: &mut State,
		guild: Id,
		page: &str,
	) -> Option<Command> {
		if matches!(page, "roles" | "role-editor" | "role-permissions") {
			let command = self.preview_server_roles(state, guild, None);
			if page != "roles" {
				self.server_settings
					.roles
					.preview_editor(page == "role-permissions");
			}
			return command;
		}
		let webhooks = page == "webhooks";
		let expand_audit = page == "audit-log-expanded";
		let page = if matches!(page, "audit-log" | "audit-log-expanded") {
			Page::AuditLog
		} else if matches!(page, "integrations" | "webhooks") {
			Page::Integrations
		} else if page == "invites" {
			Page::Invites
		} else if page == "members" {
			Page::Members
		} else if page == "stickers" {
			Page::Stickers
		} else {
			Page::Emoji
		};
		if !page.allowed(state, guild) {
			return None;
		}
		self.settings.open = false;
		self.server_settings = Editor {
			scope: Some((state.generation, guild)),
			page,
			..Editor::default()
		};
		if page == Page::AuditLog {
			self.server_settings.audit_log.preview(expand_audit);
			self.server_settings.audit_log.load(state, guild)
		} else if page == Page::Integrations {
			self.server_settings.integrations.preview(webhooks);
			self.server_settings.integrations.load(state, guild)
		} else if page == Page::Invites {
			self.server_settings.invites.load(state, guild)
		} else if page == Page::Stickers {
			self.server_settings.stickers.load(state, guild)
		} else {
			self.server_settings
				.admin
				.load(state, guild, page == Page::Members)
		}
	}
	pub fn accepts_server_emoji_drops(&self) -> bool {
		self.server_settings.is_open() && self.server_settings.page == Page::Emoji
	}
	pub fn take_server_sticker_request(&mut self) -> Option<(u64, Id, u64)> {
		let (generation, guild) = self.server_settings.scope?;
		if !self.server_settings.stickers.take_request() {
			return None;
		}
		self.server_sticker_sequence = self.server_sticker_sequence.wrapping_add(1);
		self.server_settings.stickers.request = self.server_sticker_sequence;
		Some((generation, guild, self.server_sticker_sequence))
	}
	pub fn accept_server_sticker(
		&mut self,
		ctx: &egui::Context,
		scope: (u64, Id, u64),
		result: Result<Option<crate::server_stickers::PreparedSticker>, &'static str>,
	) {
		if self.server_settings.scope == Some((scope.0, scope.1))
			&& self.server_settings.stickers.request == scope.2
		{
			self.server_settings.stickers.accept(ctx, result);
		}
	}
	pub fn queue_server_emoji_drop(&mut self, paths: Vec<std::path::PathBuf>) {
		if self.accepts_server_emoji_drops() {
			self.server_settings.admin.queue_files(paths);
		}
	}
	pub fn take_server_emoji_request(&mut self) -> Option<(u64, Id, u64, Vec<std::path::PathBuf>)> {
		let (generation, guild) = self.server_settings.scope?;
		let paths = self.server_settings.admin.take_files()?;
		self.server_emoji_sequence = self.server_emoji_sequence.wrapping_add(1);
		self.server_settings.admin.request = self.server_emoji_sequence;
		Some((generation, guild, self.server_emoji_sequence, paths))
	}
	pub fn accept_server_emojis(
		&mut self,
		ctx: &egui::Context,
		scope: (u64, Id, u64),
		result: Result<Vec<(String, String, bool, egui::ColorImage)>, &'static str>,
	) {
		if self.server_settings.scope == Some((scope.0, scope.1))
			&& self.server_settings.admin.request == scope.2
		{
			self.server_settings.admin.accept_files(ctx, result);
		}
	}
	pub fn has_server_settings_changes(&self) -> bool {
		self.server_settings.is_open()
			&& (self.server_settings.dirty()
				|| self.server_settings.submitted
				|| self.server_settings.icon_pending)
			|| self.server_settings.admin.has_changes()
			|| self.server_settings.stickers.has_changes()
			|| self.server_settings.roles.has_changes()
			|| self.server_settings.invites.busy()
			|| self.server_settings.integrations.has_changes()
	}
	/// Opens the same permission-checked editor used by the server menu.
	pub fn preview_server_settings(&mut self, state: &mut State, guild: Id) -> Option<Command> {
		if !state.can_manage_guild(guild) {
			if state.can_open_role_settings(guild) {
				return self.preview_server_roles(state, guild, None);
			}
			if state.can_open_emoji_settings(guild) {
				return self.preview_server_admin(state, guild, "emoji");
			}
			if state.can_open_sticker_settings(guild) {
				return self.preview_server_admin(state, guild, "stickers");
			}
			if state.can_open_integration_settings(guild) {
				return self.preview_server_admin(state, guild, "integrations");
			}
			if state.can_open_audit_log_settings(guild) {
				return self.preview_server_admin(state, guild, "audit-log");
			}
			return None;
		}
		self.settings.open = false;
		self.server_settings = Editor {
			scope: Some((state.generation, guild)),
			..Editor::default()
		};
		if state.server_settings.guild == Some(guild) && state.server_settings.snapshot.is_some() {
			None
		} else {
			state.load_server_settings(guild)
		}
	}

	pub fn take_server_icon_request(&mut self) -> Option<(u64, Id, u64)> {
		let editor = &mut self.server_settings;
		if !std::mem::take(&mut editor.icon_requested) {
			return None;
		}
		self.server_icon_sequence = self.server_icon_sequence.wrapping_add(1);
		editor.icon_request = self.server_icon_sequence;
		editor
			.scope
			.map(|(generation, guild)| (generation, guild, editor.icon_request))
	}

	pub fn accept_server_icon(
		&mut self,
		ctx: &egui::Context,
		scope: (u64, Id, u64),
		result: Result<Option<(String, egui::ColorImage)>, &'static str>,
	) {
		let editor = &mut self.server_settings;
		if editor.scope != Some((scope.0, scope.1))
			|| editor.icon_request != scope.2
			|| !editor.icon_pending
		{
			return;
		}
		editor.icon_pending = false;
		match result {
			Ok(Some((data, image)))
				if data.len() <= model::server_settings::MAX_ICON_DATA_URI
					&& image.resolution()[0] <= 512
					&& image.resolution()[1] <= 512 =>
			{
				editor.icon = Patch::Value(data);
				editor.icon_preview = Some(ctx.load_texture(
					"server-icon-draft",
					image,
					egui::TextureOptions::LINEAR,
				));
				editor.icon_error = None;
			}
			Ok(Some(_)) => editor.icon_error = Some("The prepared icon is too large."),
			Ok(None) => {}
			Err(error) => editor.icon_error = Some(error),
		}
	}
}

impl Editor {
	pub fn guild(&self) -> Option<Id> {
		self.scope.map(|(_, guild)| guild)
	}
	pub fn navigate_away(&mut self, state: &mut State) -> bool {
		if !self.is_open() {
			return true;
		}
		if self.integrations.has_changes()
			|| self.roles.has_changes()
			|| self.invites.busy()
			|| self.dirty()
			|| self.admin.has_changes()
			|| state.server_admin.saving
			|| state.server_settings.saving
		{
			self.admin.navigation_error();
			return false;
		}
		*self = Self::default();
		state.close_server_settings();
		state.close_server_admin();
		true
	}
	pub fn is_open(&self) -> bool {
		self.scope.is_some()
	}
	fn dirty(&self) -> bool {
		self.draft != self.baseline || !matches!(self.icon, Patch::Absent)
	}
	fn reset(&mut self) {
		self.draft.clone_from(&self.baseline);
		self.icon = Patch::Absent;
		self.icon_preview = None;
		self.icon_error = None;
		self.form_error = None;
		self.icon_requested = false;
		self.icon_pending = false;
	}
	pub fn show(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		avatars: &mut Avatars,
		profile: &mut crate::profiles::ProfileSession,
		commands: &mut Vec<Command>,
	) {
		let Some((generation, guild)) = self.scope else {
			return;
		};
		if generation != state.generation
			|| !(state.can_manage_guild(guild)
				|| state.can_open_emoji_settings(guild)
				|| state.can_open_sticker_settings(guild)
				|| state.can_open_member_settings(guild)
				|| state.can_open_role_settings(guild)
				|| state.can_open_integration_settings(guild)
				|| state.can_open_audit_log_settings(guild))
			|| !state.guilds.iter().any(|known| known.id == guild)
		{
			*self = Self::default();
			state.close_server_settings();
			state.close_server_admin();
			return;
		}
		if !self.page.allowed(state, guild) {
			if !state.can_manage_guild(guild) {
				self.draft = None;
				self.baseline = None;
				self.icon = Patch::Absent;
				self.icon_preview = None;
				self.icon_pending = false;
				self.icon_requested = false;
			}
			self.page = if state.can_manage_guild(guild) {
				Page::Profile
			} else if state.can_open_role_settings(guild) {
				Page::Roles
			} else if state.can_open_emoji_settings(guild) {
				Page::Emoji
			} else if state.can_open_sticker_settings(guild) {
				Page::Stickers
			} else if state.can_open_member_settings(guild) {
				Page::Members
			} else if state.can_open_integration_settings(guild) {
				Page::Integrations
			} else {
				Page::AuditLog
			};
			self.admin = crate::server_admin::Admin::default();
			self.stickers = crate::server_stickers::StickersUi::default();
			self.roles = crate::server_roles::RolesUi::default();
			self.invites = crate::server_invites::InvitesUi::default();
			self.integrations = crate::server_integrations::IntegrationsUi::default();
			self.audit_log = crate::server_audit_log::AuditLogUi::default();
			state.close_server_admin();
		}
		self.invites.sync(state, guild);
		if self.page == Page::AuditLog
			&& let Some(command) = self.audit_log.load(state, guild)
		{
			commands.push(command);
		}
		self.integrations.sync(state, guild);
		if self.page == Page::Integrations
			&& let Some(command) = self.integrations.load(state, guild)
		{
			commands.push(command);
		}
		if self.page == Page::Invites
			&& let Some(command) = self.invites.load(state, guild)
		{
			commands.push(command);
		}
		if self.page == Page::Roles
			&& let Some(command) = self.roles.load(state, guild)
		{
			commands.push(command);
		}
		if matches!(self.page, Page::Emoji | Page::Members)
			&& let Some(command) = self.admin.load(state, guild, self.page == Page::Members)
		{
			commands.push(command);
		}
		if self.page == Page::Stickers
			&& let Some(command) = self.stickers.load(state, guild)
		{
			commands.push(command);
		}
		if state.server_settings.guild == Some(guild) {
			if self.submitted && !state.server_settings.pending {
				self.submitted = false;
				if state.server_settings.error.is_none() {
					self.baseline.clone_from(&state.server_settings.snapshot);
					self.reset();
				}
			}
			if (self.draft.is_none() || self.revision != state.server_settings.revision)
				&& let Some(snapshot) = &state.server_settings.snapshot
			{
				let changes = self
					.baseline
					.as_ref()
					.zip(self.draft.as_ref())
					.map(|(before, draft)| Edit::between(before, draft));
				let mut draft = snapshot.clone();
				if let Some(changes) = changes {
					changes.apply(&mut draft);
				}
				self.draft = Some(draft);
				self.baseline = Some(snapshot.clone());
				self.revision = state.server_settings.revision;
			}
		}
		let invite_overlay = self.invites.overlay_open() || self.integrations.overlay_open();
		let settings_bar = self.dirty() || state.server_settings.saving;
		let roles_bar = self.page == Page::Roles && self.roles.has_changes();
		let close = dialog::SettingsShell::new("server-settings")
			.save_bar(settings_bar || roles_bar)
			.show(ctx, |ui, region| match region {
				dialog::ShellRegion::Navigation { compact } => {
					self.navigation(ui, state, guild, compact, avatars, commands);
				}
				dialog::ShellRegion::SaveBar => {
					if settings_bar {
						dialog::save_bar_frame(ctx)
							.show(ui, |ui| self.save_bar(ui, state, commands));
					}
					if roles_bar {
						dialog::save_bar_frame(ctx)
							.show(ui, |ui| self.roles.save_bar(ui, state, guild, commands));
					}
				}
				// Pages that virtualize their own list own the only vertical scrollbar;
				// wrapping them again would nest two scroll areas over one list.
				dialog::ShellRegion::Body if self.scrolling_page() => {
					dialog::page_fade(
						ui,
						egui::Id::unique(("server-settings-content", self.page as u8)),
					);
					dialog::fixed_width(ui, |ui| {
						self.page_body(ui, state, guild, avatars, profile, commands);
					});
				}
				dialog::ShellRegion::Body => {
					dialog::settings_page(ui, ("server-settings-content", self.page as u8), |ui| {
						self.page_body(ui, state, guild, avatars, profile, commands);
					});
				}
			});
		if self.page == Page::Invites {
			self.invites.overlays(ctx, state, guild, avatars, commands);
		}
		if self.page == Page::Integrations {
			self.integrations.overlays(ctx, state, guild, commands);
		}
		if !invite_overlay && close {
			if self.dirty()
				|| state.server_settings.saving
				|| self.admin.has_changes()
				|| self.stickers.has_changes()
				|| self.roles.has_changes()
				|| self.integrations.has_changes()
				|| self.invites.busy()
				|| state.server_admin.saving
			{
				self.discard = true;
			} else {
				self.scope = None;
				self.roles = crate::server_roles::RolesUi::default();
				self.stickers = crate::server_stickers::StickersUi::default();
				self.invites = crate::server_invites::InvitesUi::default();
				self.integrations = crate::server_integrations::IntegrationsUi::default();
				self.audit_log = crate::server_audit_log::AuditLogUi::default();
				state.close_server_settings();
				state.close_server_admin();
			}
		}
		if self.discard {
			let busy =
				state.server_settings.saving || state.server_admin.saving || self.invites.busy();
			let mut confirmation = dialog::Confirm::new(
				"discard-server-settings",
				"Discard unsaved changes?",
				"Your changes to this server will be lost.",
			)
			.danger()
			.confirm_label("Discard Changes")
			.cancel_label("Keep Editing")
			.enabled(!busy);
			if busy {
				confirmation = confirmation.note(
					dialog::Level::Info,
					"Wait for the current save to finish before closing.",
				);
			}
			match confirmation.show(ctx) {
				Some(dialog::Choice::Confirmed) => {
					*self = Self::default();
					state.close_server_settings();
					state.close_server_admin();
				}
				Some(dialog::Choice::Cancelled) => self.discard = false,
				None => {}
			}
		}
		if self.delete {
			self.delete_dialog(ctx, state, guild, commands);
		}
	}

	/// The page list: a sidebar when `compact` is off, inline tabs above the page otherwise.
	fn navigation(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		compact: bool,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		const PAGES: [Page; 10] = [
			Page::Profile,
			Page::Engagement,
			Page::Safety,
			Page::Emoji,
			Page::Stickers,
			Page::Members,
			Page::Roles,
			Page::Invites,
			Page::Integrations,
			Page::AuditLog,
		];
		let colors = design::palette(ui);
		if compact {
			ui.horizontal_wrapped(|ui| {
				for page in PAGES {
					if page.allowed(state, guild) {
						ui.selectable_value(
							&mut self.page,
							page,
							crate::i18n::translate_if_key(page.label()),
						);
					}
				}
			});
		} else {
			if self.page == Page::Roles && self.roles.editing() {
				self.roles.navigation(ui, state, guild, commands);
				return;
			}
			self.navigation_header(ui, state, guild, avatars);
			ui.add_space(12.0);
			for page in PAGES {
				if !page.allowed(state, guild) {
					continue;
				}
				if page == Page::Emoji
					|| (page == Page::Stickers && !Page::Emoji.allowed(state, guild))
					|| matches!(page, Page::Members | Page::Integrations | Page::AuditLog)
					|| (page == Page::Roles && !Page::Members.allowed(state, guild))
				{
					ui.add_space(10.0);
					ui.separator();
					ui.add_space(8.0);
					ui.label(design::eyebrow(
						ui,
						crate::i18n::translate_if_key(if page == Page::AuditLog {
							"server-settings-show-moderation"
						} else if page == Page::Integrations {
							"server-settings-show-apps"
						} else if matches!(page, Page::Emoji | Page::Stickers) {
							"server-settings-show-expression"
						} else {
							"server-settings-show-people"
						}),
						colors.muted,
					));
				}
				if crate::settings::nav_item(ui, page.label(), self.page == page).clicked() {
					self.page = page;
				}
			}
		}
		if state.can_delete_server(guild) {
			if !compact {
				ui.add_space(10.0);
				ui.separator();
				ui.add_space(8.0);
			}
			if dialog::danger_nav_item(ui, "server-settings-delete-server-button-delete-server")
				.clicked()
			{
				state.clear_server_action_result(guild);
				self.delete = true;
				self.delete_name.clear();
			}
		}
	}

	/// The server's icon, name and member count above the page list.
	fn navigation_header(
		&self,
		ui: &mut egui::Ui,
		state: &State,
		guild: Id,
		avatars: &mut Avatars,
	) {
		let colors = design::palette(ui);
		let Some(known) = state.guild(guild) else {
			return;
		};
		let mut shown = known.clone();
		if let Some(draft) = &self.draft {
			shown.name.clone_from(&draft.name);
		}
		ui.horizontal(|ui| {
			ui.spacing_mut().item_spacing.x = 10.0;
			if let Some(texture) = &self.icon_preview {
				let (rect, _) =
					ui.allocate_exact_size(egui::Vec2::splat(40.0), egui::Sense::hover());
				egui::Image::from_texture(texture)
					.corner_radius(12)
					.paint_at(ui, rect);
			} else {
				if matches!(self.icon, Patch::Null) {
					shown.icon = None;
				}
				let (rect, _) =
					ui.allocate_exact_size(egui::Vec2::splat(40.0), egui::Sense::hover());
				avatars.paint_guild(ui, &shown, rect, state.demo, 12);
			}
			ui.vertical(|ui| {
				ui.spacing_mut().item_spacing.y = 0.0;
				ui.add(
					egui::Label::new(
						design::semibold(ui, &shown.name, 15.0).color(colors.text_strong),
					)
					.truncate(),
				);
				let members = self.draft.as_ref().and_then(|draft| draft.member_count);
				let subtitle = members.map_or_else(
					|| crate::i18n::translate("server-settings-nav-title"),
					|count| {
						format!(
							"{count} {}",
							crate::i18n::translate("server-settings-preview-members")
						)
					},
				);
				ui.add(
					egui::Label::new(egui::RichText::new(subtitle).size(12.0).color(colors.muted))
						.truncate(),
				);
			});
		});
	}

	fn delete_dialog(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		guild: Id,
		commands: &mut Vec<Command>,
	) {
		let Some(name) = state.guild(guild).map(|guild| guild.name.clone()) else {
			self.delete = false;
			return;
		};
		if !state.can_delete_server(guild) {
			self.delete = false;
			return;
		}
		let pending = state.server_action_pending();
		let reason = state.delete_server_reason(guild);
		let mut delete = false;
		let mut close = false;
		let response = dialog::Dialog::new(
			"delete-server",
			format!(
				"{} '{name}'",
				crate::i18n::translate("server-settings-delete-dialog-delete")
			),
		)
		.subtitle(format!(
			"{} {name}? {}",
			crate::i18n::translate("server-settings-delete-dialog-are-you-sure-you-want-to-delete"),
			crate::i18n::translate("server-settings-delete-dialog-this-action-cannot-be-undone")
		))
		.danger()
		.width(520.0)
		.show(ctx, |d| {
			d.content(|ui| {
				let label = dialog::label(ui, "server-settings-delete-dialog-enter-server-name");
				dialog::input(
					ui,
					egui::TextEdit::singleline(&mut self.delete_name)
						.align(egui::Align2::LEFT_CENTER)
						.char_limit(100)
						.desired_width(f32::INFINITY),
				)
				.labelled_by(label.id);
				if let Some(reason) = reason {
					dialog::notice(ui, dialog::Level::Warning, reason);
				} else if let Some(status) = state.server_action_status(guild) {
					dialog::notice(ui, dialog::Level::Error, status);
				}
				if state.demo {
					dialog::hint(
						ui,
						"server-settings-delete-dialog-offline-preview-no-server-changes",
					);
				}
			});
			d.footer(|ui| {
				ui.add_enabled_ui(
					!pending && reason.is_none() && self.delete_name == name,
					|ui| {
						delete = dialog::action(
							ui,
							if pending {
								"server-settings-delete-dialog-deleting"
							} else {
								"server-settings-delete-dialog-delete-server"
							},
							dialog::Action::Danger,
						)
						.clicked();
					},
				);
				close |= dialog::action(
					ui,
					"server-settings-delete-dialog-cancel",
					dialog::Action::Neutral,
				)
				.clicked();
			});
		});
		if delete && let Some(command) = state.delete_server(guild) {
			commands.push(command);
		}
		if (close || response.close) && !pending {
			self.delete = false;
			self.delete_name.clear();
		}
	}

	/// Pages whose own virtualized list scrolls; they must not sit inside a second scroll area.
	fn scrolling_page(&self) -> bool {
		match self.page {
			Page::AuditLog | Page::Invites => true,
			Page::Integrations => self.integrations.scrolls_itself(),
			_ => false,
		}
	}

	/// One page of settings content, with no scroll chrome of its own.
	fn page_body(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		guild: Id,
		avatars: &mut Avatars,
		profile: &mut crate::profiles::ProfileSession,
		commands: &mut Vec<Command>,
	) {
		match self.page {
			Page::AuditLog => {
				self.audit_log.show(ui, state, guild, avatars, commands);
				return;
			}
			Page::Integrations => {
				self.integrations.show(ui, state, guild, avatars, commands);
				return;
			}
			Page::Invites => {
				self.invites.show(ui, state, guild, avatars, commands);
				return;
			}
			Page::Roles => {
				self.roles.show(ui, state, guild, avatars, commands);
				return;
			}
			Page::Stickers => {
				self.stickers.show(ui, state, guild, avatars, commands);
				return;
			}
			Page::Emoji | Page::Members => {
				self.admin.show(
					ui,
					state,
					guild,
					self.page == Page::Members,
					avatars,
					profile,
					commands,
				);
				return;
			}
			Page::Profile | Page::Engagement | Page::Safety => {}
		}
		if let Some(error) = state.server_settings.error {
			dialog::notice(ui, dialog::Level::Error, error);
			if !state.server_settings.pending
				&& ui
					.button(crate::i18n::translate(
						"server-settings-page-body-reload-server-settings",
					))
					.clicked()
				&& let Some(command) = state.load_server_settings(guild)
			{
				commands.push(command);
			}
		}
		if self.draft.is_none() {
			if state.server_settings.pending {
				pending_page(ui, self.page, guild);
			} else if !state.gateway_connected && !state.demo {
				ui.weak(crate::i18n::translate(
					"server-settings-page-body-reconnect-to-load-server-settings",
				));
			} else if ui
				.button(crate::i18n::translate(
					"server-settings-page-body-load-server-settings",
				))
				.clicked()
				&& let Some(command) = state.load_server_settings(guild)
			{
				commands.push(command);
			}
			return;
		}
		ui.add_enabled_ui(!state.server_settings.pending, |ui| {
			if self.page == Page::Profile {
				self.profile(ui, state, avatars);
			} else if let Some(draft) = &mut self.draft {
				if self.page == Page::Safety {
					safety(ui, draft);
				} else {
					engagement(ui, state, draft);
				}
			}
		});
	}

	fn save_bar(&mut self, ui: &mut egui::Ui, state: &mut State, commands: &mut Vec<Command>) {
		let available = !state.server_settings.pending && !self.icon_pending;
		let (save, reset) = design::save_bar(
			ui,
			state
				.server_settings
				.saving
				.then_some("server-settings-save-bar-saving-changes"),
			available
				&& !state.server_settings.needs_refresh
				&& (state.demo || state.gateway_connected),
			available,
		);
		if reset {
			self.reset();
		}
		if save && let (Some(baseline), Some(draft)) = (&self.baseline, &self.draft) {
			let mut edit = Edit::between(baseline, draft);
			if let Some(traits) = &mut edit.traits {
				traits.retain(|entry| !entry.label.is_empty());
			}
			edit.icon = self.icon.clone();
			if !edit.valid() {
				self.form_error = Some(
					"Use a server name of 2–100 characters, a description of up to 300 characters, and valid traits without control characters.",
				);
				return;
			}
			if let Some(command) = state.save_server_settings(edit) {
				commands.push(command);
				self.submitted = true;
				self.form_error = None;
			} else {
				self.form_error = Some(
					"Could not save these changes. Check the selected channels, reconnect, or reload the server settings and try again.",
				);
			}
		}
		if state.server_settings.needs_refresh {
			ui.add_space(8.0);
			dialog::notice(
				ui,
				dialog::Level::Warning,
				"server-settings-save-bar-reload-the-server-settings-before-saving-again-your-edits-will",
			);
		}
		if !state.demo && !state.gateway_connected {
			ui.add_space(8.0);
			dialog::notice(
				ui,
				dialog::Level::Warning,
				"server-settings-save-bar-reconnect-to-save-changes",
			);
		}
		if let Some(error) = self.form_error {
			ui.add_space(8.0);
			dialog::notice(ui, dialog::Level::Error, error);
		}
	}

	fn profile(&mut self, ui: &mut egui::Ui, state: &State, avatars: &mut Avatars) {
		page_heading(ui, Page::Profile);
		profile_layout(ui, |ui, column| match column {
			Column::Form => self.profile_form(ui),
			Column::Preview => self.preview(ui, state, avatars),
		});
	}
	fn profile_form(&mut self, ui: &mut egui::Ui) {
		let Some(draft) = &mut self.draft else {
			return;
		};
		let colors = design::palette(ui);
		// Column spacing must not leak into the swatch, trait and button rows.
		ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
		design::group(ui, "server-settings-profile-form-name", |ui| {
			design::input(
				ui,
				egui::TextEdit::singleline(&mut draft.name)
					.align(egui::Align2::LEFT_CENTER)
					.char_limit(100)
					.hint_text(crate::i18n::translate("server-settings-profile-form-name")),
			)
			.on_hover_text(crate::i18n::translate("server-settings-profile-form-name"));
		});
		ui.add_space(16.0);
		let icon_pending = self.icon_pending;
		let removable = draft.icon.is_some() || matches!(self.icon, Patch::Value(_));
		let (change, remove) = design::group(ui, "server-settings-profile-form-icon", |ui| {
			design::hint(
				ui,
				"server-settings-profile-form-we-recommend-an-image-of-at-least-512512",
			);
			ui.add_space(4.0);
			ui.horizontal_wrapped(|ui| icon_buttons(ui, icon_pending, removable))
				.inner
		});
		if change {
			self.icon_requested = true;
			self.icon_pending = true;
			self.icon_error = None;
		}
		if remove {
			self.icon = Patch::Null;
			self.icon_preview = None;
			self.icon_pending = false;
			self.icon_requested = false;
		}
		if let Some(error) = self.icon_error {
			ui.add_space(8.0);
			design::notice(ui, design::Level::Error, error);
		}
		ui.add_space(16.0);
		design::group(ui, "server-settings-profile-form-banner", |ui| {
			ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
			let swatch_width = swatch_width(ui.available_width());
			for row in BANNER_SWATCHES.chunks(SWATCHES_PER_ROW) {
				ui.horizontal(|ui| {
					for &color in row {
						banner_swatch(ui, draft, color, swatch_width, &colors);
					}
				});
			}
			design::card_divider(ui);
			let current = draft.banner_color.unwrap_or(BANNER_SWATCHES[0]);
			let mut rgb = [(current >> 16) as u8, (current >> 8) as u8, current as u8];
			design::row(
				ui,
				"server-settings-profile-form-banner-custom",
				Some("server-settings-profile-form-banner-custom-help"),
				|ui| {
					if design::color_edit(ui, &mut rgb).changed() {
						draft.banner_color = Some(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]));
					}
				},
			);
		});
		ui.add_space(16.0);
		design::group(ui, "server-settings-profile-form-traits", |ui| {
			design::hint(
				ui,
				"server-settings-profile-form-add-up-to-5-traits-to-show-off-your-server",
			);
			ui.add_space(4.0);
			let columns = trait_columns(ui.available_width());
			let cell_width = (ui.available_width() - 8.0 * (columns - 1) as f32) / columns as f32;
			let mut traits = draft.traits.clone();
			traits.resize_with(TRAIT_SLOTS, || Trait {
				label: String::new(),
				emoji: None,
			});
			for (row, cells) in traits.chunks_mut(columns).enumerate() {
				ui.horizontal(|ui| {
					for (column, entry) in cells.iter_mut().enumerate() {
						ui.push_id(("server-trait", row, column), |ui| {
							trait_cell(ui, &mut self.emoji_picker, entry, cell_width, &colors);
						});
					}
				});
			}
			// Keep empty slots in the editor so an emoji can be chosen before typing its label.
			while traits.last().is_some_and(|entry| {
				entry.label.is_empty() && entry.emoji.as_deref().is_none_or(str::is_empty)
			}) {
				traits.pop();
			}
			for entry in &mut traits {
				if entry.emoji.as_deref() == Some("") {
					entry.emoji = None;
				}
			}
			draft.traits = traits;
		});
		ui.add_space(16.0);
		design::group(ui, "server-settings-profile-form-description", |ui| {
			design::hint(
				ui,
				"server-settings-profile-form-how-did-your-server-get-started-why-should-people-join",
			);
			ui.add_space(4.0);
			design::input(
				ui,
				egui::TextEdit::multiline(&mut draft.description)
					.hint_text(crate::i18n::translate(
						"server-settings-profile-form-tell-the-world-a-bit-about-this-server",
					))
					.char_limit(300)
					.desired_width(f32::INFINITY)
					.desired_rows(DESCRIPTION_ROWS),
			)
			.on_hover_text(crate::i18n::translate(
				"server-settings-profile-form-description",
			));
			let used = draft.description.chars().count();
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
				ui.label(egui::RichText::new(format!("{used}/300")).size(12.0).color(
					if used >= 280 {
						colors.warning
					} else {
						colors.muted
					},
				));
			});
		});
		ui.add_space(16.0);
		server_id_group(ui, draft.guild);
	}
	fn preview(&self, ui: &mut egui::Ui, state: &State, avatars: &mut Avatars) {
		let Some(draft) = &self.draft else {
			return;
		};
		let colors = design::palette(ui);
		ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
		ui.style_mut().override_font_id = Some(egui::FontId::proportional(13.0));
		let width = ui.available_width().min(300.0) - 2.0;
		egui::Frame::new()
			.fill(colors.raised)
			.stroke(egui::Stroke::new(1.0, colors.border))
			.corner_radius(16)
			.show(ui, |ui| {
				ui.set_width(width);
				let (banner, _) =
					ui.allocate_exact_size(egui::vec2(width, PREVIEW_BANNER), egui::Sense::hover());
				gradient(ui, banner, draft.banner_color.unwrap_or(0x2153dc), 16);
				egui::Frame::new().inner_margin(16).show(ui, |ui| {
					ui.set_width(width - 32.0);
					let icon_rect = egui::Rect::from_min_size(
						egui::pos2(ui.cursor().left(), banner.bottom() - 36.0),
						egui::Vec2::splat(72.0),
					);
					ui.painter()
						.rect_filled(icon_rect.expand(4.0), 20, colors.raised);
					if let Some(texture) = &self.icon_preview {
						egui::Image::from_texture(texture)
							.corner_radius(16)
							.paint_at(ui, icon_rect);
					} else if let Some(guild) = state.guild(draft.guild) {
						let mut guild = guild.clone();
						guild.name.clone_from(&draft.name);
						if matches!(self.icon, Patch::Null) {
							guild.icon = None;
						}
						ui.scope_builder(egui::UiBuilder::new().max_rect(icon_rect), |ui| {
							avatars.show_guild_sized(ui, &guild, true, state.demo, 72.0);
						});
					}
					ui.advance_cursor_after_rect(icon_rect);
					ui.label(design::semibold(ui, &draft.name, 16.0));
					ui.horizontal_wrapped(|ui| {
						if let Some(count) = draft.online_count {
							ui.colored_label(
								colors.positive,
								format!(
									"● {count} {}",
									crate::i18n::translate("server-settings-preview-online")
								),
							);
						}
						if let Some(count) = draft.member_count {
							ui.weak(format!(
								"● {count} {}",
								crate::i18n::translate("server-settings-preview-members")
							));
						}
					});
					let seconds = ((draft.guild.0 >> 22) + 1_420_070_400_000) / 1000;
					if let Ok(date) = time::OffsetDateTime::from_unix_timestamp(seconds as i64) {
						ui.weak(format!(
							"{} {} {}",
							crate::i18n::translate("server-settings-preview-established"),
							date.month(),
							date.year()
						));
					}
					ui.horizontal_wrapped(|ui| {
						for entry in &draft.traits {
							if !entry.label.is_empty() {
								ui.add(
									egui::Button::new(format!(
										"{}{}{}",
										entry.emoji.as_deref().unwrap_or(""),
										if entry.emoji.is_some() { " " } else { "" },
										entry.label
									))
									.wrap()
									.sense(egui::Sense::hover())
									.fill(Color32::TRANSPARENT)
									.stroke(egui::Stroke::new(1.0, colors.border))
									.corner_radius(20),
								);
							}
						}
					});
					if !draft.description.is_empty() {
						ui.add_space(8.0);
						ui.label(&draft.description);
					}
				});
			});
	}
}

/// `(form, preview)` column widths of the profile page, or `None` when the preview stacks
/// under the form.
fn profile_columns(width: f32) -> Option<(f32, f32)> {
	(width >= 700.0).then(|| {
		let preview = if width >= 820.0 { 300.0 } else { 260.0 };
		(width - preview - 32.0, preview)
	})
}

#[derive(Clone, Copy)]
enum Column {
	Form,
	Preview,
}

/// The profile page's two columns, side by side when wide and stacked otherwise. The loaded
/// page and its loading placeholder share it, so both put the form and preview in one place.
fn profile_layout(ui: &mut egui::Ui, mut add: impl FnMut(&mut egui::Ui, Column)) {
	if let Some((form_width, preview_width)) = profile_columns(ui.available_width()) {
		ui.horizontal_top(|ui| {
			ui.spacing_mut().item_spacing.x = 32.0;
			ui.allocate_ui_with_layout(
				egui::vec2(form_width, 0.0),
				egui::Layout::top_down(egui::Align::Min),
				|ui| {
					ui.set_width(form_width);
					add(ui, Column::Form);
				},
			);
			ui.vertical(|ui| {
				ui.set_width(preview_width);
				ui.add_space(4.0);
				add(ui, Column::Preview);
			});
		});
	} else {
		add(ui, Column::Form);
		ui.add_space(28.0);
		add(ui, Column::Preview);
	}
}

const PREVIEW_BANNER: f32 = 125.0;
const SWATCHES_PER_ROW: usize = 5;
const SWATCH_HEIGHT: f32 = 56.0;
const TRAIT_SLOTS: usize = 5;
const DESCRIPTION_ROWS: usize = 4;

/// Width of one banner swatch in a row of five 8px apart.
fn swatch_width(available: f32) -> f32 {
	((available - 32.0) / SWATCHES_PER_ROW as f32).max(20.0)
}

/// Trait cells per row at this width.
fn trait_columns(width: f32) -> usize {
	if width >= 480.0 {
		3
	} else if width >= 330.0 {
		2
	} else {
		1
	}
}

fn page_heading(ui: &mut egui::Ui, page: Page) {
	if let Some((title, subtitle)) = page.heading() {
		design::page_header(ui, title, Some(subtitle), |_| {});
	}
}

/// A settings-form page whose settings have not arrived: the page's real headings, group
/// titles and help lines, with placeholders inside the cards sized from the loaded controls.
fn pending_page(ui: &mut egui::Ui, page: Page, guild: Id) {
	let mut label = crate::i18n::translate("server-settings-page-body-loading-server-settings");
	match page {
		Page::Profile => {
			page_heading(ui, page);
			profile_layout(ui, |ui, column| match column {
				Column::Form => pending_profile_form(ui, &std::mem::take(&mut label), guild),
				Column::Preview => pending_preview(ui),
			});
		}
		Page::Engagement => pending_engagement(ui, label),
		Page::Safety => pending_safety(ui, label),
		// These pages load their own data and sketch it themselves.
		Page::Emoji
		| Page::Stickers
		| Page::Members
		| Page::Roles
		| Page::Invites
		| Page::Integrations
		| Page::AuditLog => {}
	}
}

fn pending_profile_form(ui: &mut egui::Ui, label: &str, guild: Id) {
	ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
	design::group(ui, "server-settings-profile-form-name", |ui| {
		pending::input(ui, label, None, 1);
	});
	ui.add_space(16.0);
	design::group(ui, "server-settings-profile-form-icon", |ui| {
		design::hint(
			ui,
			"server-settings-profile-form-we-recommend-an-image-of-at-least-512512",
		);
		ui.add_space(4.0);
		// Change Server Icon and Remove Icon.
		pending::controls(ui, "", &[164.0, 120.0], design::BUTTON_HEIGHT);
	});
	ui.add_space(16.0);
	design::group(ui, "server-settings-profile-form-banner", |ui| {
		let width = swatch_width(ui.available_width());
		pending::grid(
			ui,
			"",
			BANNER_SWATCHES.len(),
			SWATCHES_PER_ROW,
			egui::vec2(width, SWATCH_HEIGHT),
		);
		design::card_divider(ui);
		design::row(
			ui,
			"server-settings-profile-form-banner-custom",
			Some("server-settings-profile-form-banner-custom-help"),
			|ui| {
				let height = ui.spacing().interact_size.y;
				pending::controls(ui, "", &[96.0], height);
			},
		);
	});
	ui.add_space(16.0);
	design::group(ui, "server-settings-profile-form-traits", |ui| {
		design::hint(
			ui,
			"server-settings-profile-form-add-up-to-5-traits-to-show-off-your-server",
		);
		ui.add_space(4.0);
		let columns = trait_columns(ui.available_width());
		let cell = (ui.available_width() - 8.0 * (columns - 1) as f32) / columns as f32;
		// A cell pads its emoji button and name field by 8px on a row one control tall.
		let height = ui.spacing().interact_size.y.max(28.0) + 16.0;
		pending::grid(ui, "", TRAIT_SLOTS, columns, egui::vec2(cell, height));
	});
	ui.add_space(16.0);
	design::group(ui, "server-settings-profile-form-description", |ui| {
		design::hint(
			ui,
			"server-settings-profile-form-how-did-your-server-get-started-why-should-people-join",
		);
		ui.add_space(4.0);
		pending::input(ui, "", None, DESCRIPTION_ROWS);
		// The character counter's line.
		let line = ui.fonts_mut(|fonts| fonts.row_height(&egui::FontId::proportional(12.0)));
		crate::skeleton::custom(
			ui,
			"",
			egui::vec2(ui.available_width(), line),
			|painter, rect, fill| {
				crate::skeleton::bar(
					painter,
					fill,
					egui::pos2(rect.right() - 44.0, rect.center().y - 5.0),
					egui::vec2(44.0, 10.0),
				);
			},
		);
	});
	ui.add_space(16.0);
	server_id_group(ui, guild);
}

/// The preview card as `preview` lays it out: banner, the server icon on its card-coloured
/// ring, the name and the founding date every preview shows. Online and member counts and
/// traits are optional, so they are not sketched.
fn pending_preview(ui: &mut egui::Ui) {
	use crate::skeleton::{bar, block, frame_tint, outline};
	ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
	let width = ui.available_width().min(300.0) - 2.0;
	let page = design::palette(ui).chat;
	let (name, date) = ui.fonts_mut(|fonts| {
		(
			fonts.row_height(&egui::FontId::new(16.0, design::semibold_family(ui.ctx()))),
			fonts.row_height(&egui::FontId::proportional(13.0)),
		)
	});
	// The icon hangs 36px under the banner; the name and date follow one item spacing apart,
	// inside the card's 16px margin.
	let icon_bottom = PREVIEW_BANNER + 36.0;
	let height = icon_bottom + 6.0 + name + 6.0 + date + 16.0;
	crate::skeleton::custom(ui, "", egui::vec2(width, height), |painter, rect, fill| {
		outline(painter, fill, rect, 16.0);
		let banner = egui::Rect::from_min_size(rect.min, egui::vec2(width, PREVIEW_BANNER));
		outline(painter, fill, banner, 16.0);
		let icon = egui::Rect::from_min_size(
			rect.min + egui::vec2(16.0, icon_bottom - 72.0),
			egui::Vec2::splat(72.0),
		);
		// The ring in the card's own colour: the page colour under the card's frame tint.
		let ring = icon.expand(4.0);
		block(painter, page, ring, 20.0);
		block(painter, frame_tint(fill), ring, 20.0);
		block(painter, fill, icon, 16.0);
		let text = egui::pos2(icon.left(), icon.bottom() + 6.0);
		bar(
			painter,
			fill,
			text + egui::vec2(0.0, (name - 12.0) * 0.5),
			egui::vec2(width * 0.55, 12.0),
		);
		bar(
			painter,
			fill,
			text + egui::vec2(0.0, name + 6.0 + (date - 10.0) * 0.5),
			egui::vec2(width * 0.4, 10.0),
		);
	});
}

fn pending_engagement(ui: &mut egui::Ui, mut label: String) {
	ui.set_max_width(ui.available_width().min(850.0));
	page_heading(ui, Page::Engagement);
	design::section(
		ui,
		"server-settings-engagement-system-messages",
		Some("server-settings-engagement-configure-system-event-messages-sent-to-your-server"),
	);
	design::card(ui, |ui| {
		for (index, (_, text)) in SYSTEM_MESSAGES.into_iter().enumerate() {
			if index > 0 {
				design::card_divider(ui);
			}
			pending::switch(ui, &std::mem::take(&mut label), text, None);
		}
		design::card_divider(ui);
		design::row(
			ui,
			"server-settings-engagement-system-messages-channel",
			Some("server-settings-engagement-this-is-the-channel-we-send-system-event-messages-to"),
			pending_picker,
		);
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-engagement-activity-feed-settings",
		Some("server-settings-engagement-shows-a-feed-of-activity-from-games-and-connected-apps"),
	);
	design::card(ui, |ui| {
		pending::switch(
			ui,
			"",
			"server-settings-engagement-display-activity-feed-in-this-server",
			None,
		);
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-engagement-default-notification-settings",
		Some(
			"server-settings-engagement-this-will-determine-whether-members-who-have-not-explicitly-set",
		),
	);
	design::card(ui, |ui| {
		for (_, title, detail) in NOTIFICATION_LEVELS {
			pending::radio(ui, "", title, detail);
		}
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-engagement-inactive-channel",
		Some(
			"server-settings-engagement-automatically-move-members-to-this-channel-and-mute-them-when",
		),
	);
	design::card(ui, |ui| {
		design::row(
			ui,
			"server-settings-engagement-inactive-channel",
			None,
			pending_picker,
		);
		design::card_divider(ui);
		design::row(
			ui,
			"server-settings-engagement-inactive-timeout",
			None,
			pending_picker,
		);
	});
}

fn pending_safety(ui: &mut egui::Ui, mut label: String) {
	ui.set_max_width(ui.available_width().min(850.0));
	page_heading(ui, Page::Safety);
	design::section(
		ui,
		"server-settings-safety-verification",
		Some("server-settings-safety-verification-help"),
	);
	design::card(ui, |ui| {
		for (title, detail) in VERIFICATION_LEVELS {
			pending::radio(ui, &std::mem::take(&mut label), title, Some(detail));
		}
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-safety-filter",
		Some("server-settings-safety-filter-help"),
	);
	design::card(ui, |ui| {
		for title in CONTENT_FILTERS {
			pending::radio(ui, "", title, None);
		}
	});
}

/// A channel or timeout picker's placeholder at the pickers' width and height.
fn pending_picker(ui: &mut egui::Ui) {
	let width = PICKER_WIDTH.min(ui.available_width());
	pending::controls(ui, "", &[width], design::SELECT_HEIGHT);
}

/// The Server ID group: the ID with its copy button, known before the settings load.
fn server_id_group(ui: &mut egui::Ui, guild: Id) {
	design::group(ui, "server-settings-profile-server-id", |ui| {
		design::row(
			ui,
			&guild.0.to_string(),
			Some("server-settings-profile-server-id-help"),
			|ui| {
				if design::button(
					ui,
					"server-settings-profile-copy-id",
					design::ButtonKind::Outline,
				)
				.clicked()
				{
					ui.ctx().copy_text(guild.0.to_string());
				}
			},
		);
	});
}

const BANNER_SWATCHES: [u32; 10] = [
	0x2153dc, 0xf916a0, 0xed171a, 0xef7912, 0xf1cd29, 0x763a94, 0x04adf1, 0x46dcca, 0x496b00,
	0x282828,
];

/// "Change Server Icon" and "Remove Icon"; returns which one was clicked.
fn icon_buttons(ui: &mut egui::Ui, pending: bool, removable: bool) -> (bool, bool) {
	let change = ui
		.add_enabled_ui(!pending, |ui| {
			design::button(
				ui,
				if pending {
					"server-settings-profile-form-preparing-icon"
				} else {
					"server-settings-profile-form-change-server-icon"
				},
				design::ButtonKind::Primary,
			)
		})
		.inner
		.clicked();
	let remove = ui
		.add_enabled_ui(removable, |ui| {
			design::button(
				ui,
				"server-settings-profile-form-remove-icon",
				design::ButtonKind::Outline,
			)
		})
		.inner
		.clicked();
	(change, remove)
}

fn banner_swatch(
	ui: &mut egui::Ui,
	draft: &mut Settings,
	color: u32,
	width: f32,
	colors: &design::Palette,
) {
	let (rect, response) =
		ui.allocate_exact_size(egui::vec2(width, SWATCH_HEIGHT), egui::Sense::click());
	let selected = draft.banner_color == Some(color);
	let lift = ui.ctx().animate_bool_with_time(
		response.id.with("lift"),
		response.hovered() || response.has_focus(),
		ui.style().animation_time,
	);
	gradient(ui, rect.shrink(2.0 * (1.0 - lift)), color, 8);
	if selected || response.has_focus() {
		ui.painter().rect_stroke(
			rect.expand(3.0),
			10,
			egui::Stroke::new(
				2.0,
				if selected {
					colors.text_strong
				} else {
					colors.accent
				},
			),
			egui::StrokeKind::Outside,
		);
	}
	if selected {
		let badge = egui::Rect::from_center_size(
			rect.right_top() + egui::vec2(-14.0, 14.0),
			egui::Vec2::splat(18.0),
		);
		ui.painter()
			.circle_filled(badge.center(), 9.0, Color32::from_black_alpha(140));
		crate::icons::paint(
			ui.painter(),
			crate::icons::Icon::Check,
			badge.shrink(3.0),
			Color32::WHITE,
		);
	}
	let name = format!("Banner color #{color:06X}");
	response.widget_info(|| {
		egui::WidgetInfo::selected(egui::Role::RadioButton, ui.is_enabled(), selected, &name)
	});
	if response.clicked() {
		draft.banner_color = Some(color);
	}
	response.on_hover_text(name);
}

fn trait_cell(
	ui: &mut egui::Ui,
	picker: &mut crate::emoji_picker::Picker,
	entry: &mut Trait,
	cell_width: f32,
	colors: &design::Palette,
) {
	let filled = !entry.label.is_empty();
	egui::Frame::new()
		.fill(colors.base)
		.stroke(egui::Stroke::new(
			1.0,
			if filled {
				colors.border
			} else {
				colors.border.gamma_multiply(0.6)
			},
		))
		.corner_radius(8)
		.inner_margin(8)
		.show(ui, |ui| {
			ui.set_width((cell_width - 18.0).max(60.0));
			ui.horizontal(|ui| {
				picker.unicode_button(ui, &mut entry.emoji);
				ui.add(
					egui::TextEdit::singleline(&mut entry.label)
						.align(egui::Align2::LEFT_CENTER)
						.char_limit(100)
						.hint_text(crate::i18n::translate(
							"server-settings-profile-form-trait-name",
						))
						.desired_width((cell_width - 90.0).max(24.0))
						.frame(egui::Frame::NONE),
				)
				.on_hover_text(crate::i18n::translate(
					"server-settings-profile-form-trait-name",
				));
				if filled
					&& crate::icons::button(
						ui,
						crate::icons::Icon::Close,
						18.0,
						&crate::i18n::translate("server-settings-profile-form-remove-trait"),
					)
					.clicked()
				{
					entry.label.clear();
					entry.emoji = None;
				}
			});
		});
}
fn gradient(ui: &mut egui::Ui, rect: egui::Rect, color: u32, radius: u8) {
	let top = Color32::from_rgb((color >> 16) as u8, (color >> 8) as u8, color as u8);
	let bottom = top.lerp_to_gamma(Color32::WHITE, 0.38);
	ui.painter().rect_filled(rect, radius, top);
	// Match the profile-card gradient: rounded solid caps and an interpolated middle band.
	ui.painter().rect_filled(
		egui::Rect::from_min_max(
			egui::pos2(rect.left(), rect.bottom() - f32::from(radius)),
			rect.right_bottom(),
		),
		egui::CornerRadius {
			nw: 0,
			ne: 0,
			sw: radius,
			se: radius,
		},
		bottom,
	);
	let band = egui::Rect::from_min_max(
		egui::pos2(rect.left(), rect.top() + f32::from(radius) - 1.0),
		egui::pos2(rect.right(), rect.bottom() - f32::from(radius) + 1.0),
	);
	let mut mesh = egui::Mesh::default();
	mesh.colored_vertex(band.left_top(), top);
	mesh.colored_vertex(band.right_top(), top);
	mesh.colored_vertex(band.left_bottom(), bottom);
	mesh.colored_vertex(band.right_bottom(), bottom);
	mesh.add_triangle(0, 1, 2);
	mesh.add_triangle(1, 3, 2);
	ui.painter().add(egui::Shape::mesh(mesh));
}
/// System message toggles: the flag bit is set when the message is suppressed.
const SYSTEM_MESSAGES: [(u64, &str); 4] = [
	(0, "server-settings-engagement-system-welcome"),
	(3, "server-settings-engagement-system-welcome-sticker"),
	(1, "server-settings-engagement-system-boost"),
	(2, "server-settings-engagement-system-tips"),
];
/// Controls sit at a fixed width on the right of a [`design::row`].
const PICKER_WIDTH: f32 = 240.0;

fn engagement(ui: &mut egui::Ui, state: &State, draft: &mut Settings) {
	ui.set_max_width(ui.available_width().min(850.0));
	page_heading(ui, Page::Engagement);
	design::section(
		ui,
		"server-settings-engagement-system-messages",
		Some("server-settings-engagement-configure-system-event-messages-sent-to-your-server"),
	);
	design::card(ui, |ui| {
		for (index, (bit, text)) in SYSTEM_MESSAGES.into_iter().enumerate() {
			if index > 0 {
				design::card_divider(ui);
			}
			let mask = 1 << bit;
			let mut enabled = draft.system_channel_flags & mask == 0;
			if design::switch(ui, text, None, &mut enabled).changed() {
				if enabled {
					draft.system_channel_flags &= !mask;
				} else {
					draft.system_channel_flags |= mask;
				}
			}
		}
		design::card_divider(ui);
		design::row(
			ui,
			"server-settings-engagement-system-messages-channel",
			Some("server-settings-engagement-this-is-the-channel-we-send-system-event-messages-to"),
			|ui| channel_picker(ui, state, draft.guild, &mut draft.system_channel_id, false),
		);
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-engagement-activity-feed-settings",
		Some("server-settings-engagement-shows-a-feed-of-activity-from-games-and-connected-apps"),
	);
	design::card(ui, |ui| {
		let mut enabled = draft.activity_feed.unwrap_or(false);
		if design::switch(
			ui,
			"server-settings-engagement-display-activity-feed-in-this-server",
			draft
				.activity_feed
				.is_none()
				.then_some("server-settings-engagement-server-default"),
			&mut enabled,
		)
		.changed()
		{
			draft.activity_feed = Some(enabled);
		}
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-engagement-default-notification-settings",
		Some(
			"server-settings-engagement-this-will-determine-whether-members-who-have-not-explicitly-set",
		),
	);
	design::card(ui, |ui| {
		for (value, label, detail) in NOTIFICATION_LEVELS {
			let selected = draft.default_message_notifications == value;
			if design::radio_row(ui, selected, label, detail).clicked() {
				draft.default_message_notifications = value;
			}
		}
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-engagement-inactive-channel",
		Some(
			"server-settings-engagement-automatically-move-members-to-this-channel-and-mute-them-when",
		),
	);
	design::card(ui, |ui| {
		design::row(
			ui,
			"server-settings-engagement-inactive-channel",
			None,
			|ui| channel_picker(ui, state, draft.guild, &mut draft.afk_channel_id, true),
		);
		design::card_divider(ui);
		design::row(
			ui,
			"server-settings-engagement-inactive-timeout",
			None,
			|ui| {
				ui.add_enabled_ui(draft.afk_channel_id.is_some(), |ui| {
					timeout_picker(ui, &mut draft.afk_timeout);
				});
			},
		);
	});
}

/// Verification levels with their documented member requirements.
const VERIFICATION_LEVELS: [(&str, &str); 5] = [
	(
		"server-settings-safety-verification-none",
		"server-settings-safety-verification-none-detail",
	),
	(
		"server-settings-safety-verification-low",
		"server-settings-safety-verification-low-detail",
	),
	(
		"server-settings-safety-verification-medium",
		"server-settings-safety-verification-medium-detail",
	),
	(
		"server-settings-safety-verification-high",
		"server-settings-safety-verification-high-detail",
	),
	(
		"server-settings-safety-verification-highest",
		"server-settings-safety-verification-highest-detail",
	),
];
/// Default notification levels: all messages, or only mentions with its recommendation.
const NOTIFICATION_LEVELS: [(u8, &str, Option<&str>); 2] = [
	(0, "server-settings-engagement-all-messages", None),
	(
		1,
		"server-settings-engagement-only-mentions",
		Some("server-settings-engagement-we-highly-recommend-setting-this-to-only-mentions-for-a"),
	),
];
const CONTENT_FILTERS: [&str; 3] = [
	"server-settings-safety-filter-disabled",
	"server-settings-safety-filter-no-roles",
	"server-settings-safety-filter-all",
];

fn safety(ui: &mut egui::Ui, draft: &mut Settings) {
	ui.set_max_width(ui.available_width().min(850.0));
	page_heading(ui, Page::Safety);
	let community = draft.community();
	if community {
		design::notice(
			ui,
			design::Level::Info,
			"server-settings-safety-community-note",
		);
		ui.add_space(16.0);
	}
	design::section(
		ui,
		"server-settings-safety-verification",
		Some("server-settings-safety-verification-help"),
	);
	design::card(ui, |ui| {
		for (level, (label, detail)) in (0u8..).zip(VERIFICATION_LEVELS) {
			let selected = draft.verification_level == level;
			let allowed = !community || level >= 1;
			if ui
				.add_enabled_ui(allowed, |ui| {
					design::radio_row(ui, selected, label, Some(detail))
				})
				.inner
				.clicked()
			{
				draft.verification_level = level;
			}
		}
	});
	ui.add_space(24.0);
	design::section(
		ui,
		"server-settings-safety-filter",
		Some("server-settings-safety-filter-help"),
	);
	design::card(ui, |ui| {
		for (level, label) in (0u8..).zip(CONTENT_FILTERS) {
			let selected = draft.explicit_content_filter == level;
			let allowed = !community || level == model::server_settings::MAX_CONTENT_FILTER;
			if ui
				.add_enabled_ui(allowed, |ui| design::radio_row(ui, selected, label, None))
				.inner
				.clicked()
			{
				draft.explicit_content_filter = level;
			}
		}
	});
}

fn channel_picker(
	ui: &mut egui::Ui,
	state: &State,
	guild: Id,
	selected: &mut Option<Id>,
	voice: bool,
) {
	let choices: Vec<_> = state
		.channels
		.iter()
		.filter(|channel| {
			channel.guild == Some(guild)
				&& state.can_view(channel.id)
				&& if voice {
					channel.kind == 2
				} else {
					matches!(channel.kind, 0 | 5)
				}
		})
		.collect();
	let muted = design::palette(ui).muted;
	let current = selected.and_then(|id| choices.iter().find(|channel| channel.id == id));
	let label = current.map_or_else(
		|| {
			crate::i18n::translate_if_key(if selected.is_some() {
				"server-settings-channel-picker-unavailable-channel"
			} else if voice {
				"server-settings-channel-picker-no-inactive-channel"
			} else {
				"server-settings-channel-picker-no-system-messages-channel"
			})
		},
		|channel| channel.name.clone(),
	);
	let mut select = crate::design::Select::from_id_salt(("server-channel", voice));
	if let Some(channel) = current {
		select = select.icon(crate::icons::channel(channel.kind));
	}
	let empty = choices.is_empty();
	let response = select
		.selected_text(label)
		.width(PICKER_WIDTH.min(ui.available_width()))
		.show_ui(ui, |ui| {
			ui.selectable_value(
				selected,
				None,
				crate::i18n::translate("server-settings-channel-picker-none"),
			);
			for channel in choices {
				ui.selectable_value(
					selected,
					Some(channel.id),
					(
						crate::icons::atom(crate::icons::channel(channel.kind), 16.0, muted),
						channel.name.as_str(),
					),
				);
			}
		})
		.response;
	if empty {
		response.on_hover_text(crate::i18n::translate(
			"server-settings-channel-picker-no-accessible-channels-available",
		));
	}
}
fn timeout_picker(ui: &mut egui::Ui, timeout: &mut u32) {
	crate::design::Select::from_id_salt("server-afk-timeout")
		.selected_text(format!(
			"{} {}",
			*timeout / 60,
			crate::i18n::translate("server-settings-timeout-picker-minutes")
		))
		.width(PICKER_WIDTH.min(ui.available_width()))
		.show_ui(ui, |ui| {
			for seconds in [60, 300, 900, 1800, 3600] {
				ui.selectable_value(
					timeout,
					seconds,
					format!(
						"{} {}",
						seconds / 60,
						crate::i18n::translate("server-settings-timeout-picker-minutes")
					),
				);
			}
		});
}
