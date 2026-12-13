//! Bounded, session-only drafts for the account's global and per-server profiles.
use crate::{avatars::Avatars, design, icons};
use client_core::{Command, State};
use model::{GuildProfile, Id, ProfileEdit, ServerProfileEdit, UserProfile};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Scope {
	#[default]
	Global,
	Server,
}

#[derive(Clone, PartialEq, Eq)]
struct Draft {
	name: String,
	bio: String,
	pronouns: String,
	color: Option<u32>,
	/// `Some(Some(uri))` uploads a new picture, `Some(None)` removes the current one.
	avatar: Option<Option<String>>,
}
impl Draft {
	fn from_profile(profile: &UserProfile) -> Self {
		Self {
			name: profile.global_name.clone().unwrap_or_default(),
			bio: profile.bio.clone(),
			pronouns: profile.pronouns.clone(),
			color: profile.accent_color,
			avatar: None,
		}
	}
	fn changes(&self, profile: &UserProfile) -> ProfileEdit {
		let name = (!self.name.is_empty()).then(|| self.name.clone());
		ProfileEdit {
			global_name: (name != profile.global_name).then_some(name),
			bio: (self.bio != profile.bio).then(|| self.bio.clone()),
			pronouns: (self.pronouns != profile.pronouns).then(|| self.pronouns.clone()),
			accent_color: (self.color != profile.accent_color).then_some(self.color),
			avatar: match &self.avatar {
				// Removing a picture the account does not have is not a change.
				Some(None) if profile.user.avatar.is_none() => None,
				other => other.clone(),
			},
		}
	}
	fn rebase(&mut self, before: &Self, fresh: &Self) {
		if self.name == before.name {
			self.name = fresh.name.clone();
		}
		if self.bio == before.bio {
			self.bio = fresh.bio.clone();
		}
		if self.pronouns == before.pronouns {
			self.pronouns = fresh.pronouns.clone();
		}
		if self.color == before.color {
			self.color = fresh.color;
		}
	}
}

#[derive(Clone, PartialEq, Eq)]
struct ServerDraft {
	nick: String,
	bio: String,
	pronouns: String,
	/// `Some(Some(uri))` uploads a new server picture, `Some(None)` clears the override.
	avatar: Option<Option<String>>,
}
impl ServerDraft {
	fn from_guild(guild: &GuildProfile) -> Self {
		Self {
			nick: guild.nick.clone().unwrap_or_default(),
			bio: guild.bio.clone(),
			pronouns: guild.pronouns.clone(),
			avatar: None,
		}
	}
	fn changes(&self, guild: &GuildProfile, can_nick: bool) -> ServerProfileEdit {
		let nick = (!self.nick.is_empty()).then(|| self.nick.clone());
		ServerProfileEdit {
			nick: (can_nick && nick != guild.nick).then_some(nick),
			bio: (self.bio != guild.bio).then(|| self.bio.clone()),
			pronouns: (self.pronouns != guild.pronouns).then(|| self.pronouns.clone()),
			avatar: match &self.avatar {
				Some(None) if guild.avatar.is_none() => None,
				other => other.clone(),
			},
		}
	}
	fn rebase(&mut self, before: &Self, fresh: &Self) {
		if self.nick == before.nick {
			self.nick = fresh.nick.clone();
		}
		if self.bio == before.bio {
			self.bio = fresh.bio.clone();
		}
		if self.pronouns == before.pronouns {
			self.pronouns = fresh.pronouns.clone();
		}
	}
}

/// What the preview card paints inside the avatar circle.
enum Picture<'a> {
	/// The account's current global picture, fetched like any other avatar.
	Remote,
	/// The server-specific avatar, or global avatar if unset on the server.
	ServerRemote,
	/// A locally chosen image that has not been saved yet.
	Pending(&'a egui::TextureHandle),
	/// A locally chosen image that was just saved; shown until the CDN copy is fetched.
	Saved(&'a egui::TextureHandle),
	/// Removal is pending on the global profile, so the initial placeholder is shown.
	Removed,
}

fn select_preview_picture<'a>(
	draft_avatar: &Option<Option<String>>,
	pending_picture: Option<&'a egui::TextureHandle>,
	saved_picture: Option<&'a (Option<String>, egui::TextureHandle)>,
	confirmed_hash: Option<&String>,
	server: bool,
) -> Picture<'a> {
	match draft_avatar {
		Some(Some(_)) => pending_picture.map_or(
			if server {
				Picture::ServerRemote
			} else {
				Picture::Remote
			},
			Picture::Pending,
		),
		// Clearing a server avatar falls back to the account's global avatar.
		Some(None) => {
			if server {
				Picture::Remote
			} else {
				Picture::Removed
			}
		}
		None => match saved_picture {
			Some((hash, texture)) if hash.is_some() && hash.as_ref() == confirmed_hash => {
				Picture::Saved(texture)
			}
			_ if server && confirmed_hash.is_some() => Picture::ServerRemote,
			_ => Picture::Remote,
		},
	}
}

fn server_preview_profile<'a>(
	server: &'a UserProfile,
	main: Option<&'a UserProfile>,
) -> std::borrow::Cow<'a, UserProfile> {
	let Some(main) = main.filter(|own| own.user.id == server.user.id) else {
		return std::borrow::Cow::Borrowed(server);
	};
	let mut merged = server.clone();
	merged.user.sync_global_identity(&main.user);
	merged.username = main.username.clone();
	merged.global_name = main.global_name.clone();
	merged.bio = main.bio.clone();
	merged.pronouns = main.pronouns.clone();
	merged.banner = main.banner.clone();
	merged.accent_color = main.accent_color;
	merged.theme_colors = main.theme_colors;
	std::borrow::Cow::Owned(merged)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AvatarAction {
	Pick,
	Remove,
	Undo,
}

#[derive(Default)]
pub(super) struct Editor {
	generation: Option<u64>,
	scope: Scope,
	selected_guild: Option<Id>,
	draft: Option<Draft>,
	baseline: Option<Draft>,
	submitted: Option<u64>,
	saved: bool,
	server_draft: Option<ServerDraft>,
	server_baseline: Option<ServerDraft>,
	server_submitted: Option<u64>,
	server_saved: bool,
	preview_link: Option<String>,
	/// Set when the picture button is pressed; the desktop shell opens the native picker.
	pub avatar_request: Option<(u64, Id, u64)>,
	revision: u64,
	choosing: bool,
	picking_scope: Scope,
	picking_guild: Option<Id>,
	pending_picture: Option<egui::TextureHandle>,
	/// Local copy of the last saved picture, keyed by the avatar hash the service returned.
	saved_picture: Option<(Option<String>, egui::TextureHandle)>,
	server_pending_picture: Option<egui::TextureHandle>,
	server_saved_picture: Option<(Option<String>, egui::TextureHandle)>,
	pending_guild_switch: Option<Id>,
}
impl Editor {
	fn cancel_pending_pick(&mut self) {
		if self.choosing {
			self.revision = self.revision.wrapping_add(1);
			self.choosing = false;
			self.avatar_request = None;
			self.picking_guild = None;
		}
	}

	fn server_draft_dirty(&self) -> bool {
		matches!(
			(&self.server_draft, &self.server_baseline),
			(Some(draft), Some(baseline)) if draft != baseline
		)
	}

	fn switch_server(&mut self, guild: Id) {
		self.reset_server_draft();
		self.selected_guild = Some(guild);
	}

	/// Switches to either the global profile (`None`) or a specific server's profile (`Some(guild)`).
	pub fn open_scope(&mut self, guild: Option<Id>) {
		match guild {
			Some(guild) => {
				self.scope = Scope::Server;
				if self.selected_guild != Some(guild) {
					if self.server_draft_dirty() {
						self.pending_guild_switch = Some(guild);
					} else {
						self.switch_server(guild);
					}
				}
			}
			None => {
				self.scope = Scope::Global;
			}
		}
	}

	fn reset_server_draft(&mut self) {
		if self.picking_scope == Scope::Server {
			self.cancel_pending_pick();
		}
		self.server_draft = None;
		self.server_baseline = None;
		self.server_submitted = None;
		self.server_saved = false;
		self.server_pending_picture = None;
		self.server_saved_picture = None;
		self.pending_guild_switch = None;
	}

	/// Result of the native picker. Errors are returned so the caller can toast them.
	pub fn accept_avatar(
		&mut self,
		ctx: &egui::Context,
		request: (u64, Id, u64),
		result: Result<Option<(String, egui::ColorImage)>, &'static str>,
	) -> Result<(), &'static str> {
		if !self.choosing
			|| request
				!= (
					self.generation.unwrap_or_default(),
					request.1,
					self.revision,
				) {
			return Ok(());
		}
		self.choosing = false;
		match result {
			Ok(Some((uri, image))) => {
				if !model::valid_avatar_uri(&uri)
					|| image.resolution()[0] > 512
					|| image.resolution()[1] > 512
				{
					return Err("That picture is too large; choose a simpler image");
				}
				match self.picking_scope {
					Scope::Global => {
						let Some(draft) = self.draft.as_mut() else {
							return Ok(());
						};
						draft.avatar = Some(Some(uri));
						self.pending_picture = Some(ctx.load_texture(
							"profile-avatar-preview",
							image,
							egui::TextureOptions::LINEAR,
						));
						self.saved = false;
					}
					Scope::Server => {
						if self.picking_guild != self.selected_guild {
							return Ok(());
						}
						let Some(draft) = self.server_draft.as_mut() else {
							return Ok(());
						};
						draft.avatar = Some(Some(uri));
						self.server_pending_picture = Some(ctx.load_texture(
							"server-profile-avatar-preview",
							image,
							egui::TextureOptions::LINEAR,
						));
						self.server_saved = false;
					}
				}
				Ok(())
			}
			Ok(None) => Ok(()),
			Err(error) => Err(error),
		}
	}

	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		if self.generation != Some(state.generation) {
			let (scope, selected_guild) = if self.generation.is_none() {
				(self.scope, self.selected_guild)
			} else {
				(Scope::Global, None)
			};
			*self = Self {
				generation: Some(state.generation),
				scope,
				selected_guild,
				..Self::default()
			};
		}
		let selected = usize::from(self.scope == Scope::Server);
		ui.add_enabled_ui(!self.choosing, |ui| {
			let labels = if design::is_rtl() {
				["profile-edit-scope-server", "profile-edit-scope-main"]
			} else {
				["profile-edit-scope-main", "profile-edit-scope-server"]
			};
			let visual_selected = if design::is_rtl() {
				1 - selected
			} else {
				selected
			};
			let row = |ui: &mut egui::Ui| design::segmented(ui, &labels, visual_selected);
			let next = if design::is_rtl() {
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), row)
					.inner
			} else {
				row(ui)
			};
			if let Some(next) = next {
				let next = if design::is_rtl() { 1 - next } else { next };
				self.scope = if next == 0 {
					Scope::Global
				} else {
					Scope::Server
				};
			}
		});
		ui.add_space(6.0);
		match self.scope {
			Scope::Global => self.show_global(ui, state, avatars, commands),
			Scope::Server => self.show_server(ui, state, avatars, commands),
		}
	}

	fn show_global(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		if state.own_profile.data.is_none()
			&& !state.own_profile.loading
			&& state.own_profile.error.is_none()
			&& let Some(command) = state.load_own_profile()
		{
			commands.push(command);
		}
		if self.submitted == Some(state.own_profile.request) && !state.own_profile.saving {
			self.submitted = None;
			if state.own_profile.error.is_none()
				&& let Some(profile) = &state.own_profile.data
			{
				let uploaded = self
					.draft
					.as_ref()
					.is_some_and(|draft| matches!(draft.avatar, Some(Some(_))));
				self.saved_picture = match (uploaded, self.pending_picture.take()) {
					(true, Some(texture)) => Some((profile.user.avatar.clone(), texture)),
					_ => None,
				};
				self.draft = Some(Draft::from_profile(profile));
				self.saved = true;
			}
		}
		let colors = design::palette(ui);
		// A reload keeps this line over the form; the first load sketches the form instead.
		if state.own_profile.loading && state.own_profile.data.is_some() {
			loading_line(ui, "profile-edit-show-loading-your-profile", colors.muted);
		}
		if let Some(error) = state.own_profile.error {
			design::notice(ui, design::Level::Error, error);
			if !state.own_profile.loading
				&& !state.own_profile.saving
				&& design::text_action(
					ui,
					&crate::i18n::translate("profile-edit-show-reload-profile"),
				)
				.clicked()
				&& let Some(command) = state.load_own_profile()
			{
				commands.push(command);
			}
		}
		let Some(profile) = state.own_profile.data.as_ref() else {
			if state.own_profile.loading {
				pending_editor(ui, false);
			}
			return;
		};
		let fresh = Draft::from_profile(profile);
		if let (Some(draft), Some(before)) = (&mut self.draft, &self.baseline) {
			draft.rebase(before, &fresh);
		}
		self.baseline = Some(fresh);
		let draft = self
			.draft
			.get_or_insert_with(|| Draft::from_profile(profile));
		let before = draft.clone();
		let editable = !state.own_profile.loading && !state.own_profile.saving;
		let mut action = None;
		let width = ui.available_width();
		if let Some(form_width) = columns(width) {
			let pending_picture = self.pending_picture.as_ref();
			let saved_picture = &self.saved_picture;
			let choosing = self.choosing;
			let preview_link = &mut self.preview_link;
			ui.horizontal_top(|ui| {
				ui.spacing_mut().item_spacing.x = COLUMN_GAP;
				let rtl = design::is_rtl();
				for show_preview in [rtl, !rtl] {
					if show_preview {
						ui.vertical(|ui| {
							ui.set_width(PREVIEW_WIDTH);
							let picture = select_preview_picture(
								&draft.avatar,
								pending_picture,
								saved_picture.as_ref(),
								profile.user.avatar.as_ref(),
								false,
							);
							let preview_data = PreviewData::global(draft, profile, picture);
							if let Some(picked) = preview(
								ui,
								&preview_data,
								profile,
								avatars,
								(state.demo, &state.guilds),
								preview_link,
								editable && !choosing,
							) {
								action = Some(picked);
							}
						});
					} else {
						ui.allocate_ui_with_layout(
							egui::vec2(form_width, 0.0),
							egui::Layout::top_down(egui::Align::Min),
							|ui| {
								ui.add_enabled_ui(editable, |ui| {
									action = form(ui, draft, profile, choosing).or(action);
								});
							},
						);
					}
				}
			});
		} else {
			let choosing = self.choosing;
			ui.add_enabled_ui(editable, |ui| {
				action = form(ui, draft, profile, choosing);
			});
		}
		match action {
			Some(AvatarAction::Pick) if editable && !self.choosing => {
				self.revision = self.revision.wrapping_add(1);
				self.choosing = true;
				self.picking_scope = Scope::Global;
				self.picking_guild = None;
				self.avatar_request = Some((state.generation, profile.user.id, self.revision));
			}
			Some(AvatarAction::Remove) => {
				draft.avatar = Some(None);
				self.pending_picture = None;
			}
			Some(AvatarAction::Undo) => {
				draft.avatar = None;
				self.pending_picture = None;
			}
			_ => {}
		}
		if *draft != before {
			self.saved = false;
		}
		let changes = draft.changes(profile);
		let changed = changes != ProfileEdit::default();
		if !changes.valid() {
			design::notice(
				ui,
				design::Level::Error,
				&crate::i18n::translate(
					"profile-edit-show-check-character-limits-and-remove-control-characters-a-display-name",
				),
			);
		}
		ui.add_space(10.0);
		let save_action = save_bar(
			ui,
			state.own_profile.saving,
			self.saved,
			changed,
			changes.valid() && !self.choosing && state.can_save_own_profile(),
			editable,
			state.demo,
			(
				"profile-edit-show-saving-profile",
				"profile-edit-show-profile-saved",
			),
		);
		match save_action {
			Some(SaveBarAction::Save) => {
				if let Some(command) = state.save_own_profile(changes) {
					self.submitted = Some(state.own_profile.request);
					self.saved = false;
					commands.push(command);
				}
			}
			Some(SaveBarAction::Cancel) => {
				if self.picking_scope == Scope::Global {
					self.cancel_pending_pick();
				}
				self.draft = state.own_profile.data.as_ref().map(Draft::from_profile);
				self.pending_picture = None;
				self.saved = false;
			}
			None => {}
		}
		if columns(width).is_none()
			&& let (Some(draft), Some(profile)) = (&self.draft, &state.own_profile.data)
		{
			ui.add_space(16.0);
			let picture = select_preview_picture(
				&draft.avatar,
				self.pending_picture.as_ref(),
				self.saved_picture.as_ref(),
				profile.user.avatar.as_ref(),
				false,
			);
			let preview_data = PreviewData::global(draft, profile, picture);
			preview(
				ui,
				&preview_data,
				profile,
				avatars,
				(state.demo, &state.guilds),
				&mut self.preview_link,
				false,
			);
		}
		crate::markdown::confirm_external_link(ui.ctx(), &mut self.preview_link, true);
		if !state.demo && !state.gateway_connected {
			design::hint(
				ui,
				&crate::i18n::translate("profile-edit-show-reconnect-to-save-your-profile"),
			);
		}
	}

	fn show_server(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		if state.guilds.is_empty() {
			design::empty_state(
				ui,
				icons::Icon::Servers,
				&crate::i18n::translate("profile-edit-server-no-servers"),
				&crate::i18n::translate("profile-edit-server-no-servers-detail"),
			);
			return;
		}
		let current_channel_guild = state
			.selected
			.and_then(|id| state.channel(id))
			.and_then(|channel| channel.guild);
		if self
			.selected_guild
			.is_none_or(|guild| state.guild(guild).is_none())
		{
			self.reset_server_draft();
			self.selected_guild = current_channel_guild
				.filter(|guild| state.guild(*guild).is_some())
				.or_else(|| state.guilds.first().map(|guild| guild.id));
		}
		let Some(mut guild) = self.selected_guild else {
			return;
		};
		let selected_name = state
			.guild(guild)
			.map(|entry| entry.name.clone())
			.unwrap_or_default();
		let mut picked_guild = guild;
		let selector_enabled = !state.own_server_profile.saving && !self.choosing;
		ui.add_enabled_ui(selector_enabled, |ui| {
			field_label(ui, "profile-edit-server-choose-server", None);
			design::Select::from_id_salt("profile-server-select")
				.selected_text(&selected_name)
				.width(ui.available_width().min(360.0))
				.truncate()
				.icon(icons::Icon::Servers)
				.show_ui(ui, |ui| {
					for entry in &state.guilds {
						ui.selectable_value(&mut picked_guild, entry.id, &entry.name);
					}
				});
		});
		if picked_guild != guild {
			if self.server_draft_dirty() {
				self.pending_guild_switch = Some(picked_guild);
			} else {
				self.switch_server(picked_guild);
				guild = picked_guild;
			}
		}
		if let Some(target) = self.pending_guild_switch {
			let mut confirm = false;
			let mut cancel = false;
			let response = crate::dialog::Dialog::new(
				"profile-confirm-server-switch",
				crate::i18n::translate("profile-edit-server-discard-title"),
			)
			.subtitle(crate::i18n::translate("profile-edit-server-discard-detail"))
			.width(420.0)
			.show(ui.ctx(), |d| {
				d.footer(|ui| {
					confirm = crate::dialog::action(
						ui,
						"profile-edit-server-discard-confirm",
						crate::dialog::Action::Danger,
					)
					.clicked();
					cancel = crate::dialog::action(
						ui,
						"profile-edit-server-discard-cancel",
						crate::dialog::Action::Neutral,
					)
					.clicked();
				});
			});
			cancel |= response.close;
			if confirm && !cancel {
				self.switch_server(target);
				guild = target;
			} else if cancel {
				self.pending_guild_switch = None;
			}
		}
		ui.add_space(12.0);
		if (state.own_server_profile.guild != Some(guild)
			|| (state.own_server_profile.data.is_none()
				&& state.own_server_profile.error.is_none()))
			&& !state.own_server_profile.loading
			&& !state.own_server_profile.saving
			&& let Some(command) = state.load_own_server_profile(guild)
		{
			commands.push(command);
		}
		if self.server_submitted == Some(state.own_server_profile.request)
			&& !state.own_server_profile.saving
		{
			self.server_submitted = None;
			if state.own_server_profile.error.is_none()
				&& let Some(profile) = &state.own_server_profile.data
				&& let Some(guild_profile) =
					profile.guild.as_ref().filter(|entry| entry.guild == guild)
			{
				let uploaded = self
					.server_draft
					.as_ref()
					.is_some_and(|draft| matches!(draft.avatar, Some(Some(_))));
				self.server_saved_picture = match (uploaded, self.server_pending_picture.take()) {
					(true, Some(texture)) => Some((guild_profile.avatar.clone(), texture)),
					_ => self
						.server_saved_picture
						.take()
						.filter(|(hash, _)| *hash == guild_profile.avatar),
				};
				let mut draft = ServerDraft::from_guild(guild_profile);
				// A nickname the save could not send stays as an unsaved edit.
				if !state.can_edit_guild_nickname(guild, profile.user.id)
					&& let Some(old) = &self.server_draft
				{
					draft.nick.clone_from(&old.nick);
				}
				self.server_saved = draft == ServerDraft::from_guild(guild_profile);
				self.server_draft = Some(draft);
			}
		}
		let colors = design::palette(ui);
		let has_matching_data = state.own_server_profile.data.as_ref().is_some_and(|data| {
			data.guild
				.as_ref()
				.is_some_and(|entry| entry.guild == guild)
		});
		if state.own_server_profile.loading && has_matching_data {
			loading_line(ui, "profile-edit-server-loading", colors.muted);
		}
		if let Some(error) = state.own_server_profile.error {
			design::notice(ui, design::Level::Error, error);
			if !state.own_server_profile.loading
				&& !state.own_server_profile.saving
				&& design::text_action(ui, &crate::i18n::translate("profile-edit-server-reload"))
					.clicked()
				&& let Some(command) = state.load_own_server_profile(guild)
			{
				commands.push(command);
			}
		}
		let Some(profile) = state.own_server_profile.data.as_ref().filter(|data| {
			data.guild
				.as_ref()
				.is_some_and(|entry| entry.guild == guild)
		}) else {
			if state.own_server_profile.loading {
				pending_editor(ui, true);
			}
			return;
		};
		let Some(guild_profile) = profile.guild.as_ref() else {
			return;
		};
		let fresh = ServerDraft::from_guild(guild_profile);
		if let (Some(draft), Some(before)) = (&mut self.server_draft, &self.server_baseline) {
			draft.rebase(before, &fresh);
		}
		self.server_baseline = Some(fresh);
		if self.server_draft.is_none() {
			forget_server_fields(ui);
		}
		let draft = self
			.server_draft
			.get_or_insert_with(|| ServerDraft::from_guild(guild_profile));
		let before = draft.clone();
		let editable = !state.own_server_profile.loading && !state.own_server_profile.saving;
		let can_nick = state.can_edit_guild_nickname(guild, profile.user.id);
		let user_id = profile.user.id;
		let mut action = None;
		let width = ui.available_width();
		let show_nitro_hint = state.premium_type != 2 && !state.demo;
		let preview_profile = server_preview_profile(profile, state.own_profile.data.as_ref());
		if let Some(form_width) = columns(width) {
			let pending_picture = self.server_pending_picture.as_ref();
			let saved_picture = &self.server_saved_picture;
			let choosing = self.choosing;
			let preview_link = &mut self.preview_link;
			ui.horizontal_top(|ui| {
				ui.spacing_mut().item_spacing.x = COLUMN_GAP;
				let rtl = design::is_rtl();
				for show_preview in [rtl, !rtl] {
					if show_preview {
						ui.vertical(|ui| {
							ui.set_width(PREVIEW_WIDTH);
							let picture = select_preview_picture(
								&draft.avatar,
								pending_picture,
								saved_picture.as_ref(),
								guild_profile.avatar.as_ref(),
								true,
							);
							let preview_data =
								PreviewData::server(draft, &preview_profile, picture);
							if let Some(picked) = preview(
								ui,
								&preview_data,
								&preview_profile,
								avatars,
								(state.demo, &state.guilds),
								preview_link,
								editable && !choosing,
							) {
								action = Some(picked);
							}
						});
					} else {
						ui.allocate_ui_with_layout(
							egui::vec2(form_width, 0.0),
							egui::Layout::top_down(egui::Align::Min),
							|ui| {
								ui.add_enabled_ui(editable, |ui| {
									action = server_form(
										ui,
										draft,
										guild_profile,
										choosing,
										can_nick,
										show_nitro_hint,
									)
									.or(action);
								});
							},
						);
					}
				}
			});
		} else {
			let choosing = self.choosing;
			ui.add_enabled_ui(editable, |ui| {
				action = server_form(
					ui,
					draft,
					guild_profile,
					choosing,
					can_nick,
					show_nitro_hint,
				);
			});
		}
		match action {
			Some(AvatarAction::Pick) if editable && !self.choosing => {
				self.revision = self.revision.wrapping_add(1);
				self.choosing = true;
				self.picking_scope = Scope::Server;
				self.picking_guild = Some(guild);
				self.avatar_request = Some((state.generation, user_id, self.revision));
			}
			Some(AvatarAction::Remove) => {
				draft.avatar = Some(None);
				self.server_pending_picture = None;
			}
			Some(AvatarAction::Undo) => {
				draft.avatar = None;
				self.server_pending_picture = None;
			}
			_ => {}
		}
		if *draft != before {
			self.server_saved = false;
		}
		let changes = draft.changes(guild_profile, can_nick);
		let reset_draft = ServerDraft::from_guild(guild_profile);
		let sendable = changes != ServerProfileEdit::default();
		// A nickname edit blocked by a revoked permission still counts as unsaved, so Cancel stays.
		let changed = sendable || *draft != reset_draft;
		if !changes.valid() {
			design::notice(
				ui,
				design::Level::Error,
				&crate::i18n::translate("profile-edit-server-invalid"),
			);
		}
		ui.add_space(10.0);
		let save_action = save_bar(
			ui,
			state.own_server_profile.saving,
			self.server_saved,
			changed,
			sendable
				&& changes.valid()
				&& !self.choosing
				&& state.can_save_own_server_profile(guild),
			editable,
			state.demo,
			("profile-edit-server-saving", "profile-edit-server-saved"),
		);
		match save_action {
			Some(SaveBarAction::Save) => {
				if let Some(command) = state.save_own_server_profile(guild, changes) {
					self.server_submitted = Some(state.own_server_profile.request);
					self.server_saved = false;
					commands.push(command);
				}
			}
			Some(SaveBarAction::Cancel) => {
				if self.picking_scope == Scope::Server {
					self.cancel_pending_pick();
				}
				self.server_draft = Some(reset_draft);
				self.server_pending_picture = None;
				self.server_saved = false;
				forget_server_fields(ui);
			}
			None => {}
		}
		if columns(width).is_none()
			&& let Some(draft) = &self.server_draft
			&& let Some(profile) = state.own_server_profile.data.as_ref().filter(|data| {
				data.guild
					.as_ref()
					.is_some_and(|entry| entry.guild == guild)
			})
			&& let Some(guild_profile) = profile.guild.as_ref()
		{
			ui.add_space(16.0);
			let preview_profile = server_preview_profile(profile, state.own_profile.data.as_ref());
			let picture = select_preview_picture(
				&draft.avatar,
				self.server_pending_picture.as_ref(),
				self.server_saved_picture.as_ref(),
				guild_profile.avatar.as_ref(),
				true,
			);
			let preview_data = PreviewData::server(draft, &preview_profile, picture);
			preview(
				ui,
				&preview_data,
				&preview_profile,
				avatars,
				(state.demo, &state.guilds),
				&mut self.preview_link,
				false,
			);
		}
		crate::markdown::confirm_external_link(ui.ctx(), &mut self.preview_link, true);
		if !state.demo && !state.gateway_connected {
			design::hint(ui, &crate::i18n::translate("profile-edit-server-reconnect"));
		}
	}
}

#[derive(Clone, Copy)]
enum SaveBarAction {
	Save,
	Cancel,
}

fn loading_line(ui: &mut egui::Ui, key: &str, color: egui::Color32) {
	ui.horizontal(|ui| {
		ui.add(egui::Spinner::new().size(14.0));
		ui.label(
			egui::RichText::new(crate::i18n::translate(key))
				.size(13.0)
				.color(color),
		);
	});
}

#[allow(clippy::too_many_arguments)]
fn save_bar(
	ui: &mut egui::Ui,
	saving: bool,
	saved: bool,
	changed: bool,
	can_save: bool,
	editable: bool,
	demo: bool,
	(saving_key, saved_key): (&str, &str),
) -> Option<SaveBarAction> {
	let colors = design::palette(ui);
	let mut action = None;
	egui::Frame::new()
		.fill(colors.base)
		.corner_radius(8)
		.inner_margin(egui::Margin::symmetric(12, 8))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 12.0;
				let status = if saving {
					Some((crate::i18n::translate(saving_key), colors.muted, true))
				} else if saved {
					Some((
						crate::i18n::translate_if_key(if demo {
							"profile-edit-show-saved-in-preview"
						} else {
							saved_key
						}),
						colors.positive,
						false,
					))
				} else if changed {
					Some((
						crate::i18n::translate("profile-edit-show-you-have-unsaved-changes"),
						colors.text,
						false,
					))
				} else {
					None
				};
				let draw_status = |ui: &mut egui::Ui| {
					if let Some((text, color, spinner)) = &status {
						if *spinner {
							ui.add(egui::Spinner::new().size(14.0));
						}
						ui.label(egui::RichText::new(text.clone()).size(13.0).color(*color));
					}
				};
				let mut draw_actions = |ui: &mut egui::Ui| {
					ui.with_layout(crate::design::end_layout(egui::Align::Center), |ui| {
						ui.add_enabled_ui(changed && can_save, |ui| {
							if design::button(
								ui,
								&crate::i18n::translate("profile-edit-show-save-changes"),
								design::ButtonKind::Primary,
							)
							.clicked()
							{
								action = Some(SaveBarAction::Save);
							}
						});
						ui.add_enabled_ui(changed && editable, |ui| {
							if design::button(
								ui,
								&crate::i18n::translate("profile-edit-show-cancel"),
								design::ButtonKind::Neutral,
							)
							.clicked()
							{
								action = Some(SaveBarAction::Cancel);
							}
						});
					});
				};
				if design::is_rtl() {
					draw_actions(ui);
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						draw_status(ui);
					});
				} else {
					draw_status(ui);
					draw_actions(ui);
				}
			});
		});
	action
}

fn avatar_row(
	ui: &mut egui::Ui,
	title_key: &str,
	avatar_override: Option<&Option<String>>,
	has_remote: bool,
	remove_hint_key: &str,
	choosing: bool,
) -> Option<AvatarAction> {
	let mut action = None;
	let has_picture = match avatar_override {
		Some(value) => value.is_some(),
		None => has_remote,
	};
	design::row(
		ui,
		title_key,
		Some(match avatar_override {
			Some(Some(_)) => "profile-edit-form-new-picture-chosen-save-to-upload-it",
			Some(None) => remove_hint_key,
			None => "profile-edit-form-png-jpeg-gif-or-webp-up-to-8-mb-cropped",
		}),
		|ui| {
			ui.add_enabled_ui(!choosing, |ui| {
				if design::button(
					ui,
					&crate::i18n::translate("profile-edit-form-change"),
					design::ButtonKind::Outline,
				)
				.clicked()
				{
					action = Some(AvatarAction::Pick);
				}
			});
			if avatar_override.is_some() {
				if design::text_action(ui, &crate::i18n::translate("profile-edit-form-undo"))
					.clicked()
				{
					action = Some(AvatarAction::Undo);
				}
			} else if has_picture
				&& design::text_action(ui, &crate::i18n::translate("profile-edit-form-remove"))
					.clicked()
			{
				action = Some(AvatarAction::Remove);
			}
			if choosing {
				ui.add(egui::Spinner::new().size(14.0));
			}
		},
	);
	action
}

fn form(
	ui: &mut egui::Ui,
	draft: &mut Draft,
	profile: &UserProfile,
	choosing: bool,
) -> Option<AvatarAction> {
	ui.spacing_mut().item_spacing.y = 6.0;
	let action = avatar_row(
		ui,
		"profile-edit-form-profile-picture",
		draft.avatar.as_ref(),
		profile.user.avatar.is_some(),
		"profile-edit-form-your-picture-will-be-removed-when-you-save",
		choosing,
	);
	ui.add_space(10.0);
	field(
		ui,
		"profile-edit-form-display-name",
		"profile-display-name",
		&mut draft.name,
		model::MAX_PROFILE_NAME_CHARS,
		false,
	);
	field_hint(ui, "profile-edit-form-leave-blank-to-use-your-username");
	ui.add_space(8.0);
	field(
		ui,
		"profile-edit-form-pronouns",
		"profile-pronouns",
		&mut draft.pronouns,
		model::MAX_PROFILE_PRONOUNS_CHARS,
		false,
	);
	ui.add_space(8.0);
	field(
		ui,
		"profile-edit-form-about-me",
		"profile-about-me",
		&mut draft.bio,
		model::MAX_PROFILE_BIO_CHARS,
		true,
	);
	ui.add_space(8.0);
	let mut enabled = draft.color.is_some();
	design::row(
		ui,
		"profile-edit-form-profile-color",
		Some("profile-edit-form-tints-your-banner-when-you-have-not-set-a-banner"),
		|ui| {
			if let Some(color) = &mut draft.color {
				let mut rgb = [(*color >> 16) as u8, (*color >> 8) as u8, *color as u8];
				if design::color_edit(ui, &mut rgb)
					.on_hover_text(crate::i18n::translate(
						"profile-edit-form-choose-profile-color",
					))
					.changed()
				{
					*color =
						(u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2]);
				}
				if design::text_action(ui, &crate::i18n::translate("profile-edit-form-use-default"))
					.clicked()
				{
					enabled = false;
				}
			} else if design::text_action(
				ui,
				&crate::i18n::translate("profile-edit-form-custom-color"),
			)
			.clicked()
			{
				enabled = true;
			}
		},
	);
	if enabled != draft.color.is_some() {
		// Start from the profile's own colors rather than the app accent.
		draft.color = enabled.then(|| {
			profile
				.accent_color
				.or(profile.theme_colors.map(|[top, _]| top))
				.unwrap_or(design::DEFAULT_PRIMARY_RGB)
		});
	}
	action
}

const SERVER_FIELD_IDS: [&str; 3] = [
	"profile-server-nickname",
	"profile-server-pronouns",
	"profile-server-about-me",
];

/// One set of field ids serves every server, so a fresh or discarded draft drops their
/// undo history: Undo must not restore another server's or discarded text.
fn forget_server_fields(ui: &egui::Ui) {
	ui.data_mut(|data| {
		for id in SERVER_FIELD_IDS {
			data.remove::<egui::text_edit::TextEditState>(egui::Id::unique(id));
		}
	});
}

fn server_form(
	ui: &mut egui::Ui,
	draft: &mut ServerDraft,
	guild: &GuildProfile,
	choosing: bool,
	can_nick: bool,
	show_nitro_hint: bool,
) -> Option<AvatarAction> {
	ui.spacing_mut().item_spacing.y = 6.0;
	let action = avatar_row(
		ui,
		"profile-edit-server-picture",
		draft.avatar.as_ref(),
		guild.avatar.is_some(),
		"profile-edit-server-picture-remove-hint",
		choosing,
	);
	ui.add_space(10.0);
	ui.add_enabled_ui(can_nick, |ui| {
		field(
			ui,
			"profile-edit-server-nickname",
			SERVER_FIELD_IDS[0],
			&mut draft.nick,
			model::MAX_PROFILE_NAME_CHARS,
			false,
		);
	});
	field_hint(
		ui,
		if can_nick {
			"profile-edit-server-nickname-hint"
		} else {
			"profile-edit-server-nickname-no-permission"
		},
	);
	ui.add_space(8.0);
	field(
		ui,
		"profile-edit-form-pronouns",
		SERVER_FIELD_IDS[1],
		&mut draft.pronouns,
		model::MAX_PROFILE_PRONOUNS_CHARS,
		false,
	);
	field_hint(ui, "profile-edit-server-pronouns-hint");
	ui.add_space(8.0);
	field(
		ui,
		"profile-edit-form-about-me",
		SERVER_FIELD_IDS[2],
		&mut draft.bio,
		model::MAX_PROFILE_BIO_CHARS,
		true,
	);
	field_hint(ui, "profile-edit-server-about-me-hint");
	if show_nitro_hint {
		ui.add_space(4.0);
		design::hint(
			ui,
			&crate::i18n::translate("profile-edit-server-nitro-hint"),
		);
	}
	action
}

fn field(
	ui: &mut egui::Ui,
	label: &str,
	id: impl std::hash::Hash + std::fmt::Debug,
	value: &mut String,
	limit: usize,
	multiline: bool,
) {
	let colors = design::palette(ui);
	let counter = multiline.then(|| format!("{} / {limit}", value.chars().count()));
	let label_id = field_label(ui, label, counter);
	let align = if design::is_rtl() {
		egui::Align2::RIGHT_CENTER
	} else {
		egui::Align2::LEFT_CENTER
	};
	let edit = if multiline {
		egui::TextEdit::multiline(value).desired_rows(BIO_ROWS)
	} else {
		egui::TextEdit::singleline(value).align(align)
	};
	design::input(
		ui,
		edit.id(egui::Id::unique(id))
			.char_limit(limit)
			.font(field_font())
			.text_color(colors.text),
	)
	.labelled_by(label_id);
}

/// Width of the preview column beside the form, and the gap between them.
const PREVIEW_WIDTH: f32 = 300.0;
const COLUMN_GAP: f32 = 24.0;
/// The preview's banner height, avatar size and the least height of its details panel.
const BANNER: f32 = 90.0;
const AVATAR: f32 = 80.0;
/// The card-coloured ring behind the preview avatar.
const AVATAR_RING: f32 = AVATAR * 0.5 + 6.0;
/// The preview banner is the card's top: only its upper corners are rounded.
const BANNER_CORNERS: egui::CornerRadius = egui::CornerRadius {
	nw: 12,
	ne: 12,
	sw: 0,
	se: 0,
};
const PANEL_MIN_HEIGHT: f32 = 138.0;
/// Text rows the About Me field shows.
const BIO_ROWS: usize = 4;

/// The form column's width when the preview fits beside it, or `None` when it stacks below.
fn columns(width: f32) -> Option<f32> {
	(width >= 620.0).then_some(width - PREVIEW_WIDTH - COLUMN_GAP)
}

fn field_font() -> egui::FontId {
	egui::FontId::proportional(15.0)
}

/// A field's uppercase label row, with its character counter on the right when given.
fn field_label(ui: &mut egui::Ui, label: &str, counter: Option<String>) -> egui::Id {
	let colors = design::palette(ui);
	let label = crate::i18n::translate_if_key(label);
	ui.horizontal(|ui| {
		if design::is_rtl() {
			if let Some(counter) = counter {
				ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
					ui.label(egui::RichText::new(counter).size(11.0).color(colors.muted));
				});
			}
			let label = ui
				.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.label(design::eyebrow(ui, &label, colors.muted))
				})
				.inner;
			label.id
		} else {
			let label = ui.label(design::eyebrow(ui, &label, colors.muted));
			if let Some(counter) = counter {
				ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
					ui.label(egui::RichText::new(counter).size(11.0).color(colors.muted));
				});
			}
			label.id
		}
	})
	.inner
}

fn field_hint(ui: &mut egui::Ui, key: &str) {
	let label = egui::Label::new(
		egui::RichText::new(crate::i18n::translate(key))
			.size(12.0)
			.color(design::palette(ui).muted),
	)
	.wrap();
	if design::is_rtl() {
		ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
			ui.add(label);
		});
	} else {
		ui.add(label);
	}
}

fn preview_heading(ui: &mut egui::Ui) {
	let text = design::eyebrow(
		ui,
		crate::i18n::translate("profile-edit-preview-preview"),
		design::palette(ui).muted,
	);
	if design::is_rtl() {
		ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
			ui.label(text);
		});
	} else {
		ui.label(text);
	}
	ui.add_space(4.0);
}

/// The editor while the profile loads: the form's real titles, labels and hints over input
/// placeholders, and beside it on wide pages the preview's banner, avatar and name lines.
fn pending_editor(ui: &mut egui::Ui, server: bool) {
	let label = crate::i18n::translate(if server {
		"profile-edit-server-loading"
	} else {
		"profile-edit-show-loading-your-profile"
	});
	let width = ui.available_width();
	if let Some(form_width) = columns(width) {
		ui.horizontal_top(|ui| {
			ui.spacing_mut().item_spacing.x = COLUMN_GAP;
			ui.allocate_ui_with_layout(
				egui::vec2(form_width, 0.0),
				egui::Layout::top_down(egui::Align::Min),
				|ui| pending_form(ui, &label, server),
			);
			ui.vertical(|ui| {
				ui.set_width(PREVIEW_WIDTH);
				pending_preview(ui);
			});
		});
	} else {
		pending_form(ui, &label, server);
	}
}

fn pending_form(ui: &mut egui::Ui, label: &str, server: bool) {
	use crate::skeleton::form as pending;
	ui.spacing_mut().item_spacing.y = 6.0;
	design::row(
		ui,
		if server {
			"profile-edit-server-picture"
		} else {
			"profile-edit-form-profile-picture"
		},
		Some("profile-edit-form-png-jpeg-gif-or-webp-up-to-8-mb-cropped"),
		|ui| pending::controls(ui, label, &[92.0], design::BUTTON_HEIGHT),
	);
	ui.add_space(10.0);
	let fields = if server {
		[
			("profile-edit-server-nickname", 1),
			("profile-edit-form-pronouns", 1),
			("profile-edit-form-about-me", BIO_ROWS),
		]
	} else {
		[
			("profile-edit-form-display-name", 1),
			("profile-edit-form-pronouns", 1),
			("profile-edit-form-about-me", BIO_ROWS),
		]
	};
	for (index, (key, rows)) in fields.into_iter().enumerate() {
		if index > 0 {
			ui.add_space(8.0);
		}
		field_label(ui, key, None);
		pending::input(ui, "", Some(field_font()), rows);
		if index == 0 {
			field_hint(
				ui,
				if server {
					"profile-edit-server-nickname-hint"
				} else {
					"profile-edit-form-leave-blank-to-use-your-username"
				},
			);
		}
	}
	if !server {
		ui.add_space(8.0);
		design::row(
			ui,
			"profile-edit-form-profile-color",
			Some("profile-edit-form-tints-your-banner-when-you-have-not-set-a-banner"),
			|ui| {
				let height = ui.spacing().interact_size.y;
				pending::controls(ui, "", &[96.0], height);
			},
		);
	}
}

/// The preview card's banner, avatar and details panel with the name and username lines.
fn pending_preview(ui: &mut egui::Ui) {
	use crate::skeleton::{bar, circle, frame_tint, outline};
	use egui::{pos2, vec2};
	preview_heading(ui);
	let page = design::palette(ui).chat;
	let (name, username) = ui.fonts_mut(|fonts| {
		(
			fonts.row_height(&egui::FontId::new(20.0, design::semibold_family(ui.ctx()))),
			fonts.row_height(&egui::FontId::proportional(13.0)),
		)
	});
	// The panel starts 12px under the avatar, which hangs half below the banner, and pads
	// its lines by 12px; the card adds 12px under it.
	let panel_top = BANNER + AVATAR * 0.5 + 12.0;
	let panel = PANEL_MIN_HEIGHT + 24.0;
	crate::skeleton::custom(
		ui,
		"",
		vec2(ui.available_width(), panel_top + panel + 12.0),
		|painter, rect, fill| {
			let width = rect.width();
			// One card frames the banner and the inset panel, as the loaded preview does;
			// without it the panel's inset reads as misalignment.
			outline(painter, fill, rect, 12.0);
			// The banner is the card's top, rounded like the loaded card's.
			outline(
				painter,
				fill,
				egui::Rect::from_min_size(rect.min, vec2(width, BANNER)),
				BANNER_CORNERS,
			);
			// A ring in the card's own colour sets the avatar off the banner, as on the
			// loaded card: the page colour under the card's frame tint.
			let avatar = pos2(rect.left() + 16.0 + AVATAR * 0.5, rect.top() + BANNER);
			circle(painter, page, avatar, AVATAR_RING);
			circle(painter, frame_tint(fill), avatar, AVATAR_RING);
			circle(painter, fill, avatar, AVATAR * 0.5);
			let panel = egui::Rect::from_min_size(
				rect.min + vec2(12.0, panel_top),
				vec2(width - 24.0, panel),
			);
			outline(painter, fill, panel, 8.0);
			let text = panel.min + vec2(12.0, 12.0);
			bar(
				painter,
				fill,
				text + vec2(0.0, (name - 12.0) * 0.5),
				vec2(width * 0.5, 12.0),
			);
			bar(
				painter,
				fill,
				text + vec2(0.0, name + 4.0 + (username - 10.0) * 0.5),
				vec2(width * 0.35, 10.0),
			);
		},
	);
}

struct PreviewData<'a> {
	name: &'a str,
	pronouns: &'a str,
	bio: &'a str,
	color: Option<u32>,
	picture: Picture<'a>,
}
impl<'a> PreviewData<'a> {
	fn global(draft: &'a Draft, profile: &'a UserProfile, picture: Picture<'a>) -> Self {
		let name = if draft.name.is_empty() {
			&profile.username
		} else {
			&draft.name
		};
		Self {
			name,
			pronouns: &draft.pronouns,
			bio: &draft.bio,
			color: draft.color,
			picture,
		}
	}
	fn server(draft: &'a ServerDraft, profile: &'a UserProfile, picture: Picture<'a>) -> Self {
		let name = if !draft.nick.is_empty() {
			draft.nick.as_str()
		} else {
			profile
				.global_name
				.as_deref()
				.filter(|s| !s.is_empty())
				.unwrap_or(&profile.username)
		};
		let pronouns = if !draft.pronouns.is_empty() {
			draft.pronouns.as_str()
		} else {
			&profile.pronouns
		};
		let bio = if !draft.bio.is_empty() {
			draft.bio.as_str()
		} else {
			&profile.bio
		};
		Self {
			name,
			pronouns,
			bio,
			color: profile.accent_color,
			picture,
		}
	}
}

#[allow(clippy::too_many_arguments)]
fn preview(
	ui: &mut egui::Ui,
	data: &PreviewData<'_>,
	profile: &UserProfile,
	avatars: &mut Avatars,
	media: (bool, &[model::Guild]),
	opening: &mut Option<String>,
	clickable: bool,
) -> Option<AvatarAction> {
	let (demo, guilds) = media;
	let colors = design::palette(ui);
	let mut action = None;
	preview_heading(ui);
	// Paint with the profile's own colors, as other people see the card, not the app theme.
	let theme = crate::profiles::Theme::new(&colors, profile.theme_colors);
	let rgb = |c: u32| egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
	ui.scope(|ui| {
		let background = ui.painter().add(egui::Shape::Noop);
		ui.visuals_mut().override_text_color = Some(theme.text);
		ui.visuals_mut().hyperlink_color = theme.link;
		ui.set_width(ui.available_width());
		ui.spacing_mut().item_spacing.y = 0.0;
		{
			let (banner, _) = ui.allocate_exact_size(
				egui::vec2(ui.available_width(), BANNER),
				egui::Sense::hover(),
			);
			let corner = BANNER_CORNERS;
			if profile.banner_key().is_some() {
				// The banner image covers its color, so the saved profile paints it as is.
				avatars.paint_banner(ui, profile, banner, corner, demo);
			} else {
				let color = profile
					.theme_colors
					.map(crate::profiles::Theme::banner)
					.or_else(|| data.color.map(rgb))
					.unwrap_or(colors.raised);
				ui.painter().rect_filled(banner, corner, color);
			}
			let avatar = egui::Rect::from_min_size(
				if design::is_rtl() {
					banner.right_bottom() + egui::vec2(-16.0 - AVATAR, -AVATAR * 0.5)
				} else {
					banner.left_bottom() + egui::vec2(16.0, -AVATAR * 0.5)
				},
				egui::Vec2::splat(AVATAR),
			);
			ui.painter()
				.circle_filled(avatar.center(), AVATAR_RING, theme.card);
			let response =
				ui.scope_builder(egui::UiBuilder::new().max_rect(avatar), |ui| {
					match data.picture {
						Picture::Pending(texture) | Picture::Saved(texture) => ui.add(
							egui::Image::new(texture)
								.fit_to_exact_size(egui::Vec2::splat(80.0))
								.corner_radius(40.0),
						),
						Picture::Removed => design::avatar(ui, &profile.user.name, 80.0),
						Picture::ServerRemote => avatars.with_avatar_animation(true, |avatars| {
							avatars.show_profile_avatar_plain(ui, profile, 80.0, demo)
						}),
						Picture::Remote => avatars.with_avatar_animation(true, |avatars| {
							avatars.show_plain(ui, &profile.user, 80.0, demo)
						}),
					}
				});
			if clickable {
				let hit = ui.interact(
					avatar,
					ui.scope_id().with("change-avatar"),
					egui::Sense::click(),
				);
				let hit = hit.on_hover_text(crate::i18n::translate(
					"profile-edit-preview-change-profile-picture",
				));
				if hit.hovered() || hit.has_focus() {
					ui.painter().circle_filled(
						avatar.center(),
						40.0,
						egui::Color32::from_black_alpha(120),
					);
					icons::paint(
						ui.painter(),
						icons::Icon::Pencil,
						egui::Rect::from_center_size(avatar.center(), egui::Vec2::splat(22.0)),
						egui::Color32::WHITE,
					);
				}
				if hit.clicked() {
					action = Some(AvatarAction::Pick);
				}
			}
			drop(response);
			ui.add_space((avatar.bottom() + 12.0 - ui.cursor().top()).max(0.0));
			egui::Frame::new()
				.inner_margin(egui::Margin {
					left: 12,
					right: 12,
					top: 0,
					bottom: 12,
				})
				.show(ui, |ui| {
					egui::Frame::new()
						.fill(theme.panel)
						.corner_radius(8)
						.inner_margin(12)
						.show(ui, |ui| {
							ui.set_width(ui.available_width());
							ui.set_min_height(PANEL_MIN_HEIGHT);
							ui.spacing_mut().item_spacing.y = 4.0;
							ui.add(
								egui::Label::new(
									design::semibold(ui, data.name, 20.0).color(theme.text),
								)
								.wrap(),
							);
							ui.label(
								egui::RichText::new(&profile.username)
									.size(13.0)
									.color(theme.text),
							);
							if !data.pronouns.is_empty() {
								ui.label(
									egui::RichText::new(data.pronouns)
										.size(12.0)
										.color(theme.muted),
								);
							}
							if !data.bio.is_empty() {
								ui.add_space(8.0);
								ui.separator();
								ui.add_space(8.0);
								ui.label(design::eyebrow(
									ui,
									crate::i18n::translate("profile-edit-preview-about-me"),
									theme.text,
								));
								let mut mentions = crate::profiles::ProfileSession::default();
								crate::markdown::Formatted::parse(data.bio).show_with_images(
									ui,
									opening,
									&mut None,
									&[],
									None,
									&mut mentions,
									(avatars, demo, guilds),
									crate::design::MessageCardSurface::Opaque,
								);
							}
						});
				});
		}
		let rect = ui.min_rect();
		ui.painter().set(background, theme.background(rect));
	});
	action
}

#[cfg(test)]
mod tests {
	use super::*;
	fn assert_preview_after_form(labels: &[(String, egui::Rect)], form_key: &str) {
		let title = crate::i18n::translate("profile-edit-preview-preview").to_uppercase();
		let mut previews = labels.iter().filter(|(text, _)| *text == title);
		let (_, preview) = previews.next().expect("wide profile preview");
		assert!(previews.next().is_none());
		let form_label = crate::i18n::translate(form_key).to_uppercase();
		let (_, form) = labels.iter().find(|(text, _)| *text == form_label).unwrap();
		assert!(form.right() < preview.left());
	}

	#[test]
	fn draft_only_sends_changed_fields_and_can_clear_values() {
		let user = model::User {
			id: model::Id(1),
			name: "Synthetic".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let mut profile = crate::profiles::synthetic(&user, None);
		profile.global_name = Some("Before".into());
		profile.accent_color = Some(0x123456);
		let mut draft = Draft::from_profile(&profile);
		assert!(draft.changes(&profile) == ProfileEdit::default());
		draft.name.clear();
		draft.bio.clear();
		draft.color = None;
		let changes = draft.changes(&profile);
		assert_eq!(changes.global_name, Some(None));
		assert_eq!(changes.bio, Some(String::new()));
		assert_eq!(changes.accent_color, Some(None));
		assert_eq!(changes.pronouns, None);
		assert!(changes.valid());
		// A reload retains edited values but adopts remote changes to untouched fields.
		let before = Draft::from_profile(&profile);
		profile.pronouns = "she/her".into();
		draft.rebase(&before, &Draft::from_profile(&profile));
		assert_eq!(draft.pronouns, "she/her");
		assert!(draft.name.is_empty() && draft.bio.is_empty());
		assert_eq!(draft.changes(&profile).pronouns, None);
	}
	#[test]
	fn editor_saves_once_preserves_failed_draft_and_cancels_in_both_themes() {
		fn frame(
			ctx: &egui::Context,
			editor: &mut Editor,
			state: &mut State,
			avatars: &mut Avatars,
			width: f32,
			events: Vec<egui::Event>,
		) -> (Vec<Command>, Vec<(String, egui::Rect)>) {
			let mut commands = vec![];
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(width, 1100.0),
					)),
					events,
					..Default::default()
				},
				|ui| editor.show(ui, state, avatars, &mut commands),
			);
			output.textures_delta.clear();
			fn text(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
				match shape {
					egui::Shape::Text(text) => labels.push((
						text.galley.job.text.clone(),
						text.galley.rect.translate(text.pos.to_vec2()),
					)),
					egui::Shape::Vec(shapes) => {
						for shape in shapes {
							text(shape, labels);
						}
					}
					_ => {}
				}
			}
			let mut labels = vec![];
			for shape in output.shapes {
				text(&shape.shape, &mut labels);
			}
			(commands, labels)
		}
		for theme in [egui::ThemePreference::Dark, egui::ThemePreference::Light] {
			for width in [320.0, 720.0] {
				let ctx = egui::Context::default();
				ctx.set_theme(theme);
				let mut editor = Editor::default();
				let mut avatars = Avatars::default();
				let mut state = test_support::demo_state();
				let (commands, _) =
					frame(&ctx, &mut editor, &mut state, &mut avatars, width, vec![]);
				assert_eq!(commands.len(), 1);
				let Command::EditProfile {
					user,
					request,
					changes: None,
				} = commands.into_iter().next().unwrap()
				else {
					panic!("load expected")
				};
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::ProfileEdited {
						user,
						request,
						result: Ok(Box::new(crate::profiles::synthetic(
							state.user.as_ref().unwrap(),
							None,
						))),
					},
				});
				let (_, labels) = frame(&ctx, &mut editor, &mut state, &mut avatars, width, vec![]);
				if columns(width).is_some() {
					assert_preview_after_form(&labels, "profile-edit-form-display-name");
				}
				ctx.memory_mut(|memory| {
					memory.request_focus(egui::Id::unique("profile-display-name"))
				});
				frame(
					&ctx,
					&mut editor,
					&mut state,
					&mut avatars,
					width,
					vec![egui::Event::Text(" Edited".into())],
				);
				let draft = editor.draft.as_ref().unwrap().clone();
				assert!(draft.name.contains("Edited"));
				let (_, labels) = frame(&ctx, &mut editor, &mut state, &mut avatars, width, vec![]);
				let save = labels
					.iter()
					.find(|(text, _)| text == "Save changes")
					.unwrap()
					.1;
				assert!(save.left() >= 0.0 && save.right() <= width);
				let mut sent = vec![];
				for pressed in [true, false] {
					let pos = save.center();
					let (commands, _) = frame(
						&ctx,
						&mut editor,
						&mut state,
						&mut avatars,
						width,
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
					sent.extend(commands);
				}
				assert_eq!(sent.len(), 1);
				assert!(
					frame(&ctx, &mut editor, &mut state, &mut avatars, width, vec![])
						.0
						.is_empty()
				);
				let Command::EditProfile {
					user,
					request,
					changes: Some(changes),
				} = sent.pop().unwrap()
				else {
					panic!("save expected")
				};
				assert_eq!(changes.global_name, Some(Some(draft.name.clone())));
				state.apply(client_core::Envelope {
					generation: state.generation,
					event: client_core::Event::ProfileEdited {
						user,
						request,
						result: Err(client_core::auth::Failure::Ambiguous),
					},
				});
				let (_, labels) = frame(&ctx, &mut editor, &mut state, &mut avatars, width, vec![]);
				assert!(editor.draft.as_ref() == Some(&draft));
				assert!(!state.can_save_own_profile());
				let cancel = labels
					.iter()
					.find(|(text, _)| text == "Cancel")
					.unwrap()
					.1
					.center();
				for pressed in [true, false] {
					assert!(
						frame(
							&ctx,
							&mut editor,
							&mut state,
							&mut avatars,
							width,
							vec![
								egui::Event::PointerMoved(cancel),
								egui::Event::PointerButton {
									pos: cancel,
									button: egui::PointerButton::Primary,
									pressed,
									modifiers: egui::Modifiers::NONE
								}
							]
						)
						.0
						.is_empty()
					);
				}
				assert!(
					editor.draft.as_ref()
						== Some(&Draft::from_profile(
							state.own_profile.data.as_ref().unwrap()
						))
				);
			}
		}
	}

	#[test]
	fn server_editor_loads_selected_server_and_saves_only_server_changes() {
		fn frame(
			ctx: &egui::Context,
			editor: &mut Editor,
			state: &mut State,
			avatars: &mut Avatars,
			events: Vec<egui::Event>,
		) -> (Vec<Command>, Vec<(String, egui::Rect)>) {
			let mut commands = vec![];
			let mut output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(720.0, 1100.0),
					)),
					events,
					..Default::default()
				},
				|ui| editor.show(ui, state, avatars, &mut commands),
			);
			output.textures_delta.clear();
			fn text(shape: &egui::Shape, labels: &mut Vec<(String, egui::Rect)>) {
				match shape {
					egui::Shape::Text(text) => labels.push((
						text.galley.job.text.clone(),
						text.galley.rect.translate(text.pos.to_vec2()),
					)),
					egui::Shape::Vec(shapes) => {
						for shape in shapes {
							text(shape, labels);
						}
					}
					_ => {}
				}
			}
			let mut labels = vec![];
			for shape in output.shapes {
				text(&shape.shape, &mut labels);
			}
			(commands, labels)
		}

		let ctx = egui::Context::default();
		let mut editor = Editor::default();
		editor.open_scope(Some(Id(10)));
		let mut avatars = Avatars::default();
		let mut state = test_support::demo_state();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		let (commands, _) = frame(&ctx, &mut editor, &mut state, &mut avatars, vec![]);
		assert_eq!(commands.len(), 1);
		let Command::EditServerProfile {
			user,
			guild,
			request,
			changes: None,
		} = commands.into_iter().next().unwrap()
		else {
			panic!("server profile load expected");
		};
		assert_eq!(guild, Id(10));
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ServerProfileEdited {
				user,
				guild,
				request,
				result: Ok(Box::new(crate::profiles::synthetic(
					state.user.as_ref().unwrap(),
					Some(guild),
				))),
			},
		});
		let (_, labels) = frame(&ctx, &mut editor, &mut state, &mut avatars, vec![]);
		assert_preview_after_form(&labels, "profile-edit-server-nickname");
		ctx.memory_mut(|memory| {
			memory.request_focus(egui::Id::unique(SERVER_FIELD_IDS[0]));
		});
		frame(
			&ctx,
			&mut editor,
			&mut state,
			&mut avatars,
			vec![egui::Event::Text("Server Nick".into())],
		);
		// Dirty switch from open_scope prompts before discarding edits and isolates field undo.
		editor.open_scope(Some(Id(20)));
		assert_eq!(editor.selected_guild, Some(Id(10)));
		assert_eq!(editor.pending_guild_switch, Some(Id(20)));
		let (_, labels) = frame(&ctx, &mut editor, &mut state, &mut avatars, vec![]);
		let keep = labels
			.iter()
			.find(|(text, _)| text == "Keep editing")
			.unwrap()
			.1
			.center();
		for pressed in [true, false] {
			frame(
				&ctx,
				&mut editor,
				&mut state,
				&mut avatars,
				vec![
					egui::Event::PointerMoved(keep),
					egui::Event::PointerButton {
						pos: keep,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
		assert_eq!(editor.selected_guild, Some(Id(10)));
		assert_eq!(editor.server_draft.as_ref().unwrap().nick, "Server Nick");

		// Cancel while a picker is in flight invalidates late pick results.
		editor.choosing = true;
		editor.picking_scope = Scope::Server;
		editor.picking_guild = Some(guild);
		editor.revision = editor.revision.wrapping_add(1);
		let stale_req = (state.generation, user, editor.revision);
		let (_, labels) = frame(&ctx, &mut editor, &mut state, &mut avatars, vec![]);
		assert!(
			labels.iter().all(|(text, _)| text != "Save changes") || {
				// Save button is rendered disabled while choosing.
				let save = labels
					.iter()
					.find(|(text, _)| text == "Save changes")
					.unwrap()
					.1
					.center();
				let mut blocked = vec![];
				for pressed in [true, false] {
					let (cmds, _) = frame(
						&ctx,
						&mut editor,
						&mut state,
						&mut avatars,
						vec![
							egui::Event::PointerMoved(save),
							egui::Event::PointerButton {
								pos: save,
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
					blocked.extend(cmds);
				}
				blocked.is_empty()
			}
		);
		let cancel = labels
			.iter()
			.find(|(text, _)| text == "Cancel")
			.unwrap()
			.1
			.center();
		for pressed in [true, false] {
			frame(
				&ctx,
				&mut editor,
				&mut state,
				&mut avatars,
				vec![
					egui::Event::PointerMoved(cancel),
					egui::Event::PointerButton {
						pos: cancel,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
		}
		editor
			.accept_avatar(
				&ctx,
				stale_req,
				Ok(Some((
					"data:image/png;base64,iVBORw0KGgo=".into(),
					egui::ColorImage::filled([2, 2], egui::Color32::RED),
				))),
			)
			.unwrap();
		assert!(editor.server_draft.as_ref().unwrap().avatar.is_none());

		// Narrow preview retains the confirmed saved texture when hash matches, and uses fresh main fallback.
		let mut saved_profile =
			crate::profiles::synthetic(state.user.as_ref().unwrap(), Some(guild));
		saved_profile.guild.as_mut().unwrap().avatar =
			Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into());
		saved_profile.guild.as_mut().unwrap().pronouns.clear();
		saved_profile.user.cosmetics = Some(Box::new(model::Cosmetics {
			name_style: Some(model::NameStyle {
				font: 7,
				effect: model::NameEffect::from_id(1),
				colors: vec![0x112233],
			}),
			..Default::default()
		}));
		let mut main_profile = crate::profiles::synthetic(state.user.as_ref().unwrap(), None);
		main_profile.pronouns = "ze/hir".into();
		main_profile.user.cosmetics = Some(Box::new(model::Cosmetics {
			name_style: Some(model::NameStyle {
				font: 1,
				effect: model::NameEffect::from_id(1),
				colors: vec![0x445566],
			}),
			..Default::default()
		}));
		state.own_profile.data = Some(main_profile);
		let tex = ctx.load_texture(
			"saved-server-test",
			egui::ColorImage::filled([2, 2], egui::Color32::GREEN),
			egui::TextureOptions::LINEAR,
		);
		let saved_binding = (Some("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()), tex);
		let pic = select_preview_picture(
			&None,
			None,
			Some(&saved_binding),
			saved_profile.guild.as_ref().unwrap().avatar.as_ref(),
			true,
		);
		assert!(matches!(pic, Picture::Saved(_)));
		let merged = server_preview_profile(&saved_profile, state.own_profile.data.as_ref());
		assert_eq!(
			merged
				.user
				.cosmetics
				.as_ref()
				.and_then(|c| c.name_style.as_ref())
				.map(|s| s.font),
			Some(7)
		);
		let data = PreviewData::server(editor.server_draft.as_ref().unwrap(), &merged, pic);
		assert_eq!(data.pronouns, "ze/hir");

		// Restore edited nick and verify save still targets guild 10.
		ctx.memory_mut(|memory| {
			memory.request_focus(egui::Id::unique(SERVER_FIELD_IDS[0]));
		});
		frame(
			&ctx,
			&mut editor,
			&mut state,
			&mut avatars,
			vec![egui::Event::Text("Server Nick".into())],
		);
		let (_, labels) = frame(&ctx, &mut editor, &mut state, &mut avatars, vec![]);
		let save = labels
			.iter()
			.find(|(text, _)| text == "Save changes")
			.unwrap()
			.1
			.center();
		let mut sent = vec![];
		for pressed in [true, false] {
			let (commands, _) = frame(
				&ctx,
				&mut editor,
				&mut state,
				&mut avatars,
				vec![
					egui::Event::PointerMoved(save),
					egui::Event::PointerButton {
						pos: save,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					},
				],
			);
			sent.extend(commands);
		}
		assert_eq!(sent.len(), 1);
		let Command::EditServerProfile {
			guild: saved_guild,
			changes: Some(changes),
			..
		} = sent.pop().unwrap()
		else {
			panic!("server profile save expected");
		};
		assert_eq!(saved_guild, Id(10));
		assert_eq!(changes.nick, Some(Some("Server Nick".into())));
	}
}
