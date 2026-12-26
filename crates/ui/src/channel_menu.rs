//! Guild channel actions share one context menu and a session-scoped editor.
use crate::shortcuts::ShortcutView;
use crate::{
	design, dialog,
	icons::Icon,
	menu::{self, Item},
	user_menu,
};
use client_core::{
	Command, State,
	channel_actions::{Action, CreateKind, Edit, Mute, VoiceEdit},
};
use model::{Channel, Id, Shortcut};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
	Edit,
	Duplicate,
	Create,
	CreateCategory,
	Delete,
}

enum Intent {
	Read,
	Dialog(Kind),
	Write(Action),
	/// Add the channel or category to the opt-in channel list, or remove it.
	List(bool),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Page {
	Overview,
	Permissions,
	Invites,
	Integrations,
}

struct Dialog {
	channel: Id,
	guild: Id,
	kind: Kind,
	create_kind: CreateKind,
	draft: Edit,
	before: Edit,
	loaded: bool,
	submitted: bool,
	page: Page,
	integrations: crate::server_integrations::IntegrationsUi,
	invites: crate::server_invites::InvitesUi,
	/// A page that uses the shared server administration state was opened.
	admin_opened: bool,
	discard: bool,
	permissions: crate::channel_permissions::PermissionsUi,
	forum: crate::forum_settings::ForumSettingsUi,
}

#[derive(Default)]
pub(super) struct ChannelMenu {
	posts: crate::post_menu::PostMenu,
	pub invite_requested: Option<(Id, Id)>,
	/// Browse Channels was chosen for this server.
	pub browse_requested: Option<Id>,
	list_requested: Option<(Id, client_core::channel_list::Change)>,
	pub shortcut_requested: Option<crate::shortcuts::Intent>,
	requested: Option<(Id, Intent)>,
	dialog: Option<Dialog>,
	feedback: Option<Id>,
	failure: Option<Id>,
	preference_error: bool,
	generation: u64,
}

impl ChannelMenu {
	pub fn is_open(&self) -> bool {
		self.dialog.is_some()
	}

	/// Closes an open dialog the way its guild becoming inactive does: an open
	/// integrations page hands the admin state back. A layout that replaces the channel
	/// panes calls this, so a dialog it cannot draw does not stay open behind them.
	pub fn close_dialog(&mut self, state: &mut State) {
		let Some(dialog) = self.dialog.take() else {
			return;
		};
		state.channel_actions.member_lookup = Default::default();
		if dialog.admin_opened {
			state.close_server_admin();
		}
	}

	/// Fixture-only: open the settings dialog for `channel`, as its context menu would.
	#[cfg(any(test, feature = "demo"))]
	pub fn preview_settings(&mut self, channel: Id, generation: u64) {
		self.generation = generation;
		self.requested = Some((channel, Intent::Dialog(Kind::Edit)));
	}

	/// Fixture-only: open the same creation dialog used by the channel menu.
	#[cfg(feature = "demo")]
	pub fn preview_creation(&mut self, channel: Id, generation: u64) {
		debug_assert_eq!(CreateKind::Announcement.wire_kind(), 5);
		self.generation = generation;
		self.requested = Some((channel, Intent::Dialog(Kind::Create)));
	}

	/// Shows the shared "full" feedback so DM, group and guild pins report capacity alike.
	pub fn report_capacity(&mut self, generation: u64) {
		self.preference_error = true;
		self.generation = generation;
	}

	/// A thread's or post's menu as a dropdown of `button`, with `lead`'s rows on top.
	pub fn thread_dropdown(
		&mut self,
		button: &egui::Response,
		state: &State,
		thread: &Channel,
		view: ShortcutView<'_>,
		lead: impl FnOnce(&mut egui::Ui),
	) {
		self.posts.dropdown(button, state, thread, view, lead);
		if let Some(intent) = self.posts.shortcut_requested.take() {
			self.shortcut_requested = Some(intent);
		}
		self.generation = state.generation;
	}

	/// Reads a post's own settings for the bar under its first message.
	pub fn load_post(&mut self, post: Id) {
		self.posts.load(post);
	}

	pub fn follow_post(&mut self, post: Id, follow: bool) {
		self.posts.follow(post, follow);
	}

	/// Shows a channel row's context menu, including plugin channel actions, and records the
	/// chosen channel intent.
	pub fn context(
		&mut self,
		response: &egui::Response,
		state: &State,
		channel: &Channel,
		view: ShortcutView<'_>,
	) {
		let Some(guild) = channel.guild else { return };
		// Forum posts and text-channel threads both use the thread menu (close, rename, delete).
		if matches!(channel.kind, 10..=12) && state.is_thread_channel(channel.id) {
			self.posts.context(response, state, channel, view);
			if let Some(intent) = self.posts.shortcut_requested.take() {
				self.shortcut_requested = Some(intent);
			}
			self.generation = state.generation;
			return;
		}
		user_menu::popup(
			response,
			response.id.with(("channel-menu", state.generation)),
		)
		.show(|ui| {
			menu::scroll(ui, |ui| {
				if let Some(intent) = self.items(ui, state, guild, channel, view) {
					self.requested = Some((channel.id, intent));
					self.generation = state.generation;
					ui.close();
				}
			});
		});
	}

	fn items(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		guild: Id,
		channel: &Channel,
		view: ShortcutView<'_>,
	) -> Option<Intent> {
		let available = (state.demo || state.gateway_connected)
			&& !state.channel_action_pending()
			&& state.can_view(channel.id);
		let category = channel.kind == 4;
		let mut intent = None;
		let target = extensions::MenuTarget::Channel {
			channel_id: channel.id.to_string(),
			guild_id: Some(guild.to_string()),
		};
		crate::extensions_ui::context_menu_items(ui, target.clone());
		if Item::key("channel-menu-context-mark-as-read")
			.enabled(state.can_mark_channel_read(channel.id))
			.pick(ui)
		{
			intent = Some(Intent::Read);
		}
		menu::separator(ui);
		if !category
			&& favorite_row(view.contains(Shortcut::Favorite, channel.id))
				.enabled(view.available())
				.pick(ui)
		{
			self.shortcut_requested = Some(view.toggle(Shortcut::Favorite, channel.id));
			self.generation = state.generation;
		}
		menu::separator(ui);
		if state.can_create_server_invite(guild, channel.id)
			&& Item::key("channel-menu-context-invite-to-channel")
				.enabled(
					available && !state.server_invite_pending() && !state.server_action_pending(),
				)
				.pick(ui)
		{
			self.invite_requested = Some((guild, channel.id));
			self.generation = state.generation;
		}
		if state.channel_list_opt_in(guild).is_some() {
			let followed = state.channel_followed(channel);
			if Item::key(if followed {
				"channel-menu-context-remove-from-channel-list"
			} else {
				"channel-menu-context-add-to-channel-list"
			})
			.enabled(state.can_change_channel_list(guild) && state.can_view(channel.id))
			.pick(ui)
			{
				intent = Some(Intent::List(!followed));
			}
		}
		if !category && Item::key("channel-menu-context-copy-link").pick(ui) {
			ui.ctx().copy_text(format!(
				"https://discord.com/channels/{guild}/{}",
				channel.id
			));
		}
		menu::separator(ui);
		if state.guild_channel_muted(channel.id) == Some(true) {
			if Item::key("channel-menu-context-unmute-channel")
				.enabled(available)
				.pick(ui)
			{
				intent = Some(Intent::Write(Action::Mute(Mute::Unmute)));
			}
		} else {
			Item::key("channel-menu-context-mute-channel")
				.enabled(available)
				.submenu(ui, |ui| {
					if let Some(mute) = mute_items(ui) {
						intent = Some(Intent::Write(Action::Mute(mute)));
					}
				});
		}
		let level = state.channel_notification_level(channel.id);
		// Discord lists the inherited default first.
		const LEVELS: [(u8, &str); 4] = [
			(3, "channel-menu-report-capacity-use-server-default"),
			(0, "channel-menu-report-capacity-all-messages"),
			(1, "channel-menu-report-capacity-only-mentions"),
			(2, "channel-menu-report-capacity-nothing"),
		];
		let current = LEVELS
			.iter()
			.find(|(value, _)| level == Some(*value))
			.map(|(_, label)| crate::i18n::translate(label));
		Item::key("channel-menu-context-notification-settings")
			.subtext(current)
			.enabled(available)
			.submenu(ui, |ui| {
				for (value, label) in LEVELS {
					if Item::key(label).radio(level == Some(value)).pick(ui) {
						intent = Some(Intent::Write(Action::Notifications(value)));
					}
				}
			});
		menu::separator(ui);
		if !category
			&& state.can_manage_channel(channel.id)
			&& let Some(action) = move_menu(ui, state, guild, channel, available)
		{
			intent = Some(Intent::Write(action));
		}
		menu::separator(ui);
		if state.can_open_channel_settings(channel.id)
			&& Item::key(if category {
				"channel-menu-context-edit-category"
			} else {
				"channel-menu-context-edit-channel"
			})
			.enabled(available)
			.pick(ui)
		{
			intent = Some(Intent::Dialog(Kind::Edit));
		}
		if state.can_manage_channel(channel.id) {
			let rows = if category {
				[
					(
						"channel-menu-report-capacity-duplicate-category",
						Kind::Duplicate,
					),
					("channel-menu-report-capacity-create-channel", Kind::Create),
					("channel-menu-report-capacity-delete-category", Kind::Delete),
				]
			} else {
				[
					(
						"channel-menu-report-capacity-duplicate-channel",
						Kind::Duplicate,
					),
					("channel-menu-report-capacity-create-channel", Kind::Create),
					("channel-menu-report-capacity-delete-channel", Kind::Delete),
				]
			};
			for (label, kind) in rows {
				let row = Item::key(label).enabled(available);
				let row = if kind == Kind::Delete {
					row.danger()
				} else {
					row
				};
				if row.pick(ui) {
					intent = Some(Intent::Dialog(kind));
				}
			}
		}
		// Plugin entries placed last sit above the ID, as View Raw does in Discord.
		crate::extensions_ui::context_menu_bottom(ui, &[target]);
		menu::separator(ui);
		user_menu::copy_id_item(ui, "channel-menu-context-copy-channel-id", channel.id);
		intent
	}

	/// Opens the creation dialog beside `anchor`, for a channel or a category.
	pub fn create(&mut self, anchor: Id, category: bool, generation: u64) {
		self.requested = Some((
			anchor,
			Intent::Dialog(if category {
				Kind::CreateCategory
			} else {
				Kind::Create
			}),
		));
		self.generation = generation;
	}

	/// Shows the context menu for the empty channel-list area of a server, including plugin
	/// server actions.
	pub fn sidebar_context(
		&mut self,
		response: &egui::Response,
		state: &State,
		guild: Id,
		hide_muted: &mut bool,
	) {
		user_menu::popup(
			response,
			response.id.with(("server-channel-area", state.generation)),
		)
		.show(|ui| {
			menu::scroll(ui, |ui| {
				crate::extensions_ui::context_menu_items(
					ui,
					extensions::MenuTarget::Server {
						guild_id: guild.to_string(),
					},
				);
				if Item::key("channel-menu-sidebar-context-hide-muted-channels")
					.checked(*hide_muted)
					.pick(ui)
				{
					*hide_muted = !*hide_muted;
				}
				if let Some(opt_in) = state.channel_list_opt_in(guild) {
					if Item::key("channel-browser-show-all-channels")
						.checked(!opt_in)
						.enabled(state.can_change_channel_list(guild))
						.pick(ui)
					{
						self.list_requested =
							Some((guild, client_core::channel_list::Change::ShowAll(opt_in)));
						self.generation = state.generation;
					}
					if Item::key("channel-browser-title").pick(ui) {
						self.browse_requested = Some(guild);
						self.generation = state.generation;
					}
				}
				menu::separator(ui);
				let available =
					(state.demo || state.gateway_connected) && !state.channel_action_pending();
				let anchor = state.channels.iter().find(|channel| {
					channel.guild == Some(guild) && state.can_manage_channel(channel.id)
				});
				if let Some(anchor) = anchor {
					for (label, category) in [
						("channel-menu-context-create-channel", false),
						("channel-menu-context-create-category", true),
					] {
						if Item::key(label).enabled(available).pick(ui) {
							self.create(anchor.id, category, state.generation);
						}
					}
				}
				if let Some(channel) = state
					.invite_channel(guild)
					.filter(|channel| state.can_create_server_invite(guild, *channel))
					&& Item::key("channel-menu-sidebar-context-invite-to-server")
						.enabled(
							available
								&& !state.server_invite_pending()
								&& !state.server_action_pending(),
						)
						.pick(ui)
				{
					self.invite_requested = Some((guild, channel));
					self.generation = state.generation;
				}
				crate::extensions_ui::context_menu_bottom(
					ui,
					&[extensions::MenuTarget::Server {
						guild_id: guild.to_string(),
					}],
				);
			});
		});
	}

	/// Render channel context menu modals, dialogs, and submission handlers.
	pub fn show(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		active: Option<Id>,
		avatars: &mut crate::avatars::Avatars,
		commands: &mut Vec<Command>,
	) {
		if self.generation != state.generation {
			*self = Self::default();
			return;
		}
		self.posts.show(ctx, state, active, commands);
		if let Some((guild, change)) = self.list_requested.take()
			&& Some(guild) == active
			&& let Some(command) = state.change_channel_list(guild, change)
		{
			commands.push(command);
		}
		if let Some((id, intent)) = self.requested.take()
			&& let Some(channel) = state.channel(id)
			&& let Some(guild) = channel.guild.filter(|g| Some(*g) == active)
		{
			match intent {
				Intent::Read => {
					if let Some(command) = state.prepare_mark_channel_read(id) {
						commands.push(command);
					}
				}
				Intent::List(listed) => {
					if let Some(command) = state.change_channel_list(
						guild,
						client_core::channel_list::Change::List {
							channel: id,
							listed,
						},
					) {
						commands.push(command);
					}
				}
				Intent::Write(action) => {
					let on_fail = matches!(action, Action::Mute(_) | Action::Notifications(_));
					if let Some(command) = state.request_channel_action(id, action) {
						commands.push(command);
						if on_fail {
							self.failure = Some(id);
						} else {
							self.feedback = Some(id);
						}
					} else {
						self.feedback = Some(id);
					}
				}
				Intent::Dialog(kind) => {
					self.dialog = Some(Dialog {
						channel: id,
						guild,
						kind,
						create_kind: CreateKind::Text,
						draft: Edit {
							name: if matches!(kind, Kind::Create | Kind::CreateCategory) {
								String::new()
							} else {
								channel.name.chars().take(100).collect()
							},
							topic: String::new(),
							slowmode: 0,
							nsfw: false,
							overwrites: vec![],
							forum: None,
							voice: None,
							hide_after: 0,
						},
						loaded: kind != Kind::Edit,
						before: Edit::default(),
						submitted: false,
						page: Page::Overview,
						integrations: crate::server_integrations::IntegrationsUi::for_channel(id),
						invites: crate::server_invites::InvitesUi::for_channel(id),
						admin_opened: false,
						discard: false,
						permissions: Default::default(),
						forum: Default::default(),
					});
					state.clear_channel_action_result(id);
					if kind == Kind::Edit
						&& let Some(command) = state.request_channel_action(id, Action::Load)
					{
						commands.push(command);
					}
				}
			}
		}
		if let Some(id) = self.failure.take() {
			if state.channel_action_pending() {
				self.failure = Some(id);
			} else if !state.channel_action_succeeded(id)
				&& state.channel_action_status(id).is_some()
			{
				self.feedback = Some(id);
			}
		}
		self.show_feedback(ctx, state, active);
		let Some(dialog) = &mut self.dialog else {
			return;
		};
		// Saved settings stay open, as in Discord: the saved values become the new baseline.
		if dialog.kind == Kind::Edit && dialog.submitted {
			if state.channel_action_succeeded(dialog.channel) {
				dialog.submitted = false;
				state.clear_channel_action_result(dialog.channel);
				if let Some(details) = state.channel_details(dialog.channel) {
					dialog.before = details.clone();
				} else if let Some(command) =
					state.request_channel_action(dialog.channel, Action::Load)
				{
					// The service echo retired the cached snapshot; fetch the saved one again.
					commands.push(command);
					dialog.loaded = false;
				} else {
					dialog.before.clone_from(&dialog.draft);
				}
			} else if !state.channel_action_pending() {
				dialog.submitted = false;
			}
		}
		if active != Some(dialog.guild)
			|| state.channel(dialog.channel).is_none()
			|| (dialog.submitted && state.channel_action_succeeded(dialog.channel))
		{
			if dialog.admin_opened {
				state.close_server_admin();
			}
			state.channel_actions.member_lookup = Default::default();
			self.dialog = None;
			return;
		}
		dialog.integrations.sync(state, dialog.guild);
		dialog.invites.sync(state, dialog.guild);
		if matches!(dialog.page, Page::Integrations | Page::Invites) {
			if !dialog.admin_opened {
				state.close_server_admin();
				dialog.admin_opened = true;
			}
			commands.extend(if dialog.page == Page::Invites {
				dialog.invites.load(state, dialog.guild)
			} else {
				dialog.integrations.load(state, dialog.guild)
			});
		}
		let pending = state.channel_action_pending();
		if !dialog.loaded
			&& !pending
			&& state.channel_action_status(dialog.channel).is_none()
			&& let Some(details) = state.channel_details(dialog.channel)
		{
			dialog.permissions = Default::default();
			dialog.draft = details.clone();
			dialog.before = details.clone();
			dialog.loaded = true;
		}
		let pending_now = pending;
		let allowed = if dialog.kind == Kind::Edit {
			state.can_open_channel_settings(dialog.channel)
		} else {
			state.can_manage_channel(dialog.channel)
		};
		let category = state.channel(dialog.channel).is_some_and(|c| c.kind == 4);
		let current = dialog.kind != Kind::Edit || state.channel_details(dialog.channel).is_some();
		let (title, subtitle) = match dialog.kind {
			Kind::Edit => (
				if category {
					"channel-menu-dialog-category-settings"
				} else {
					"channel-menu-dialog-channel-settings"
				},
				"channel-menu-dialog-settings-subtitle",
			),
			Kind::Duplicate => (
				if category {
					"channel-menu-report-capacity-duplicate-category"
				} else {
					"channel-menu-report-capacity-duplicate-channel"
				},
				"channel-menu-dialog-duplicate-subtitle",
			),
			Kind::Create => (
				"channel-menu-report-capacity-create-channel",
				"channel-menu-dialog-create-channel-subtitle",
			),
			Kind::CreateCategory => (
				"channel-menu-context-create-category",
				"channel-menu-dialog-create-category-subtitle",
			),
			Kind::Delete => (
				if category {
					"channel-menu-dialog-delete-category-title"
				} else {
					"dialog-module-delete-channel"
				},
				if category {
					"channel-menu-dialog-delete-category-subtitle"
				} else {
					"channel-menu-dialog-delete-channel-subtitle"
				},
			),
		};
		let (close, delete_requested) = if dialog.kind == Kind::Edit {
			dialog.settings(
				ctx,
				state,
				avatars,
				commands,
				(allowed, pending_now, current),
				self.generation,
			)
		} else {
			let mut close = false;
			let mut builder = dialog::Dialog::new(("channel-dialog", self.generation), title)
				.subtitle(subtitle)
				.width(if dialog.kind == Kind::Create {
					480.0
				} else {
					420.0
				});
			if dialog.kind == Kind::Delete {
				builder = builder.danger();
			}
			let response = builder.show(ctx, |d| {
				d.scroll(220.0, |ui| {
					ui.spacing_mut().item_spacing.y = 10.0;
					let gate = (allowed, pending_now, current);
					dialog.guarded(ui, state, commands, gate, |dialog, ui, state, _| {
						if dialog.kind == Kind::Delete {
							let colors = design::palette(ui);
							let key = if category {
								"channel-menu-delete-category-confirm"
							} else {
								"channel-menu-delete-channel-confirm"
							};
							ui.add(
								egui::Label::new(
									egui::RichText::new(crate::i18n::translate_args(
										key,
										&[("name", &dialog.draft.name)],
									))
									.size(14.0)
									.color(colors.text),
								)
								.wrap(),
							);
						} else if let Some(channel) = state.channel(dialog.channel) {
							ui.add_enabled_ui(allowed && !pending_now, |ui| {
								dialog.overview(ui, channel, 0)
							});
							if dialog.kind == Kind::Create {
								let parent = if channel.kind == 4 {
									Some(channel)
								} else {
									channel.parent_id.and_then(|id| state.channel(id))
								};
								if let Some(parent) = parent {
									dialog::hint(
										ui,
										&crate::i18n::translate_args(
											"channel-menu-dialog-in-category",
											&[("category", &parent.name)],
										),
									);
								} else if channel.parent_id.is_some() {
									dialog::hint(
										ui,
										"channel-menu-show-in-this-channels-category-inherits-category-permissions",
									);
								} else {
									dialog::hint(
										ui,
										"channel-menu-show-at-the-top-of-this-server-uses-server-permissions",
									);
								}
							}
						}
					});
				});
				d.footer(|ui| {
					let valid = dialog.kind == Kind::Delete
						|| if dialog.kind == Kind::Edit {
							dialog.draft.valid()
						} else {
							client_core::channel_actions::valid_name(&dialog.draft.name)
						};
					let label = if pending_now {
						"theme-editor-toolbar-working"
					} else {
						match dialog.kind {
							Kind::Edit => "design-save-bar-save-changes",
							Kind::Duplicate => {
								if category {
									"channel-menu-report-capacity-duplicate-category"
								} else {
									"channel-menu-report-capacity-duplicate-channel"
								}
							}
							Kind::Create => "channel-menu-report-capacity-create-channel",
							Kind::CreateCategory => "channel-menu-context-create-category",
							Kind::Delete => {
								if category {
									"channel-menu-report-capacity-delete-category"
								} else {
									"channel-menu-report-capacity-delete-channel"
								}
							}
						}
					};
					let kind = if dialog.kind == Kind::Delete {
						dialog::Action::Danger
					} else {
						dialog::Action::Primary
					};
					if dialog.page != Page::Integrations {
						ui.add_enabled_ui(
							allowed
								&& dialog.loaded
								&& current
								&& valid
								&& !pending_now
								&& !dialog.integrations.has_changes()
								&& !(dialog.admin_opened && state.server_admin.saving)
								&& (dialog.kind != Kind::Edit || dialog.draft != dialog.before)
								&& (state.demo || state.gateway_connected),
							|ui| {
								if dialog::action(ui, label, kind).clicked() {
									let action = match dialog.kind {
										Kind::Edit => Action::Edit {
											before: dialog.before.clone(),
											after: dialog.draft.clone(),
										},
										Kind::Duplicate => Action::Duplicate {
											name: dialog.draft.name.clone(),
										},
										Kind::Create => Action::Create {
											name: dialog.draft.name.clone(),
											kind: dialog.create_kind,
										},
										Kind::CreateCategory => Action::CreateCategory {
											name: dialog.draft.name.clone(),
										},
										Kind::Delete => Action::Delete,
									};
									if let Some(command) =
										state.request_channel_action(dialog.channel, action)
									{
										commands.push(command);
										dialog.submitted = true;
									}
								}
							},
						);
					}
					close |= dialog::action(
						ui,
						if pending_now {
							"channel-menu-show-close"
						} else {
							"channel-menu-show-cancel"
						},
						dialog::Action::Neutral,
					)
					.clicked();
					// Status lives at the start of the footer, the way Discord's save bar reads.
					if state.demo {
						ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
							let colors = design::palette(ui);
							ui.add(
								egui::Label::new(
									egui::RichText::new(crate::i18n::translate(
										"channel-menu-show-offline-preview-no-server-changes",
									))
									.size(12.0)
									.color(colors.muted),
								)
								.truncate(),
							);
						});
					}
				});
			});
			(close || response.close, false)
		};
		let overlay_was_open = dialog.integrations.overlay_open() || dialog.invites.overlay_open();
		dialog
			.invites
			.overlays(ctx, state, dialog.guild, avatars, commands);
		dialog
			.integrations
			.overlays(ctx, state, dialog.guild, commands);
		let mut dismiss = close && !overlay_was_open;
		let unsaved_settings = dialog.kind == Kind::Edit
			&& dialog.loaded
			&& !dialog.submitted
			&& dialog.draft != dialog.before;
		if dismiss
			&& (unsaved_settings
				|| dialog.integrations.has_changes()
				|| state.server_admin.saving && dialog.admin_opened)
		{
			dialog.discard = true;
			dismiss = false;
		}
		if dialog.discard {
			match dialog::Confirm::new(
				"discard-channel-settings",
				"channel-menu-discard-title",
				"channel-menu-discard-message",
			)
			.danger()
			.confirm_label("channel-menu-discard-confirm")
			.cancel_label("channel-menu-discard-keep")
			.enabled(!state.server_admin.saving)
			.show(ctx)
			{
				Some(dialog::Choice::Confirmed) => dismiss = true,
				Some(dialog::Choice::Cancelled) => dialog.discard = false,
				None => {}
			}
		}
		if delete_requested {
			self.requested = Some((dialog.channel, Intent::Dialog(Kind::Delete)));
			if dialog.admin_opened {
				state.close_server_admin();
			}
			state.channel_actions.member_lookup = Default::default();
			self.dialog = None;
		} else if dismiss {
			if dialog.admin_opened {
				state.close_server_admin();
			}
			if pending {
				self.feedback = Some(dialog.channel);
			}
			state.channel_actions.member_lookup = Default::default();
			self.dialog = None;
		}
	}

	fn show_feedback(&mut self, ctx: &egui::Context, state: &State, active: Option<Id>) {
		if self.feedback.is_some_and(|id| {
			state.channel_action_succeeded(id)
				|| state.channel(id).is_none_or(|c| c.guild != active)
		}) {
			self.feedback = None;
		}
		if self.feedback.is_none() && !self.preference_error {
			return;
		}
		let mut message = String::new();
		if self.preference_error {
			message.push_str(&crate::i18n::translate("channel-menu-preferences-full"));
		}
		if let Some(id) = self.feedback {
			if !message.is_empty() {
				message.push_str("\n\n");
			}
			message.push_str(&if state.channel_action_pending() {
				crate::i18n::translate("channel-menu-updating-settings")
			} else {
				state.channel_action_status(id).map_or_else(
					|| crate::i18n::translate("channel-menu-action-not-started"),
					crate::i18n::translate_if_key,
				)
			});
		}
		let dismissed = dialog::Dialog::new(
			"channel-feedback",
			crate::i18n::translate("channel-menu-show-feedback-channel-action"),
		)
		.width(380.0)
		.show(ctx, |d| {
			let mut dismissed = false;
			d.content(|ui| dialog::notice(ui, dialog::Level::Warning, &message));
			d.footer(|ui| {
				dismissed = dialog::action(
					ui,
					"channel-menu-show-feedback-dismiss",
					dialog::Action::Primary,
				)
				.clicked();
			});
			dismissed
		});
		if dismissed.inner || dismissed.close {
			self.feedback = None;
			self.preference_error = false;
		}
	}
}

impl Dialog {
	fn overview(&mut self, ui: &mut egui::Ui, channel: &Channel, boost_level: u8) {
		if self.kind == Kind::Create {
			dialog::label(ui, "channel-menu-overview-channel-type");
			design::card(ui, |ui| {
				ui.spacing_mut().item_spacing.y = 2.0;
				for (kind, label, description) in [
					(
						CreateKind::Text,
						"channel-menu-create-text",
						"channel-menu-create-text-detail",
					),
					(
						CreateKind::Voice,
						"keybinds-section-voice",
						"channel-menu-create-voice-detail",
					),
					(
						CreateKind::Announcement,
						"channel-menu-create-announcement",
						"channel-menu-create-announcement-detail",
					),
					(
						CreateKind::Forum,
						"channel-pill-forum",
						"channel-menu-create-forum-detail",
					),
				] {
					if design::radio_row(ui, self.create_kind == kind, label, Some(description))
						.clicked()
					{
						self.create_kind = kind;
					}
				}
			});
			ui.add_space(6.0);
		}
		let label = dialog::label(
			ui,
			if self.kind == Kind::CreateCategory || (channel.kind == 4 && self.kind != Kind::Create)
			{
				"channel-menu-overview-category-name"
			} else {
				"channel-menu-overview-channel-name"
			},
		);
		let name = dialog::input(
			ui,
			egui::TextEdit::singleline(&mut self.draft.name)
				.hint_text(crate::i18n::translate_if_key(
					&(if self.kind == Kind::CreateCategory {
						crate::i18n::translate("channel-menu-overview-new-category")
					} else {
						crate::i18n::translate("channel-menu-overview-new-channel")
					}),
				))
				.char_limit(100),
		)
		.labelled_by(label.id);
		if name.changed() {
			self.draft.name.shrink_to_fit();
		}
		if self.kind == Kind::Edit && matches!(channel.kind, 0 | 5) {
			ui.add_space(14.0);
			let label = dialog::label(ui, "channel-menu-overview-topic");
			let topic = dialog::input(
				ui,
				egui::TextEdit::multiline(&mut self.draft.topic)
					.hint_text(crate::i18n::translate(
						"channel-menu-overview-let-everyone-know-how-to-use-this-channel",
					))
					.char_limit(1024)
					.desired_rows(TOPIC_ROWS),
			)
			.labelled_by(label.id);
			if topic.changed() {
				self.draft.topic.shrink_to_fit();
			}
			ui.add_space(14.0);
			dialog::label(ui, "channel-menu-overview-slowmode");
			crate::forum_settings::slowmode(ui, "slowmode", &mut self.draft.slowmode);
			dialog::hint(
				ui,
				"channel-menu-overview-members-will-be-restricted-to-one-message-in-this-interval",
			);
			ui.add_space(6.0);
			design::switch(
				ui,
				"channel-menu-overview-age-restricted-channel",
				Some("channel-menu-overview-members-must-confirm-they-are-of-age-before-viewing"),
				&mut self.draft.nsfw,
			);
			if self.draft.hide_after != 0 {
				let mut minutes = u32::from(self.draft.hide_after);
				ui.add_space(14.0);
				dialog::label(ui, "forum-settings-show-hide-after-inactivity");
				crate::forum_settings::hide_after(ui, "thread-hide-after", &mut minutes);
				self.draft.hide_after = minutes as u16;
				dialog::hint(ui, "channel-menu-overview-hide-after-detail");
			}
		}
		if self.kind == Kind::Edit
			&& let Some(voice) = self.draft.voice.as_deref_mut()
		{
			voice_settings(ui, channel.kind == 13, boost_level, voice);
		}
	}
	/// Sidebar of settings pages, or inline tabs when `compact`. `heading` is the category the
	/// channel sits in, `access` the pages this user can open besides the first two. Returns
	/// whether the destructive "Delete Channel" entry was clicked.
	fn navigation(
		&mut self,
		ui: &mut egui::Ui,
		channel: &Channel,
		heading: Option<&str>,
		can_delete: bool,
		(invites, integrations): (bool, bool),
		compact: bool,
	) -> bool {
		let pages: Vec<(Page, &str, Icon)> = [
			(Page::Overview, "channel-menu-editor-overview", Icon::Info),
			(
				Page::Permissions,
				"server-roles-editor-permissions",
				Icon::Lock,
			),
			(
				Page::Invites,
				"server-settings-page-invites",
				Icon::AddPeople,
			),
			(
				Page::Integrations,
				"server-settings-page-integrations",
				Icon::Puzzle,
			),
		]
		.into_iter()
		.filter(|(page, ..)| match page {
			Page::Invites => invites,
			Page::Integrations => integrations,
			Page::Overview | Page::Permissions => true,
		})
		.collect();
		if compact {
			let labels: Vec<&str> = pages.iter().map(|(_, label, _)| *label).collect();
			let selected = pages
				.iter()
				.position(|(page, ..)| *page == self.page)
				.unwrap_or(usize::MAX);
			if let Some(index) = design::segmented(ui, &labels, selected) {
				self.page = pages[index].0;
			}
		} else {
			let colors = design::palette(ui);
			let mut name = egui::text::LayoutJob::default();
			let font = |size| egui::FontId::new(size, design::medium_family(ui.ctx()));
			name.append(
				&channel.name,
				0.0,
				egui::TextFormat::simple(font(14.0), colors.muted),
			);
			if let Some(heading) = heading {
				name.append(
					heading,
					6.0,
					egui::TextFormat::simple(
						egui::FontId::new(12.0, design::semibold_family(ui.ctx())),
						colors.text_strong,
					),
				);
			}
			ui.horizontal(|ui| {
				ui.spacing_mut().item_spacing.x = 6.0;
				ui.add_space(12.0);
				if channel.kind != 4 {
					let icon = crate::icons::channel(channel.kind);
					crate::icons::inline(ui, icon, 16.0, colors.muted);
				}
				ui.add(egui::Label::new(name).truncate());
			});
			ui.add_space(10.0);
			for &(page, label, icon) in &pages {
				if crate::settings::nav_icon_item(ui, label, icon, self.page == page).clicked() {
					self.page = page;
				}
			}
			ui.add_space(8.0);
			ui.separator();
			ui.add_space(8.0);
		}
		ui.add_enabled_ui(can_delete && !self.integrations.has_changes(), |ui| {
			dialog::danger_nav_item(
				ui,
				if channel.kind == 4 {
					"channel-menu-navigation-delete-category"
				} else {
					"channel-menu-navigation-delete-channel"
				},
			)
		})
		.inner
		.clicked()
	}

	/// Load, permission and freshness notices around `add`, which runs once settings loaded.
	/// `gate` is `(allowed, pending, current)`.
	fn guarded(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		(allowed, pending, current): (bool, bool, bool),
		add: impl FnOnce(&mut Self, &mut egui::Ui, &mut State, &mut Vec<Command>),
	) {
		if !allowed {
			dialog::notice(
				ui,
				dialog::Level::Warning,
				"channel-menu-show-you-no-longer-have-permission-to-manage-this-channel",
			);
		}
		if !self.loaded {
			if pending {
				self.pending_page(ui, state);
			} else {
				dialog::notice(
					ui,
					dialog::Level::Error,
					"channel-menu-show-channel-settings-could-not-be-loaded",
				);
				if ui
					.add_enabled_ui(allowed, |ui| {
						dialog::action(ui, "channel-menu-show-retry", dialog::Action::Neutral)
					})
					.inner
					.clicked()
					&& let Some(command) = state.request_channel_action(self.channel, Action::Load)
				{
					commands.push(command);
				}
			}
		} else {
			add(self, ui, state, commands);
		}
		if let Some(status) = state.channel_action_status(self.channel) {
			dialog::notice(ui, dialog::Level::Error, status);
		}
		if self.loaded && !current {
			dialog::notice(
				ui,
				dialog::Level::Warning,
				"channel-menu-show-channel-settings-need-to-be-refreshed-before-saving-reloading-replaces",
			);
			if ui
				.add_enabled_ui(allowed && !pending, |ui| {
					dialog::action(
						ui,
						"channel-menu-show-reload-channel",
						dialog::Action::Neutral,
					)
				})
				.inner
				.clicked()
				&& let Some(command) = state.request_channel_action(self.channel, Action::Load)
			{
				commands.push(command);
				self.loaded = false;
			}
		}
	}

	/// The selected settings page while the channel's settings load: its real headings and
	/// labels, with placeholders for the controls sized from the loaded ones.
	fn pending_page(&self, ui: &mut egui::Ui, state: &State) {
		use crate::skeleton::form as pending;
		let label = crate::i18n::translate("channel-menu-show-loading-channel-settings");
		let kind = state.channel(self.channel).map(|channel| channel.kind);
		let category = kind == Some(4);
		match self.page {
			Page::Overview => {
				design::page_title(ui, "channel-menu-editor-overview");
				dialog::label(
					ui,
					if category {
						"channel-menu-overview-category-name"
					} else {
						"channel-menu-overview-channel-name"
					},
				);
				pending::input(ui, &label, None, 1);
				if matches!(kind, Some(0 | 5)) {
					ui.add_space(14.0);
					dialog::label(ui, "channel-menu-overview-topic");
					pending::input(ui, "", None, TOPIC_ROWS);
					ui.add_space(14.0);
					dialog::label(ui, "channel-menu-overview-slowmode");
					// The slowmode picker is at most 560px wide.
					let width = ui.available_width().min(560.0);
					pending::controls(ui, "", &[width], design::SELECT_HEIGHT);
					dialog::hint(
						ui,
						"channel-menu-overview-members-will-be-restricted-to-one-message-in-this-interval",
					);
					ui.add_space(6.0);
					pending::switch(
						ui,
						"",
						"channel-menu-overview-age-restricted-channel",
						Some(
							"channel-menu-overview-members-must-confirm-they-are-of-age-before-viewing",
						),
					);
				}
			}
			Page::Permissions => {
				permissions_header(ui, category);
				let colors = design::palette(ui);
				// The private-channel card, framed as the loaded page frames it.
				egui::Frame::new()
					.fill(colors.raised)
					.stroke(egui::Stroke::new(1.0, colors.border))
					.corner_radius(12)
					.inner_margin(16)
					.show(ui, |ui| {
						let (title, detail) = if category {
							(
								"channel-permissions-show-private-category",
								"channel-permissions-show-only-selected-members-and-roles-can-view-this-category-synced",
							)
						} else {
							(
								"channel-permissions-show-private-channel",
								"channel-permissions-show-only-selected-members-and-roles-can-view-this-channel-administrators",
							)
						};
						pending::switch(ui, &label, title, Some(detail));
					});
			}
			// The page sketches its own table while invites load.
			Page::Invites => {}
			Page::Integrations => {
				ui.set_max_width(ui.available_width().min(720.0));
				design::page_header(
					ui,
					"server-integrations-show-integrations-2",
					Some(
						"server-integrations-overview-manage-webhooks-and-followed-channels-posting-to-this-channel",
					),
					|_| {},
				);
				crate::server_integrations::pending_summary(ui, &label);
			}
		}
	}

	/// Channel settings in the shared settings layer: page sidebar, page body and the
	/// unsaved-changes bar. Returns `(close requested, delete requested)`.
	fn settings(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		avatars: &mut crate::avatars::Avatars,
		commands: &mut Vec<Command>,
		gate: (bool, bool, bool),
		generation: u64,
	) -> (bool, bool) {
		let (allowed, pending, current) = gate;
		let Some(channel) = state.channel(self.channel).cloned() else {
			return (true, false);
		};
		let can_delete = state.can_manage_channel(channel.id)
			&& !pending
			&& !(self.admin_opened && state.server_admin.saving);
		let can_integrate = state.can_manage_webhook_channel(self.guild, channel.id);
		let can_invite = channel.kind != 4 && state.can_open_invite_settings(self.guild);
		if self.page == Page::Integrations && !can_integrate
			|| self.page == Page::Invites && !can_invite
		{
			self.page = Page::Overview;
		}
		let heading = channel
			.parent_id
			.and_then(|id| state.channel(id))
			.map(|parent| parent.name.clone());
		let before = self.page;
		let unsaved = self.loaded && self.draft != self.before;
		let mut delete = false;
		let close = dialog::SettingsShell::new(("channel-settings", generation))
			.save_bar(unsaved || self.submitted && pending)
			.show(ctx, |ui, region| match region {
				dialog::ShellRegion::Navigation { compact } => {
					delete |= self.navigation(
						ui,
						&channel,
						heading.as_deref(),
						can_delete,
						(can_invite, can_integrate),
						compact,
					);
				}
				dialog::ShellRegion::SaveBar => {
					dialog::save_bar_frame(ctx).show(ui, |ui| {
						self.save_bar(ui, state, commands, gate);
					});
				}
				dialog::ShellRegion::Body => {
					let mut body = |this: &mut Self, ui: &mut egui::Ui| {
						ui.spacing_mut().item_spacing.y = 10.0;
						this.guarded(ui, state, commands, gate, |this, ui, state, commands| {
							ui.add_enabled_ui(allowed && !pending && current, |ui| {
								this.page(ui, state, &channel, can_delete, avatars, commands);
							});
						});
						if state.demo {
							dialog::hint(ui, "channel-menu-show-offline-preview-no-server-changes");
						}
					};
					// The integration lists virtualize their rows and own the page scroll.
					if self.page == Page::Invites
						|| self.page == Page::Integrations && self.integrations.scrolls_itself()
					{
						dialog::fixed_width(ui, |ui| body(self, ui));
					} else {
						dialog::settings_page(ui, ("channel-settings-page", self.page), |ui| {
							body(self, ui);
						});
					}
				}
			});
		if self.page != before && self.admin_opened && !state.server_admin.pending {
			// A failure on one page must not keep the next one from loading.
			state.server_admin.error = None;
		}
		(close, delete)
	}

	/// Discord's "Careful — you have unsaved changes!" bar for the channel draft.
	fn save_bar(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		(allowed, pending, current): (bool, bool, bool),
	) {
		let can_save = allowed
			&& self.loaded
			&& current
			&& self.draft.valid()
			&& !pending
			&& self.draft != self.before
			&& !self.integrations.has_changes()
			&& !(self.admin_opened && state.server_admin.saving)
			&& (state.demo || state.gateway_connected);
		let (save, reset) = design::save_bar(
			ui,
			(self.submitted && pending).then_some("server-settings-save-bar-saving-changes"),
			can_save,
			!pending,
		);
		if reset {
			self.draft.clone_from(&self.before);
		}
		if save
			&& let Some(command) = state.request_channel_action(
				self.channel,
				Action::Edit {
					before: self.before.clone(),
					after: self.draft.clone(),
				},
			) {
			commands.push(command);
			self.submitted = true;
		}
	}

	/// The selected settings page, without scroll chrome.
	fn page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		channel: &Channel,
		can_delete: bool,
		avatars: &mut crate::avatars::Avatars,
		commands: &mut Vec<Command>,
	) {
		match self.page {
			Page::Permissions => {
				permissions_header(ui, channel.kind == 4);
				self.permissions.show(
					ui,
					state,
					channel,
					&mut self.draft.overwrites,
					avatars,
					commands,
				);
			}
			Page::Invites => {
				self.invites.show(ui, state, self.guild, avatars, commands);
			}
			Page::Integrations => {
				self.integrations
					.show(ui, state, self.guild, avatars, commands);
			}
			Page::Overview => {
				design::page_title(ui, "channel-menu-editor-overview");
				ui.add_enabled_ui(can_delete, |ui| {
					let boosts = state
						.guild(self.guild)
						.and_then(|guild| guild.premium_tier)
						.unwrap_or(0);
					self.overview(ui, channel, boosts);
					if matches!(channel.kind, 15 | 16) {
						self.forum
							.show(ui, state, self.guild, &mut self.draft, avatars);
					}
				});
			}
		}
	}
}

fn permissions_header(ui: &mut egui::Ui, category: bool) {
	let (title, subtitle) = if category {
		(
			"channel-permissions-title-category",
			"channel-permissions-subtitle-category",
		)
	} else {
		("channel-permissions-title", "channel-permissions-subtitle")
	};
	design::page_header(ui, title, Some(subtitle), |_| {});
}

/// Bitrate, video quality and user limit of a voice or stage channel.
fn voice_settings(ui: &mut egui::Ui, stage: bool, boost_level: u8, voice: &mut VoiceEdit) {
	ui.add_space(20.0);
	// Discord raises the ceiling with the server's boost level; a stage keeps the base one.
	let ceiling = match (stage, boost_level) {
		(true, _) => 64,
		(_, 0) => 96,
		(_, 1) => 128,
		(_, 2) => 256,
		_ => 384,
	};
	let mut bitrate = voice.bitrate / 1000;
	let range = 8..=ceiling.max(bitrate);
	if design::slider_row(
		ui,
		"channel-menu-overview-bitrate",
		Some("channel-menu-overview-bitrate-detail"),
		&mut bitrate,
		range,
		" kbps",
	)
	.changed()
	{
		voice.bitrate = bitrate * 1000;
	}
	design::divider(ui);
	design::section(ui, "channel-menu-overview-video-quality", None);
	for (full, label) in [
		(false, "channel-menu-overview-video-auto"),
		(true, "channel-menu-overview-video-full"),
	] {
		if design::radio_row(ui, voice.full_video == full, label, None).clicked() {
			voice.full_video = full;
		}
	}
	if !stage {
		design::divider(ui);
		design::section(
			ui,
			"channel-menu-overview-user-limit",
			Some("channel-menu-overview-user-limit-detail"),
		);
		let off = crate::i18n::translate("channel-menu-overview-user-limit-none");
		design::slider(ui, &mut voice.user_limit, 0..=99, "");
		if voice.user_limit == 0 {
			dialog::hint(ui, &off);
		}
	}
}

/// Text rows the topic field shows.
const TOPIC_ROWS: usize = 3;

/// Moves a channel to the end of another category, or out of every category.
fn move_menu(
	ui: &mut egui::Ui,
	state: &State,
	guild: Id,
	channel: &Channel,
	available: bool,
) -> Option<Action> {
	let mut categories: Vec<_> = state
		.channels
		.iter()
		.filter(|other| other.guild == Some(guild) && other.kind == 4 && state.can_view(other.id))
		.collect();
	if categories.is_empty() {
		return None;
	}
	categories.sort_by_key(|category| (category.position, category.id));
	let voice = |kind: u8| matches!(kind, 2 | 13);
	let destination = |parent: Option<Id>| Action::Move {
		parent,
		// After the last channel of its kind there; text and voice are ordered apart.
		position: state
			.channels
			.iter()
			.filter(|other| {
				other.guild == Some(guild)
					&& other.parent_id == parent
					&& other.id != channel.id
					&& !matches!(other.kind, 4 | 10..=12)
					&& voice(other.kind) == voice(channel.kind)
			})
			.map(|other| other.position + 1)
			.max()
			.unwrap_or(0),
		lock_permissions: false,
		shifts: Vec::new(),
	};
	let mut picked = None;
	Item::key("channel-menu-context-move-to")
		.enabled(available)
		.submenu(ui, |ui| {
			if Item::key("channel-menu-context-no-category")
				.chosen(channel.parent_id.is_none())
				.pick(ui)
				&& channel.parent_id.is_some()
			{
				picked = Some(destination(None));
			}
			menu::separator(ui);
			for category in categories {
				let here = channel.parent_id == Some(category.id);
				let row = Item::new(&category.name).chosen(here);
				if ui.push_id(category.id, |ui| row.pick(ui)).inner && !here {
					picked = Some(destination(Some(category.id)));
				}
			}
		});
	picked
}

pub(super) fn row(ui: &mut egui::Ui, label: &str, enabled: bool, danger: bool) -> egui::Response {
	let row = Item::new(crate::i18n::translate_if_key(label)).enabled(enabled);
	ui.add(if danger { row.danger() } else { row })
}

/// The star row of channel and post menus; favorites are saved on this device.
pub(super) fn favorite_row(favorite: bool) -> Item {
	if favorite {
		Item::key("channel-menu-context-remove-from-favorites").icon(Icon::StarFill)
	} else {
		Item::key("channel-menu-context-add-to-favorites").icon(Icon::Star)
	}
}

/// How long a mute lasts, for channels, posts and servers alike.
pub(super) fn mute_items(ui: &mut egui::Ui) -> Option<Mute> {
	[
		(
			"channel-menu-report-capacity-for-15-minutes",
			Mute::For(900),
		),
		("channel-menu-report-capacity-for-1-hour", Mute::For(3600)),
		("channel-menu-report-capacity-for-3-hours", Mute::For(10800)),
		("channel-menu-report-capacity-for-8-hours", Mute::For(28800)),
		(
			"channel-menu-report-capacity-for-24-hours",
			Mute::For(86400),
		),
		(
			"channel-menu-context-until-i-turn-it-back-on",
			Mute::Forever,
		),
	]
	.into_iter()
	.filter_map(|(label, mute)| Item::key(label).pick(ui).then_some(mute))
	.last()
}

/// Offline debug command: exercise the real selector, submit button and permission gate.
#[cfg(all(debug_assertions, feature = "demo"))]
pub(super) fn debug_creation(mut state: State) {
	fn locate(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
		match shape {
			egui::Shape::Text(text) if text.galley.job.text == label => {
				Some(text.galley.rect.translate(text.pos.to_vec2()).center())
			}
			egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|s| locate(s, label)),
			_ => None,
		}
	}
	let ctx = egui::Context::default();
	design::apply(&ctx);
	assert!(state.demo);
	let channel = state
		.channels
		.iter()
		.find(|c| state.can_manage_channel(c.id))
		.unwrap()
		.id;
	let guild = state.channel(channel).unwrap().guild;
	let mut menu = ChannelMenu::default();
	menu.preview_creation(channel, state.generation);
	let mut commands = Vec::new();
	let mut frame = |menu: &mut ChannelMenu, state: &mut State, events, label| {
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(760.0, 760.0),
				)),
				events,
				..Default::default()
			},
			|ui| {
				menu.show(
					ui.ctx(),
					state,
					guild,
					&mut crate::avatars::Avatars::default(),
					&mut commands,
				);
			},
		);
		let position = output
			.shapes
			.iter()
			.rev()
			.find_map(|s| locate(&s.shape, label));
		output.drop_without_applying_deltas();
		position
	};
	let pointer = |pos, pressed| {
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
	frame(&mut menu, &mut state, vec![], "Announcement");
	let choice = frame(&mut menu, &mut state, vec![], "Announcement").unwrap();
	for pressed in [true, false] {
		frame(
			&mut menu,
			&mut state,
			pointer(choice, pressed),
			"Announcement",
		);
	}
	assert_eq!(
		menu.dialog.as_ref().unwrap().create_kind,
		CreateKind::Announcement
	);
	menu.dialog.as_mut().unwrap().draft.name = "announcements".into();
	let permissions = state.permissions.clone();
	let metadata = state.permissions.guilds.get_mut(&guild.unwrap()).unwrap();
	metadata.owner = Some(Id(u64::MAX));
	for role in metadata.roles.as_mut().unwrap() {
		role.bits &= !(model::permissions::MANAGE_CHANNELS | model::permissions::ADMINISTRATOR);
	}
	state.permissions.clear_cache();
	assert!(state.can_view(channel) && !state.can_manage_channel(channel));
	assert!(
		state
			.request_channel_action(
				channel,
				Action::Create {
					name: "announcements".into(),
					kind: CreateKind::Announcement,
				}
			)
			.is_none()
	);
	frame(&mut menu, &mut state, vec![], "Create Channel");
	let submit = frame(&mut menu, &mut state, vec![], "Create Channel").unwrap();
	for pressed in [true, false] {
		frame(
			&mut menu,
			&mut state,
			pointer(submit, pressed),
			"Create Channel",
		);
	}
	assert!(!menu.dialog.as_ref().unwrap().submitted);
	state.permissions = permissions;
	state.clear_channel_action_result(channel);
	frame(&mut menu, &mut state, vec![], "Create Channel");
	let submit = frame(&mut menu, &mut state, vec![], "Create Channel").unwrap();
	for pressed in [true, false] {
		frame(
			&mut menu,
			&mut state,
			pointer(submit, pressed),
			"Create Channel",
		);
	}
	assert!(menu.dialog.as_ref().unwrap().submitted);
	assert!(matches!(commands.as_slice(), [Command::ChannelAction {
		action: Action::Create { name, kind: CreateKind::Announcement }, ..
	}] if name == "announcements"));
}

#[cfg(test)]
mod tests {
	use super::*;
	use egui::{Event, Modifiers, PointerButton, Pos2, Rect};
	use model::ChannelPreferences;

	fn labels(shape: &egui::Shape, output: &mut Vec<(String, Rect)>) {
		match shape {
			egui::Shape::Text(text) => output.push((
				text.galley.job.text.clone(),
				text.galley.rect.translate(text.pos.to_vec2()),
			)),
			egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| labels(s, output)),
			_ => {}
		}
	}
	fn pointer(pos: Pos2, button: PointerButton, pressed: bool) -> Vec<Event> {
		vec![
			Event::PointerMoved(pos),
			Event::PointerButton {
				pos,
				button,
				pressed,
				modifiers: Modifiers::NONE,
			},
		]
	}
	struct Harness {
		state: State,
		menu: ChannelMenu,
		prefs: ChannelPreferences,
		commands: Vec<Command>,
		copied: Vec<String>,
		width: f32,
	}
	impl Harness {
		fn frame(
			&mut self,
			ctx: &egui::Context,
			events: Vec<Event>,
		) -> (egui::Response, Vec<(String, Rect)>) {
			let mut row = None;
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(Rect::from_min_size(
						Pos2::ZERO,
						egui::vec2(self.width, 760.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					let response = ui.button("#getting-started");
					self.menu.context(
						&response,
						&self.state,
						self.state.channel(Id(20)).unwrap(),
						ShortcutView::new(&self.prefs, true),
					);
					row = Some(response);
					self.menu.show(
						ui.ctx(),
						&mut self.state,
						Some(Id(10)),
						&mut crate::avatars::Avatars::default(),
						&mut self.commands,
					);
				},
			);
			let mut text = vec![];
			for shape in &output.shapes {
				labels(&shape.shape, &mut text);
			}
			for command in &output.platform_output.commands {
				if let egui::OutputCommand::CopyText(value) = command {
					self.copied.push(value.clone());
				}
			}
			output.drop_without_applying_deltas();
			(row.unwrap(), text)
		}
		fn click(&mut self, ctx: &egui::Context, pos: Pos2, button: PointerButton) {
			for pressed in [true, false] {
				self.frame(ctx, pointer(pos, button, pressed));
			}
		}
	}
	#[test]
	fn channel_integrations_load_and_create_in_the_selected_channel() {
		use model::server_integrations::{Action as IntegrationAction, Snapshot};
		for (width, light) in [(1120.0, false), (720.0, true)] {
			let ctx = egui::Context::default();
			design::apply(&ctx);
			if light {
				ctx.set_visuals(egui::Visuals::light());
			}
			let mut state = test_support::chat_demo_state();
			let mut permissions = test_support::permission_snapshot(&state);
			for guild in &mut permissions.guilds {
				guild.owner = state.user.as_ref().map(|u| u.id);
			}
			state.permissions.replace(permissions).unwrap();
			let mut h = Harness {
				state,
				menu: ChannelMenu::default(),
				prefs: Default::default(),
				commands: vec![],
				copied: vec![],
				width,
			};
			h.menu.generation = h.state.generation;
			h.menu.requested = Some((Id(20), Intent::Dialog(Kind::Edit)));
			h.frame(&ctx, vec![]);
			let Command::ChannelAction {
				guild,
				channel,
				request,
				..
			} = h.commands.pop().unwrap()
			else {
				panic!()
			};
			h.state.apply(client_core::Envelope {
				generation: h.state.generation,
				event: client_core::Event::ChannelAction(
					client_core::channel_actions::Event::Finished {
						guild,
						channel,
						request,
						result: Ok(client_core::channel_actions::Outcome::Details(Edit {
							name: "getting-started".into(),
							..Default::default()
						})),
					},
				),
			});
			let (_, text) = h.frame(&ctx, vec![]);
			let nav = text.iter().find(|(s, _)| s == "Integrations").unwrap().1;
			assert!(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 760.0)).contains_rect(nav));
			h.click(&ctx, nav.center(), PointerButton::Primary);
			h.frame(&ctx, vec![]);
			let Command::ServerAdmin {
				request, action, ..
			} = h.commands.pop().unwrap()
			else {
				panic!()
			};
			assert!(matches!(
				*action,
				model::server_admin::Action::Integrations(IntegrationAction::Load {
					channel: Some(Id(20)),
					integrations: false,
					webhooks: true
				})
			));
			h.state.apply(client_core::Envelope {
				generation: h.state.generation,
				event: client_core::Event::ServerAdmin(client_core::server_admin::Event {
					guild,
					request,
					result: Ok(model::server_admin::Result::Integrations(Snapshot {
						guild,
						channel: Some(channel),
						integrations: None,
						webhooks: Some(vec![]),
					})),
				}),
			});
			h.frame(&ctx, vec![]);
			let (_, text) = h.frame(&ctx, vec![]);
			h.click(
				&ctx,
				text.iter()
					.find(|(s, _)| s == "Webhooks")
					.unwrap()
					.1
					.center(),
				PointerButton::Primary,
			);
			let (_, text) = h.frame(&ctx, vec![]);
			assert!(
				text.iter().any(|(s, _)| s == "No webhooks yet."),
				"width {width}: {text:?}"
			);
			h.click(
				&ctx,
				text.iter()
					.find(|(s, _)| {
						s == &crate::i18n::translate("server-integrations-show-create-webhook")
					})
					.unwrap()
					.1
					.center(),
				PointerButton::Primary,
			);
			if width < 850.0 {
				h.frame(
					&ctx,
					vec![
						Event::PointerMoved(egui::pos2(width / 2.0, 500.0)),
						Event::MouseWheel {
							phase: egui::TouchPhase::Move,
							source: egui::MouseWheelSource::Unknown,
							unit: egui::MouseWheelUnit::Point,
							delta: egui::vec2(0.0, -260.0),
							modifiers: Modifiers::NONE,
						},
					],
				);
			}
			let (_, text) = h.frame(&ctx, vec![]);
			let save = text
				.iter()
				.find(|(s, _)| s == &crate::i18n::translate("profile-edit-show-save-changes"))
				.unwrap()
				.1;
			assert!(Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 760.0)).contains_rect(save));
			h.click(&ctx, save.center(), PointerButton::Primary);
			assert!(h.commands.iter().any(|c| matches!(c, Command::ServerAdmin { action, .. } if matches!(action.as_ref(), model::server_admin::Action::Integrations(IntegrationAction::CreateWebhook { scope: Some(Id(20)), channel: Id(20), .. })))), "width {width}; commands {}; text {text:?}; error {:?}", h.commands.len(), h.state.server_admin.error);
		}
	}

	#[test]
	fn settings_pages_keep_one_modal_size_and_confirm_unsaved_edits() {
		use model::server_integrations::Snapshot;
		for width in [1280.0, 1120.0, 760.0, 640.0] {
			let ctx = egui::Context::default();
			design::apply(&ctx);
			let mut state = test_support::chat_demo_state();
			let mut permissions = test_support::permission_snapshot(&state);
			for guild in &mut permissions.guilds {
				guild.owner = state.user.as_ref().map(|u| u.id);
			}
			state.permissions.replace(permissions).unwrap();
			let mut h = Harness {
				state,
				menu: ChannelMenu::default(),
				prefs: Default::default(),
				commands: vec![],
				copied: vec![],
				width,
			};
			h.menu.generation = h.state.generation;
			h.menu.requested = Some((Id(20), Intent::Dialog(Kind::Edit)));
			h.frame(&ctx, vec![]);
			let Command::ChannelAction {
				guild,
				channel,
				request,
				..
			} = h.commands.pop().unwrap()
			else {
				panic!()
			};
			h.state.apply(client_core::Envelope {
				generation: h.state.generation,
				event: client_core::Event::ChannelAction(
					client_core::channel_actions::Event::Finished {
						guild,
						channel,
						request,
						result: Ok(client_core::channel_actions::Outcome::Details(Edit {
							name: "getting-started".into(),
							..Default::default()
						})),
					},
				),
			});
			let area = egui::Id::unique(("channel-settings", h.state.generation));
			let delete_label = crate::i18n::translate("channel-menu-navigation-delete-channel");
			let measure = |h: &mut Harness| {
				for _ in 0..3 {
					h.frame(&ctx, vec![]);
				}
				let (_, text) = h.frame(&ctx, vec![]);
				let rect = ctx.memory(|memory| memory.area_rect(area)).unwrap();
				let delete = text
					.iter()
					.find(|(s, _)| *s == delete_label)
					.unwrap_or_else(|| panic!("width {width}: no Delete Channel in {text:?}"))
					.1;
				(rect, delete, text)
			};
			let (overview, delete, _) = measure(&mut h);
			let mut sizes = vec![("Overview", overview, delete)];
			for page in ["Permissions", "Integrations"] {
				let (_, text) = h.frame(&ctx, vec![]);
				let tab = text.iter().find(|(s, _)| s == page).unwrap().1;
				h.click(&ctx, tab.center(), PointerButton::Primary);
				if page == "Integrations"
					&& let Some(Command::ServerAdmin { request, .. }) = h.commands.pop()
				{
					h.state.apply(client_core::Envelope {
						generation: h.state.generation,
						event: client_core::Event::ServerAdmin(client_core::server_admin::Event {
							guild,
							request,
							result: Ok(model::server_admin::Result::Integrations(Snapshot {
								guild,
								channel: Some(channel),
								integrations: None,
								webhooks: Some(vec![]),
							})),
						}),
					});
				}
				let (rect, delete, _) = measure(&mut h);
				sizes.push((page, rect, delete));
			}
			let (_, first, first_delete) = sizes[0];
			for (page, rect, delete) in &sizes {
				assert!(
					(rect.size() - first.size()).length() < 0.5,
					"width {width}: {page} {rect:?} != Overview {first:?}"
				);
				// The page list stays put; only the page body changes.
				assert!(
					(delete.min - first_delete.min).length() < 0.5,
					"width {width}: {page} moved Delete Channel {delete:?} != {first_delete:?}"
				);
			}

			// An edit raises the unsaved-changes bar without resizing the layer; Reset drops it.
			let careful =
				crate::i18n::translate("design-save-bar-careful-you-have-unsaved-changes");
			let reset = crate::i18n::translate("design-save-bar-reset");
			let save = crate::i18n::translate("design-save-bar-save-changes");
			let has = |text: &[(String, Rect)], label: &str| {
				text.iter().find(|(s, _)| s == label).map(|(_, rect)| *rect)
			};
			let (_, _, text) = measure(&mut h);
			assert!(
				has(&text, &careful).is_none(),
				"width {width}: clean draft shows the bar"
			);
			h.menu.dialog.as_mut().unwrap().draft.name.push_str("-x");
			let (rect, _, text) = measure(&mut h);
			assert!((rect.size() - first.size()).length() < 0.5);
			let bar = has(&text, &careful).expect("unsaved changes bar");
			assert!(
				rect.contains_rect(bar),
				"width {width}: bar outside {bar:?}"
			);
			h.click(
				&ctx,
				has(&text, &reset).unwrap().center(),
				PointerButton::Primary,
			);
			let (_, _, text) = measure(&mut h);
			let dialog = h.menu.dialog.as_ref().unwrap();
			assert_eq!(dialog.draft, dialog.before);
			assert!(
				has(&text, &careful).is_none(),
				"width {width}: reset kept the bar"
			);

			// Save submits the draft and keeps the settings open on the saved baseline.
			h.menu.dialog.as_mut().unwrap().draft.name = "renamed".into();
			let (_, _, text) = measure(&mut h);
			h.click(
				&ctx,
				has(&text, &save).unwrap().center(),
				PointerButton::Primary,
			);
			let Some(Command::ChannelAction {
				request,
				action: Action::Edit { after, .. },
				..
			}) = h.commands.pop()
			else {
				panic!("width {width}: save must issue an edit")
			};
			assert_eq!(after.name, "renamed");
			h.state.apply(client_core::Envelope {
				generation: h.state.generation,
				event: client_core::Event::ChannelAction(
					client_core::channel_actions::Event::Finished {
						guild,
						channel,
						request,
						result: Ok(client_core::channel_actions::Outcome::Channel {
							channel: Box::new(model::Channel {
								name: "renamed".into(),
								..h.state.channel(channel).unwrap().clone()
							}),
							permissions: None,
						}),
					},
				),
			});
			h.frame(&ctx, vec![]);
			// The service echo can retire the cached snapshot; the layer then reloads it.
			if let Some(Command::ChannelAction {
				request,
				action: Action::Load,
				..
			}) = h.commands.pop()
			{
				h.state.apply(client_core::Envelope {
					generation: h.state.generation,
					event: client_core::Event::ChannelAction(
						client_core::channel_actions::Event::Finished {
							guild,
							channel,
							request,
							result: Ok(client_core::channel_actions::Outcome::Details(after)),
						},
					),
				});
			}
			let (_, _, text) = measure(&mut h);
			assert!(h.state.channel_action_status(channel).is_none());
			let dialog = h
				.menu
				.dialog
				.as_ref()
				.expect("settings stay open after saving");
			assert!(dialog.loaded && dialog.draft == dialog.before && !dialog.submitted);
			assert!(
				has(&text, &careful).is_none(),
				"width {width}: saved draft kept the bar"
			);

			// Closing with unsaved edits asks first.
			h.menu.dialog.as_mut().unwrap().draft.name.push_str("-y");
			h.frame(
				&ctx,
				vec![Event::Key {
					key: egui::Key::Escape,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: Modifiers::NONE,
				}],
			);
			let (_, _, text) = measure(&mut h);
			assert!(h.menu.dialog.as_ref().is_some_and(|d| d.discard));
			assert!(has(&text, &crate::i18n::translate("channel-menu-discard-title")).is_some());
		}
	}

	#[test]
	fn create_channel_selects_type_before_submitting() {
		for (kind, label, width, light) in [
			(CreateKind::Text, "Text", 1120.0, false),
			(CreateKind::Voice, "Voice", 760.0, true),
			(CreateKind::Forum, "Forum", 320.0, false),
		] {
			let ctx = egui::Context::default();
			design::apply(&ctx);
			ctx.set_visuals(if light {
				egui::Visuals::light()
			} else {
				egui::Visuals::dark()
			});
			let mut state = test_support::chat_demo_state();
			state
				.channels
				.iter_mut()
				.find(|c| c.id == Id(20))
				.unwrap()
				.kind = 4;
			let mut permissions = test_support::permission_snapshot(&state);
			for guild in &mut permissions.guilds {
				guild.owner = state.user.as_ref().map(|u| u.id);
			}
			state.permissions.replace(permissions).unwrap();
			let mut h = Harness {
				state,
				menu: ChannelMenu::default(),
				prefs: Default::default(),
				commands: vec![],
				copied: vec![],
				width,
			};
			let (row, _) = h.frame(&ctx, vec![]);
			h.click(&ctx, row.rect.center(), PointerButton::Secondary);
			let (_, text) = h.frame(&ctx, vec![]);
			h.click(
				&ctx,
				text.iter()
					.find(|(s, _)| s == "Create Channel")
					.unwrap()
					.1
					.center(),
				PointerButton::Primary,
			);
			let (_, text) = h.frame(&ctx, vec![]);
			assert!(text.iter().any(|(s, _)| s == "CHANNEL NAME"));
			assert!(!text.iter().any(|(s, _)| s == "CATEGORY NAME"));
			let viewport = Rect::from_min_size(Pos2::ZERO, egui::vec2(width, 760.0));
			for choice in ["Text", "Voice", "Forum"] {
				assert!(viewport.contains_rect(text.iter().find(|(s, _)| s == choice).unwrap().1));
			}
			h.click(
				&ctx,
				text.iter().find(|(s, _)| s == label).unwrap().1.center(),
				PointerButton::Primary,
			);
			assert_eq!(h.menu.dialog.as_ref().unwrap().create_kind, kind);
			assert!(h.commands.is_empty());
			h.menu.dialog.as_mut().unwrap().draft.name = "new-space".into();
			let (_, text) = h.frame(&ctx, vec![]);
			let submit = text
				.iter()
				.rev()
				.find(|(s, _)| s == "Create Channel")
				.unwrap()
				.1;
			assert!(viewport.contains_rect(submit));
			h.click(&ctx, submit.center(), PointerButton::Primary);
			assert!(matches!(h.commands.as_slice(), [Command::ChannelAction {
				action: Action::Create { name, kind: sent }, ..
			}] if name == "new-space" && *sent == kind));
		}
	}

	#[test]
	fn category_and_channel_permissions_load_edit_and_submit_a_preserved_snapshot() {
		use client_core::channel_actions::{Event as ChannelEvent, Outcome};
		use model::permissions as p;
		for (kind, width) in [(4, 1120.0), (0, 720.0), (2, 1120.0)] {
			let ctx = egui::Context::default();
			design::apply(&ctx);
			let mut state = test_support::chat_demo_state();
			state
				.channels
				.iter_mut()
				.find(|c| c.id == Id(20))
				.unwrap()
				.kind = kind;
			let mut permissions = test_support::permission_snapshot(&state);
			for guild in &mut permissions.guilds {
				if kind == 0 {
					guild.owner = Some(Id(2));
					guild.roles.as_mut().unwrap()[0].bits |= p::MANAGE_ROLES;
				} else {
					guild.owner = state.user.as_ref().map(|u| u.id);
				}
			}
			state.permissions.replace(permissions).unwrap();
			let mut h = Harness {
				state,
				menu: ChannelMenu::default(),
				prefs: Default::default(),
				commands: vec![],
				copied: vec![],
				width,
			};
			let (row, _) = h.frame(&ctx, vec![]);
			h.click(&ctx, row.rect.center(), PointerButton::Secondary);
			let (_, text) = h.frame(&ctx, vec![]);
			let label = if kind == 4 {
				"Edit Category"
			} else {
				"Edit Channel"
			};
			h.click(
				&ctx,
				text.iter().find(|(s, _)| s == label).unwrap().1.center(),
				PointerButton::Primary,
			);
			let Command::ChannelAction {
				guild,
				channel,
				request,
				action: Action::Load,
			} = h.commands.pop().unwrap()
			else {
				panic!("open must load fresh settings")
			};
			let preserved = p::Overwrite {
				id: if kind == 0 {
					h.state.user.as_ref().unwrap().id
				} else {
					Id(88)
				},
				kind: 1,
				allow: 1 << 90,
				deny: p::SEND_MESSAGES,
			};
			let before = Edit {
				name: "information".into(),
				// The wide editor used to clip targets after its first two rows.
				overwrites: if kind == 0 {
					vec![preserved]
				} else {
					vec![
						p::Overwrite {
							id: Id(86),
							..preserved
						},
						p::Overwrite {
							id: Id(87),
							..preserved
						},
						preserved,
					]
				},
				..Default::default()
			};
			h.state.apply(client_core::Envelope {
				generation: h.state.generation,
				event: client_core::Event::ChannelAction(ChannelEvent::Finished {
					guild,
					channel,
					request,
					result: Ok(Outcome::Details(before.clone())),
				}),
			});
			let (_, text) = h.frame(&ctx, vec![]);
			h.click(
				&ctx,
				text.iter()
					.find(|(s, _)| s == "Permissions")
					.unwrap()
					.1
					.center(),
				PointerButton::Primary,
			);
			let (_, text) = h.frame(&ctx, vec![]);
			let private = crate::i18n::translate(if kind == 4 {
				"channel-permissions-show-private-category"
			} else {
				"channel-permissions-show-private-channel"
			});
			let click = |h: &mut Harness, text: &[(String, Rect)], label: &str| {
				h.click(
					&ctx,
					text.iter().find(|(s, _)| s == label).unwrap().1.center(),
					PointerButton::Primary,
				);
			};
			if kind == 0 {
				// An existing, unrelated overwrite is still eligible for a direct grant.
				click(&mut h, &text, &private);
				let (_, text) = h.frame(&ctx, vec![]);
				click(&mut h, &text, &crate::i18n::translate("channel-access-add"));
				let (_, text) = h.frame(&ctx, vec![]);
				let username = h.state.user.as_ref().unwrap().username.as_deref().unwrap();
				let target = text
					.iter()
					.find(|(s, _)| s.contains(username))
					.expect("addable member")
					.1;
				h.click(&ctx, target.center(), PointerButton::Primary);
			} else {
				// Edit the advanced row before the private card expands above it.
				click(
					&mut h,
					&text,
					&crate::i18n::translate_args(
						"channel-permissions-member-fallback",
						&[("id", "88")],
					),
				);
				let (_, text) = h.frame(&ctx, vec![]);
				// The Allow cell ends the row, against the shell's right margin.
				let view = crate::i18n::translate("channel-permissions-view-channel");
				let row = text.iter().find(|(s, _)| *s == view).unwrap().1;
				let shell = egui::Id::unique(("channel-settings", h.state.generation));
				let shell = ctx.memory(|memory| memory.area_rect(shell)).unwrap();
				let allow = egui::pos2(shell.right() - 64.0 - 17.0, row.center().y);
				h.click(&ctx, allow, PointerButton::Primary);
				let (_, text) = h.frame(&ctx, vec![]);
				click(&mut h, &text, &private);
			}
			let (_, text) = h.frame(&ctx, vec![]);
			let save = text
				.iter()
				.find(|(s, _)| s == &crate::i18n::translate("design-save-bar-save-changes"))
				.unwrap()
				.1;
			h.click(&ctx, save.center(), PointerButton::Primary);
			let Command::ChannelAction {
				action: Action::Edit {
					before: sent_before,
					after,
				},
				..
			} = h.commands.pop().unwrap()
			else {
				panic!("save must issue an edit")
			};
			assert_eq!(sent_before, before);
			for untouched in before.overwrites.iter().filter(|o| o.id != preserved.id) {
				assert!(after.overwrites.contains(untouched));
			}
			assert!(after.overwrites.contains(&p::Overwrite {
				allow: preserved.allow | p::VIEW_CHANNEL,
				..preserved
			}));
			assert!(after.overwrites.iter().any(|o| o.id == guild
				&& o.kind == 0
				&& o.deny & p::VIEW_CHANNEL != 0
				&& o.allow & p::VIEW_CHANNEL == 0));
			assert_eq!(after.name, before.name);
			assert!(h.commands.is_empty());
		}
	}

	/// Verify clicking inside the Add Role or Member search input retains the open popup.
	#[test]
	fn channel_permissions_add_target_popup_search_click_retains_open_popup() {
		use client_core::channel_actions::{Event as ChannelEvent, Outcome};
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = test_support::chat_demo_state();
		// Channel 20 is in guild 10
		state
			.channels
			.iter_mut()
			.find(|c| c.id == Id(20))
			.unwrap()
			.kind = 2; // Voice channel
		let mut permissions = test_support::permission_snapshot(&state);
		for guild in &mut permissions.guilds {
			guild.owner = state.user.as_ref().map(|u| u.id);
		}
		state.permissions.replace(permissions).unwrap();
		let mut h = Harness {
			state,
			menu: ChannelMenu::default(),
			prefs: Default::default(),
			commands: vec![],
			copied: vec![],
			width: 1120.0,
		};
		let (row, _) = h.frame(&ctx, vec![]);
		h.click(&ctx, row.rect.center(), PointerButton::Secondary);
		let (_, text) = h.frame(&ctx, vec![]);
		let edit_label = text.iter().find(|(s, _)| s == "Edit Channel").unwrap().1;
		h.click(&ctx, edit_label.center(), PointerButton::Primary);

		let Command::ChannelAction {
			guild,
			channel,
			request,
			action: Action::Load,
		} = h.commands.pop().unwrap()
		else {
			panic!("open must load fresh settings");
		};
		h.state.apply(client_core::Envelope {
			generation: h.state.generation,
			event: client_core::Event::ChannelAction(ChannelEvent::Finished {
				guild,
				channel,
				request,
				result: Ok(Outcome::Details(Edit {
					name: "voice".into(),
					..Default::default()
				})),
			}),
		});

		let (_, text) = h.frame(&ctx, vec![]);
		let perm_tab = text.iter().find(|(s, _)| s == "Permissions").unwrap().1;
		h.click(&ctx, perm_tab.center(), PointerButton::Primary);

		let (_, text) = h.frame(&ctx, vec![]);
		let heading = text
			.iter()
			.find(|(s, _)| {
				s == &crate::i18n::translate("channel-permissions-targets-roles-members")
			})
			.unwrap()
			.1;
		// The add button closes the column its heading opens.
		let add_button = heading.left_center() + egui::vec2(180.0, 0.0);
		h.click(&ctx, add_button, PointerButton::Primary);

		let (_, text) = h.frame(&ctx, vec![]);
		let search_hint = crate::i18n::translate("channel-access-search");
		let search_entry = text.iter().find(|(s, _)| s == &search_hint);
		assert!(search_entry.is_some(), "popup must open with search field");
		let search_rect = search_entry.unwrap().1;

		// Click inside the search text field
		h.click(&ctx, search_rect.center(), PointerButton::Primary);

		let (_, text_after_click) = h.frame(&ctx, vec![]);
		assert!(
			text_after_click.iter().any(|(s, _)| s == &search_hint),
			"clicking inside search field must not dismiss the Add Role or Member popup"
		);
	}

	#[test]
	fn mute_submenu_is_no_wider_than_the_context_menu() {
		// Regression (#1261): the mute rows filled the submenu's unbounded width.
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut h = Harness {
			state: test_support::chat_demo_state(),
			menu: ChannelMenu::default(),
			prefs: Default::default(),
			commands: vec![],
			copied: vec![],
			width: 1120.0,
		};
		let (row, _) = h.frame(&ctx, vec![]);
		h.click(&ctx, row.rect.center(), PointerButton::Secondary);
		let mute = crate::i18n::translate("channel-menu-context-mute-channel");
		let first = crate::i18n::translate("channel-menu-report-capacity-for-15-minutes");
		let (_, text) = h.frame(&ctx, vec![]);
		let mute = text.iter().find(|(s, _)| *s == mute).unwrap().1.center();
		let mut entry = None;
		for _ in 0..4 {
			let (_, text) = h.frame(&ctx, vec![Event::PointerMoved(mute)]);
			entry = text
				.iter()
				.find(|(s, _)| *s == first)
				.map(|(_, r)| r.center());
		}
		let entry = entry.expect("hovering Mute Channel opens its submenu");
		let width_at = |pos: Pos2| {
			ctx.memory(|m| {
				m.areas()
					.visible_layer_ids()
					.into_iter()
					.filter_map(|layer| m.area_rect(layer.id))
					.filter(|rect| rect.contains(pos))
					.map(|rect| rect.width())
					.reduce(f32::min)
			})
			.unwrap()
		};
		assert!(
			width_at(entry) <= width_at(mute) + 1.0,
			"submenu {} vs menu {}",
			width_at(entry),
			width_at(mute)
		);
	}

	#[test]
	fn context_menu_keyboard_mouse_permissions_and_delete_confirmation() {
		for light in [false, true] {
			for action in [
				"Add To Favorites",
				"Copy Channel ID",
				"Invite to Channel",
				"Delete Channel",
			] {
				let ctx = egui::Context::default();
				design::apply(&ctx);
				ctx.set_visuals(if light {
					egui::Visuals::light()
				} else {
					egui::Visuals::dark()
				});
				let mut state = test_support::chat_demo_state();
				let mut permissions = test_support::permission_snapshot(&state);
				for guild in &mut permissions.guilds {
					guild.owner = state.user.as_ref().map(|u| u.id);
				}
				state.permissions.replace(permissions).unwrap();
				let mut h = Harness {
					state,
					menu: ChannelMenu::default(),
					prefs: ChannelPreferences::default(),
					commands: vec![],
					copied: vec![],
					width: 320.0,
				};
				let (row, _) = h.frame(&ctx, vec![]);
				if light {
					row.request_focus();
					h.frame(
						&ctx,
						vec![Event::Key {
							key: egui::Key::F10,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: Modifiers::SHIFT,
						}],
					);
				} else {
					h.click(&ctx, row.rect.center(), PointerButton::Secondary);
				}
				let (_, text) = h.frame(&ctx, vec![]);
				for expected in [
					"Mark As Read",
					"Add To Favorites",
					"Invite to Channel",
					"Copy Link",
					"Mute Channel",
					"Notification Settings",
					"Edit Channel",
					"Duplicate Channel",
					"Create Channel",
					"Delete Channel",
					"Copy Channel ID",
				] {
					let rect = text
						.iter()
						.find(|(label, _)| label == expected)
						.unwrap_or_else(|| panic!("Missing {expected}: {text:?}"))
						.1;
					assert!(
						Rect::from_min_size(Pos2::ZERO, egui::vec2(320.0, 760.0))
							.contains_rect(rect),
						"{expected} stays inside the viewport: {rect:?}"
					);
				}
				assert!(h.commands.is_empty());
				h.click(
					&ctx,
					text.iter()
						.find(|(label, _)| label == action)
						.unwrap()
						.1
						.center(),
					PointerButton::Primary,
				);
				assert!(
					h.commands.is_empty(),
					"Opening a dialog does not send a destructive action"
				);
				match action {
					"Add To Favorites" => assert_eq!(
						h.menu.shortcut_requested,
						Some(crate::shortcuts::Intent {
							channel: Id(20),
							kind: Shortcut::Favorite,
							on: true,
						})
					),
					"Copy Channel ID" => assert_eq!(h.copied, ["20"]),
					"Invite to Channel" => {
						assert_eq!(h.menu.invite_requested, Some((Id(10), Id(20))))
					}
					_ => {
						let (_, text) = h.frame(&ctx, vec![]);
						h.click(
							&ctx,
							text.iter()
								.find(|(label, _)| label == "Delete Channel")
								.unwrap()
								.1
								.center(),
							PointerButton::Primary,
						);
						assert_eq!(h.commands.len(), 1);
						assert!(matches!(
							&h.commands[0],
							Command::ChannelAction {
								channel: Id(20),
								action: Action::Delete,
								..
							}
						));
						h.state.generation += 1;
						h.frame(&ctx, vec![]);
						assert!(h.menu.dialog.is_none());
					}
				}
				// A fresh menu with unknown permissions never exposes administrative actions.
				egui::Popup::close_all(&ctx);
				h.state.permissions = Default::default();
				let (row, _) = h.frame(&ctx, vec![]);
				h.click(&ctx, row.rect.center(), PointerButton::Secondary);
				let (_, text) = h.frame(&ctx, vec![]);
				for hidden in [
					"Invite to Channel",
					"Edit Channel",
					"Duplicate Channel",
					"Create Channel",
					"Delete Channel",
				] {
					assert!(!text.iter().any(|(label, _)| label == hidden));
				}
			}
		}
	}
}
