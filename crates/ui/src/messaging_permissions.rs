//! Account messaging preferences in the existing settings shell.
use crate::{MessagingUi, design};
use client_core::{Command, State};
use egui::RichText;
use model::{
	Id,
	messaging_permissions::{Change, MAX_GUILDS},
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Tab {
	#[default]
	Spam,
	DirectMessages,
	FriendRequests,
	ConnectedGames,
}
impl Tab {
	pub const ALL: [Self; 4] = [
		Self::Spam,
		Self::DirectMessages,
		Self::FriendRequests,
		Self::ConnectedGames,
	];
	pub fn label(self) -> &'static str {
		match self {
			Self::Spam => "messaging-permissions-tab-spam",
			Self::DirectMessages => "messaging-permissions-tab-direct-messages",
			Self::FriendRequests => "messaging-permissions-tab-friend-requests",
			Self::ConnectedGames => "messaging-permissions-tab-connected-games",
		}
	}
	fn heading(self) -> &'static str {
		match self {
			Self::Spam => "messaging-permissions-heading-spam",
			Self::DirectMessages => "messaging-permissions-heading-direct-messages",
			Self::FriendRequests => "messaging-permissions-heading-friend-requests",
			Self::ConnectedGames => "messaging-permissions-heading-connected-games",
		}
	}
}
#[derive(Default)]
pub(super) struct Navigation {
	pub active: Tab,
	pub jump: Option<Tab>,
	pub requested: bool,
	generation: u64,
	guild: Option<Id>,
}
impl Navigation {
	fn heading(&mut self, ui: &mut egui::Ui, tab: Tab) {
		if tab != Tab::Spam {
			ui.add_space(12.0);
		}
		let heading = ui.label(design::eyebrow(
			ui,
			crate::i18n::translate_if_key(tab.heading()),
			design::palette(ui).muted,
		));
		if heading.rect.top() <= ui.clip_rect().top() + 28.0 {
			self.active = tab;
		}
		if self.jump == Some(tab) {
			ui.scroll_to_rect(heading.rect.expand(8.0), Some(egui::Align::Min));
			self.jump = None;
		}
	}
}
fn toggle(ui: &mut egui::Ui, label: &str, detail: Option<&str>, mut value: bool) -> Option<bool> {
	design::switch(ui, label, detail, &mut value)
		.changed()
		.then_some(value)
}
fn detail(ui: &mut egui::Ui, text: &str) {
	ui.label(
		RichText::new(crate::i18n::translate_if_key(text))
			.size(13.0)
			.color(design::palette(ui).muted),
	);
}
const SPAM_FILTERS: [(u32, &str, Option<&str>); 3] = [
	(3, "messaging-permissions-spam-all", None),
	(
		2,
		"messaging-permissions-spam-non-friends",
		Some("messaging-permissions-spam-recommended"),
	),
	(1, "messaging-permissions-spam-off", None),
];
const ALLOW_DMS: &str = "messaging-permissions-allow-other-member-dms";
const FILTER_REQUESTS: (&str, &str) = (
	"messaging-permissions-filter-unknown-members",
	"messaging-permissions-filter-unknown-members-description",
);
const GUILD_PICKER_WIDTH: f32 = 260.0;

fn spam_heading(ui: &mut egui::Ui) {
	design::section(
		ui,
		&crate::i18n::translate(
			"messaging-permissions-messaging-permissions-settings-automatically-filter-suspected-spam-messages",
		),
		Some(&crate::i18n::translate(
			"messaging-permissions-messaging-permissions-settings-discord-can-filter-out-some-messages-that-contain-spam-these",
		)),
	);
}

/// The spam and DM cards while the preferences load: their real headings and titles, with
/// the choices, server picker and switches stood in for at their loaded sizes.
fn pending_cards(ui: &mut egui::Ui, nav: &mut Navigation) {
	use crate::skeleton::form as pending;
	let mut label = crate::i18n::translate(
		"messaging-permissions-messaging-permissions-settings-loading-your-preferences",
	);
	nav.heading(ui, Tab::Spam);
	design::card(ui, |ui| {
		spam_heading(ui);
		for (_, title, detail) in SPAM_FILTERS {
			pending::radio(
				ui,
				&std::mem::take(&mut label),
				&crate::i18n::translate(title),
				detail.map(crate::i18n::translate).as_deref(),
			);
		}
	});
	nav.heading(ui, Tab::DirectMessages);
	design::card(ui, |ui| {
		design::row(
			ui,
			"messaging-permissions-messaging-permissions-settings-server",
			Some(
				"messaging-permissions-messaging-permissions-settings-changes-apply-to-all-current-servers-and-set-the-default",
			),
			|ui| {
				let width = ui.available_width().min(GUILD_PICKER_WIDTH);
				pending::controls(ui, "", &[width], design::SELECT_HEIGHT);
			},
		);
		design::card_divider(ui);
		pending::switch(ui, "", &crate::i18n::translate(ALLOW_DMS), None);
		design::card_divider(ui);
		pending::switch(
			ui,
			"",
			&crate::i18n::translate(FILTER_REQUESTS.0),
			Some(&crate::i18n::translate(FILTER_REQUESTS.1)),
		);
	});
}
impl MessagingUi {
	pub(super) fn messaging_permissions_settings(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let nav = &mut self.settings.messaging_permissions;
		if nav.generation != state.generation {
			*nav = Navigation {
				generation: state.generation,
				..Default::default()
			};
		}
		if state.messaging_permissions.snapshot.is_none()
			&& !state.messaging_permissions.pending
			&& state.messaging_permissions.error.is_none()
		{
			nav.requested = false;
		}
		if !nav.requested && !state.messaging_permissions.pending {
			if let Some(command) = state.request_messaging_permissions() {
				commands.push(command);
			}
			nav.requested = true;
		}
		if nav
			.guild
			.is_some_and(|id| !state.guilds.iter().any(|guild| guild.id == id))
		{
			nav.guild = None;
		}
		if ui.available_width() < 500.0 {
			ui.horizontal_wrapped(|ui| {
				for tab in Tab::ALL {
					if ui
						.selectable_label(
							nav.active == tab,
							crate::i18n::translate_if_key(tab.label()),
						)
						.clicked()
					{
						nav.jump = Some(tab);
					}
				}
			});
		}
		let busy = state.messaging_permissions.pending;
		// Saving keeps its status line; the first load is sketched where the settings go.
		if busy && state.messaging_permissions.snapshot.is_some() {
			ui.horizontal(|ui| {
				ui.add(egui::Spinner::new().size(14.0));
				detail(
					ui,
					"messaging-permissions-messaging-permissions-settings-saving",
				);
			});
		}
		if let Some(error) = state.messaging_permissions.error {
			design::notice(ui, design::Level::Error, error.label());
			if !busy
				&& design::text_action(
					ui,
					&crate::i18n::translate(
						"messaging-permissions-messaging-permissions-settings-try-again",
					),
				)
				.clicked()
			{
				nav.requested = false;
			}
		}
		let Some(settings) = state.messaging_permissions.snapshot.as_ref() else {
			if busy {
				pending_cards(ui, nav);
			}
			return;
		};
		let mut change = None;
		ui.add_enabled_ui(!busy, |ui| {
			nav.heading(ui, Tab::Spam);
			design::card(ui, |ui| {
				spam_heading(ui);
				for (value, label, hint) in SPAM_FILTERS {
					let selected = settings.spam_filter == value || (settings.spam_filter == 0 && value == 2);
					if design::radio_row(ui, selected, label, hint).clicked() && !selected {
						change = Some(Change::SpamFilter(value));
					}
				}
				if settings.spam_filter > 3 {
					design::hint(ui, &crate::i18n::translate("messaging-permissions-messaging-permissions-settings-your-account-uses-a-custom-spam-filter-setting-select-an"));
				}
			});

			nav.heading(ui, Tab::DirectMessages);
			design::card(ui, |ui| {
				let label = nav
					.guild
					.and_then(|id| state.guilds.iter().find(|guild| guild.id == id))
					.map_or_else(
						|| crate::i18n::translate("messaging-permissions-messaging-permissions-settings-all-servers"),
						|guild| guild.name.clone(),
					);
				let allow = settings.allow_dms(nav.guild);
				let filter = settings.filter_requests(nav.guild);
				let all = nav.guild.is_none();
				let mixed = all && state.guilds.iter().any(|guild| settings.allow_dms(Some(guild.id)) != allow || settings.filter_requests(Some(guild.id)) != filter);
				design::row(
					ui,
					"messaging-permissions-messaging-permissions-settings-server",
					Some(if mixed {
						"messaging-permissions-messaging-permissions-settings-some-servers-have-different-preferences-choose-a-server-to-review"
					} else if all {
						"messaging-permissions-messaging-permissions-settings-changes-apply-to-all-current-servers-and-set-the-default"
					} else {
						"messaging-permissions-messaging-permissions-settings-changes-apply-to-this-server-only"
					}),
					|ui| {
						crate::design::Select::from_id_salt("messaging-permissions-guild")
							.selected_text(label)
							.width(ui.available_width().min(GUILD_PICKER_WIDTH))
							.height(280.0)
							.show_ui(ui, |ui| {
								ui.selectable_value(
									&mut nav.guild,
									None,
									crate::i18n::translate("messaging-permissions-messaging-permissions-settings-all-servers"),
								);
								for guild in &state.guilds {
									ui.selectable_value(&mut nav.guild, Some(guild.id), &guild.name);
								}
							});
					},
				);
				design::card_divider(ui);
				ui.add_enabled_ui(!all || state.guilds.len() <= MAX_GUILDS, |ui| {
					if let Some(enabled) = toggle(ui, ALLOW_DMS, None, allow) {
						change = Some(match nav.guild {
							Some(id) => Change::AllowGuildDms(id, enabled),
							None => Change::AllowAllDms { guilds: state.guilds.iter().map(|guild| guild.id).collect(), enabled },
						});
					}
					design::card_divider(ui);
					if let Some(enabled) = toggle(ui, FILTER_REQUESTS.0, Some(FILTER_REQUESTS.1), filter) {
						change = Some(match nav.guild {
							Some(id) => Change::FilterGuildRequests(id, enabled),
							None => Change::FilterAllRequests { guilds: state.guilds.iter().map(|guild| guild.id).collect(), enabled },
						});
					}
				});
				if all && state.guilds.len() > MAX_GUILDS {
					design::hint(ui, &crate::i18n::translate("messaging-permissions-messaging-permissions-settings-there-are-too-many-servers-to-update-together-choose-an"));
				}
			});

			nav.heading(ui, Tab::FriendRequests);
			design::card(ui, |ui| {
				design::section(ui, &crate::i18n::translate("messaging-permissions-messaging-permissions-settings-allow-friend-requests-from"), Some(&crate::i18n::translate("messaging-permissions-messaging-permissions-settings-control-who-can-send-you-friend-requests-and-how-they")));
				for (label, bit, make, description) in [
					("messaging-permissions-friend-everyone", 8, Change::Everyone as fn(bool) -> Change, None),
					("messaging-permissions-friend-friends-of-friends", 2, Change::FriendsOfFriends, None),
					("server-admin-members-server-members", 4, Change::ServerMembers, Some("messaging-permissions-friend-server-members-description")),
				] {
					if let Some(value) = toggle(ui, label, description, settings.friend_source_flags & bit != 0) {
						change = Some(make(value));
					}
				}
				design::card_divider(ui);
				if let Some(value) = toggle(ui, "messaging-permissions-personalized-messages", Some("messaging-permissions-personalized-messages-description"), settings.personalized_requests) {
					change = Some(Change::PersonalizedRequests(value));
				}
			});

			nav.heading(ui, Tab::ConnectedGames);
			design::card(ui, |ui| {
				design::hint(ui, &crate::i18n::translate("messaging-permissions-messaging-permissions-settings-settings-for-games-that-use-discord-to-power-their-social"));
				ui.add_space(4.0);
				if let Some(value) = toggle(ui, "messaging-permissions-game-friend-dms", Some("messaging-permissions-game-friend-dms-description"), settings.game_friend_dms) {
					change = Some(Change::GameFriendDms(value));
				}
				design::card_divider(ui);
				design::section(ui, &crate::i18n::translate("messaging-permissions-messaging-permissions-settings-show-direct-messages-in-games"), Some(&crate::i18n::translate("messaging-permissions-messaging-permissions-settings-read-and-respond-to-dms-directly-from-in-game-chats")));
				for (value, label) in [(1, "messaging-permissions-game-dms-all"), (2, "messaging-permissions-game-dms-same-game"), (3, "messaging-permissions-game-dms-off")] {
					let selected = settings.game_dms == value || (settings.game_dms == 0 && value == 1);
					if design::radio_row(ui, selected, label, None).clicked() && !selected {
						change = Some(Change::GameDms(value));
					}
				}
				if settings.game_dms > 3 {
					design::hint(ui, &crate::i18n::translate("messaging-permissions-messaging-permissions-settings-your-account-uses-a-custom-in-game-dm-setting-select"));
				}
			});
		});
		if let Some(change) = change
			&& let Some(command) = state.update_messaging_permissions(change)
		{
			commands.push(command);
		}
	}
}
