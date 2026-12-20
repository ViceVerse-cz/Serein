//! Server nickname editor opened from another member's context menu.
use client_core::{Command, State};
use model::{Id, User, server_admin::Action};

/// Discord's longest server nickname, in characters.
const MAX_CHARS: usize = 32;

struct Target {
	guild: Id,
	user: User,
	name: String,
	/// The nickname when the editor opened, so Undo can bring it back.
	original: String,
	generation: u64,
}

#[derive(Default)]
pub(super) struct MemberNickname {
	target: Option<Target>,
	/// A request is in flight; its result closes the dialog or becomes `error`.
	submitted: bool,
	error: Option<&'static str>,
	/// The last request may have applied despite its failure, so this dialog must not
	/// repeat it; only a new editor opened from the menu may.
	uncertain: bool,
}

/// The member's nickname in the live list or in member search results, or empty when it is
/// unknown or unset. A member who is listed with no nickname counts as found, so a stale
/// search row cannot resurrect a nickname that was already cleared.
fn current_nick(state: &State, guild: Id, user: Id) -> String {
	let listed = state
		.members
		.as_ref()
		.filter(|list| list.guild == Some(guild))
		.and_then(|list| {
			list.slots.iter().flatten().find_map(|slot| match slot {
				model::MemberSlot::Person(member) if member.user.id == user => {
					Some(member.nick.clone())
				}
				_ => None,
			})
		});
	listed
		.or_else(|| {
			state
				.member_search
				.iter()
				.filter(|view| {
					view.request
						.as_ref()
						.is_some_and(|request| request.guild == guild)
				})
				.flat_map(|view| &view.rows)
				.find(|member| member.user.id == user)
				.map(|member| member.nick.clone())
		})
		.or_else(|| {
			// A voice-only member can be authorized from the roster without either list.
			state
				.voice
				.roster
				.iter()
				.find(|entry| entry.guild == guild && entry.participant.user == user)
				.and_then(|entry| entry.member.as_ref())
				.map(|member| member.nick.clone())
		})
		.flatten()
		.unwrap_or_default()
}

impl MemberNickname {
	pub fn open(&mut self, guild: Id, user: User, state: &State) {
		if self.submitted {
			return;
		}
		let name = current_nick(state, guild, user.id);
		*self = Self {
			target: Some(Target {
				guild,
				user,
				original: name.clone(),
				name,
				generation: state.generation,
			}),
			..Self::default()
		};
	}
	/// `settings_open` leaves the shared administration state to Server Settings.
	pub fn show(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
		settings_open: bool,
	) {
		if self.submitted && !state.server_admin.pending {
			self.submitted = false;
			self.error = state.server_admin.error;
			self.uncertain = state.server_admin.needs_refresh;
			// The failure and its retry block are kept here, so release the shared state.
			state.server_admin.consume_unconfirmed_nickname();
			if !settings_open {
				state.close_server_admin();
			}
			if self.error.is_none() {
				self.target = None;
			}
		}
		let Some(target) = &mut self.target else {
			return;
		};
		if target.generation != state.generation {
			*self = Self::default();
			return;
		}
		let guild = target.guild;
		// Discord trims nicknames, and an empty one clears the nickname.
		let action = Action::SetNickname {
			user: target.user.id,
			nick: target.name.trim().to_owned(),
		};
		let changed = target.name.trim() != target.original;
		let ready = changed
			&& !self.submitted
			&& !self.uncertain
			&& !state.server_admin.pending
			&& !state.server_admin.needs_refresh
			&& !state.server_settings.saving
			&& target.name.chars().count() <= MAX_CHARS
			&& (state.demo
				|| (state.gateway_connected
					&& state.auth == client_core::auth::AuthState::Authenticated))
			&& state.server_admin_action_allowed(guild, &action);
		let error = self.error;
		let name = &mut target.name;
		let original = &target.original;
		let (mut confirmed, mut cancelled) = (false, false);
		let response = crate::dialog::Dialog::new(
			"member-nickname",
			crate::i18n::translate("server-admin-member-menu-change-nickname"),
		)
		.width(440.0)
		.show(ctx, |d| {
			d.content(|ui| {
				ui.spacing_mut().item_spacing.y = 10.0;
				let label = crate::dialog::label(ui, "server-admin-dialog-nickname");
				crate::dialog::input(
					ui,
					egui::TextEdit::singleline(name)
						.align(egui::Align2::LEFT_CENTER)
						.hint_text(crate::i18n::translate(
							"server-admin-dialog-use-their-username",
						))
						.char_limit(MAX_CHARS),
				)
				.labelled_by(label.id);
				crate::dialog::hint(ui, "server-admin-dialog-leave-blank-to-use-their-username");
				ui.horizontal(|ui| {
					// Undo returns to the nickname the editor opened with; the other button
					// empties the field, which makes Discord show the member's username.
					let undo = egui::Button::new(crate::i18n::translate("profile-edit-form-undo"));
					if ui.add_enabled(*name != *original, undo.small()).clicked() {
						name.clone_from(original);
					}
					let username = egui::Button::new(crate::i18n::translate(
						"server-admin-dialog-use-their-username",
					));
					if ui.add_enabled(!name.is_empty(), username.small()).clicked() {
						name.clear();
					}
				});
				if let Some(error) = error {
					crate::dialog::notice(ui, crate::dialog::Level::Error, error);
				}
			});
			d.footer(|ui| {
				ui.add_enabled_ui(ready, |ui| {
					confirmed = crate::dialog::action(
						ui,
						"server-admin-dialog-save",
						crate::dialog::Action::Primary,
					)
					.clicked();
				});
				cancelled = crate::dialog::action(
					ui,
					"server-admin-dialog-cancel",
					crate::dialog::Action::Neutral,
				)
				.clicked();
			});
		});
		// Rebuild from the field after this frame's edits: a same-frame edit + Save must send
		// the displayed value, not the pre-edit one captured above.
		let action = Action::SetNickname {
			user: target.user.id,
			nick: target.name.trim().to_owned(),
		};
		let submitted_ok = confirmed
			&& target.name.chars().count() <= MAX_CHARS
			&& target.name.trim() != target.original
			&& !self.submitted
			&& !self.uncertain
			&& !state.server_admin.pending
			&& !state.server_admin.needs_refresh
			&& !state.server_settings.saving
			&& state.server_admin_action_allowed(guild, &action);
		if submitted_ok && let Some(command) = state.request_server_admin(guild, action) {
			commands.push(command);
			self.submitted = true;
			self.error = None;
		} else if (cancelled || response.close) && !self.submitted {
			*self = Self::default();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_owner_may_rename_a_roster_member_without_server_settings() {
		let (state, mika) = crate::moderation::tests::owned_server_with_member();
		let rename = Action::SetNickname {
			user: mika.id,
			nick: "Mika".into(),
		};
		assert!(state.can_edit_guild_nickname(Id(10), mika.id));
		assert!(state.server_admin_action_allowed(Id(10), &rename));
	}

	#[test]
	fn the_editor_starts_from_the_listed_nickname() {
		let (mut state, mika) = crate::moderation::tests::owned_server_with_member();
		let Some(list) = &mut state.members else {
			panic!("the member list is loaded");
		};
		if let Some(Some(model::MemberSlot::Person(member))) = list.slots.first_mut() {
			member.nick = Some("Miki".into());
		}
		let mut editor = MemberNickname::default();
		editor.open(Id(10), mika, &state);
		let target = editor.target.as_ref().expect("the editor is open");
		assert_eq!(
			(target.name.as_str(), target.original.as_str()),
			("Miki", "Miki")
		);
	}

	#[test]
	fn nicknames_over_the_limit_are_not_valid_requests() {
		let long = Action::SetNickname {
			user: Id(77),
			nick: "x".repeat(MAX_CHARS + 1),
		};
		assert!(!long.valid());
	}
}
