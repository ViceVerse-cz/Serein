//! Per-server privacy: the account's privacy lists for one server, written one switch at a time.
use crate::{dialog, i18n::translate, icons};
use client_core::{Command, State};
use model::{Id, messaging_permissions::Change};

#[derive(Default)]
pub(super) struct Editor {
	requested: bool,
	/// A reload (on open or retry) is in flight, so the spinner reads as loading, not saving.
	loading: bool,
}
impl Editor {
	pub fn show(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		guild: Id,
		name: &str,
		commands: &mut Vec<Command>,
	) -> bool {
		let settings = &state.messaging_permissions;
		if settings.snapshot.is_none() && !settings.pending && settings.error.is_none() {
			self.requested = false;
		}
		// Refresh on open even with a cached snapshot, so settings changed elsewhere show up.
		if !self.requested && !settings.pending {
			if let Some(command) = state.request_messaging_permissions() {
				commands.push(command);
				self.loading = true;
			}
			self.requested = true;
		}
		let pending = state.messaging_permissions.pending;
		self.loading &= pending;
		let loading = self.loading;
		let mut change = None;
		let mut retry = false;
		let mut close = false;
		let response =
			dialog::Dialog::new("server-privacy-settings", translate("server-privacy-title"))
				.subtitle(name)
				.icon(icons::Icon::Lock)
				.width(440.0)
				.show(ctx, |d| {
					d.content(|ui| {
						ui.spacing_mut().item_spacing.y = 10.0;
						let snapshot = state.messaging_permissions.snapshot.as_ref();
						ui.add_enabled_ui(snapshot.is_some() && !pending, |ui| {
							let allow = snapshot.is_none_or(|s| s.allow_dms(Some(guild)));
							let filter = snapshot.is_none_or(|s| s.filter_requests(Some(guild)));
							let share = snapshot.is_none_or(|s| s.share_activity(guild));
							let joining = snapshot.is_none_or(|s| s.activity_joining(guild));
							let mut value = allow;
							if crate::design::switch(
								ui,
								"server-privacy-dms",
								Some("server-privacy-dms-detail"),
								&mut value,
							)
							.changed()
							{
								change = Some(Change::AllowGuildDms(guild, value));
							}
							// Requests only filter DMs, so they wait until DMs are allowed.
							ui.add_enabled_ui(allow, |ui| {
								let mut value = filter;
								if crate::design::switch(
									ui,
									"server-privacy-requests",
									Some("server-privacy-requests-detail"),
									&mut value,
								)
								.changed()
								{
									change = Some(Change::FilterGuildRequests(guild, value));
								}
							});
							let mut value = share;
							if crate::design::switch(
								ui,
								"server-privacy-activity",
								Some("server-privacy-activity-detail"),
								&mut value,
							)
							.changed()
							{
								change = Some(Change::ShareGuildActivity(guild, value));
							}
							let mut value = joining;
							if crate::design::switch(
								ui,
								"server-privacy-joining",
								Some("server-privacy-joining-detail"),
								&mut value,
							)
							.changed()
							{
								change = Some(Change::GuildActivityJoining(guild, value));
							}
						});
						if pending {
							ui.horizontal(|ui| {
								ui.add(egui::Spinner::new().size(14.0));
								dialog::hint(
									ui,
									if snapshot.is_some() && !loading {
										"messaging-permissions-messaging-permissions-settings-saving"
									} else {
										"messaging-permissions-messaging-permissions-settings-loading-your-preferences"
									},
								);
							});
						}
						if let Some(error) = state.messaging_permissions.error {
							dialog::notice(ui, dialog::Level::Error, error.label());
							retry = !pending
								&& crate::design::text_action(
									ui,
									&translate(
										"messaging-permissions-messaging-permissions-settings-try-again",
									),
								)
								.clicked();
						}
						if state.demo {
							dialog::hint(ui, "server-menu-show-offline-preview-no-server-changes");
						}
					});
					d.footer(|ui| {
						close = dialog::action(ui, "server-privacy-done", dialog::Action::Primary)
							.clicked();
					});
				});
		// Retry reloads the server's state rather than repeating a write that may have landed.
		if retry && let Some(command) = state.request_messaging_permissions() {
			commands.push(command);
			self.requested = true;
			self.loading = true;
		}
		if let Some(change) = change
			&& let Some(command) = state.update_messaging_permissions(change)
		{
			commands.push(command);
		}
		close || response.close
	}
}
