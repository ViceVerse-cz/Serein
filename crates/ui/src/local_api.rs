//! Settings group and desktop-facing state for the opt-in local API (`docs/local-api.md`).
//! The desktop owns the listener and the access key; this group only shows and requests.
use crate::{
	MessagingUi, design,
	i18n::{translate, translate_args},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalApiState {
	#[default]
	Off,
	Starting,
	Listening,
	/// The address could not be bound; the desktop keeps retrying.
	Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LocalApiKey {
	#[default]
	Pending,
	/// A new key is in force and the credential store has not answered yet.
	Saving,
	/// Kept in the OS credential store.
	Saved,
	/// No credential store took it, so it lasts until Serein closes.
	SessionOnly,
	/// Like `SessionOnly`, and the credential store could not be cleared either, so it may
	/// still hold an earlier key. Device preferences no longer name that key, so it is not
	/// loaded once they are saved. Also reported with no key in force, for a switch-off that
	/// could not remove the stored key.
	Stale,
}

/// What the desktop's listener reports.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LocalApiStatus {
	pub state: LocalApiState,
	/// The pipe or socket path apps open.
	pub endpoint: String,
	/// The name each connected app gave itself; empty when it gave none.
	pub clients: Vec<String>,
	pub key: LocalApiKey,
	/// Names the key the credential store is confirmed to hold, without revealing it. The
	/// desktop keeps it in device preferences; meaningless while `key` is `Pending`.
	pub key_id: Option<String>,
}

/// A key action for the desktop, which holds the key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalApiRequest {
	CopyKey,
	ResetKey,
}

impl MessagingUi {
	/// The Data & Privacy group: both opt-ins, then the connection details while it is on.
	pub(crate) fn local_api_settings(&mut self, ui: &mut egui::Ui) {
		design::group(ui, "settings-local-api", |ui| {
			design::switch(
				ui,
				"settings-local-api-enable",
				Some("settings-local-api-enable-description"),
				&mut self.local_api,
			);
			design::card_divider(ui);
			ui.add_enabled_ui(self.local_api, |ui| {
				design::switch(
					ui,
					"settings-local-api-control",
					Some("settings-local-api-control-description"),
					&mut self.local_api_control,
				);
			});
			design::card_divider(ui);
			if self.local_api {
				self.local_api_connection(ui);
				design::card_divider(ui);
			}
			// A reset holds across a restart once either the credential store or the device
			// preferences are written. Here neither was, so the owner is told.
			if self.local_api_revocation_unsaved {
				design::notice(
					ui,
					design::Level::Warning,
					&translate("settings-local-api-revocation-unsaved"),
				);
				design::card_divider(ui);
			}
			design::hint(ui, "settings-local-api-security-detail");
		});
	}

	fn local_api_connection(&mut self, ui: &mut egui::Ui) {
		let now = ui.input(|input| input.time);
		let copied = self.local_api_copied.filter(|(_, until)| *until > now);
		let mut copy = None;
		let status = &self.local_api_status;
		let (title, detail) = match status.state {
			LocalApiState::Off | LocalApiState::Starting => {
				("settings-local-api-starting", String::new())
			}
			LocalApiState::Unavailable => (
				"settings-local-api-unavailable",
				translate("settings-local-api-unavailable-detail"),
			),
			LocalApiState::Listening if status.clients.is_empty() => (
				"settings-local-api-listening",
				translate("settings-local-api-no-apps"),
			),
			LocalApiState::Listening => {
				let unnamed = translate("settings-local-api-unnamed-app");
				let apps = status
					.clients
					.iter()
					.map(|name| {
						if name.is_empty() {
							unnamed.as_str()
						} else {
							name.as_str()
						}
					})
					.collect::<Vec<_>>()
					.join(", ");
				(
					"settings-local-api-listening",
					translate_args("settings-local-api-connected", &[("apps", &apps)]),
				)
			}
		};
		let copy_label = |key: bool, label: &str| {
			translate(if copied.is_some_and(|(of_key, _)| of_key == key) {
				"updates-update-settings-copied"
			} else {
				label
			})
		};
		design::row(
			ui,
			title,
			(!detail.is_empty()).then_some(detail.as_str()),
			|_| {},
		);
		design::card_divider(ui);
		design::row(
			ui,
			"settings-local-api-endpoint",
			Some(&status.endpoint),
			|ui| {
				let label = copy_label(false, "updates-update-settings-copy");
				if design::button(ui, &label, design::ButtonKind::Outline).clicked() {
					ui.ctx().copy_text(status.endpoint.clone());
					copy = Some(false);
				}
			},
		);
		design::card_divider(ui);
		design::row(
			ui,
			"settings-local-api-key",
			Some(match status.key {
				LocalApiKey::SessionOnly => "settings-local-api-key-session",
				// Until the endpoint is this instance's, no key is in force to describe.
				LocalApiKey::Stale if status.state == LocalApiState::Listening => {
					"settings-local-api-key-revoked"
				}
				// In the keyring, but the next launch only loads a key the preferences name.
				LocalApiKey::Saved if self.local_api_key_unrecorded => {
					"settings-local-api-key-unrecorded"
				}
				LocalApiKey::Pending
				| LocalApiKey::Saving
				| LocalApiKey::Saved
				| LocalApiKey::Stale => "settings-local-api-key-description",
			}),
			|ui| {
				// There is a key to copy only once the endpoint is this instance's: the
				// stored key is not read before.
				let ready =
					status.key != LocalApiKey::Pending && status.state == LocalApiState::Listening;
				ui.add_enabled_ui(ready, |ui| {
					let label = copy_label(true, "settings-local-api-copy-key");
					if design::button(ui, &label, design::ButtonKind::Outline).clicked() {
						self.local_api_request = Some(LocalApiRequest::CopyKey);
						copy = Some(true);
					}
					let label = translate("settings-local-api-reset-key");
					if design::button(ui, &label, design::ButtonKind::Outline).clicked() {
						self.local_api_request = Some(LocalApiRequest::ResetKey);
					}
				});
			},
		);
		if let Some(key) = copy {
			self.local_api_copied = Some((key, now + 2.5));
			ui.ctx()
				.request_repaint_after(std::time::Duration::from_secs(3));
		}
	}
}
