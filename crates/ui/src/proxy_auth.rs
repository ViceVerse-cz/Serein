//! Proxy credentials for Settings > Network; saved only in the OS credential store.
use crate::design;
use zeroize::{Zeroize, Zeroizing};

pub struct Request {
	pub endpoint: String,
	pub credentials: Option<(Zeroizing<String>, Zeroizing<String>)>,
}
#[derive(Default)]
pub struct Form {
	username: Zeroizing<String>,
	password: Zeroizing<String>,
	pub request: Option<Request>,
	/// Fluent message ID of the last credential operation.
	pub status: Option<&'static str>,
	pub busy: bool,
	/// Credentials are saved for the applied proxy.
	pub saved: bool,
}
impl Form {
	pub fn clear_draft(&mut self) {
		self.username.zeroize();
		self.password.zeroize();
	}
	fn queue_save(&mut self, endpoint: &str) {
		self.request = Some(Request {
			endpoint: endpoint.into(),
			credentials: Some((self.username.clone(), self.password.clone())),
		});
	}

	/// `endpoint` is the applied proxy; editing is off until the typed URL has been applied.
	pub fn show(&mut self, ui: &mut egui::Ui, endpoint: Option<&str>) {
		let enabled = endpoint.is_some() && !self.busy;
		if endpoint.is_some_and(|url| url.starts_with("http://")) {
			design::hint(ui, "network-auth-plain-http");
		}
		ui.add_enabled_ui(enabled, |ui| {
			design::row(ui, "network-auth-username", None, |ui| {
				credential_input(ui, "network-auth-username", &mut self.username, false, 256);
			});
			design::row(ui, "network-auth-password", None, |ui| {
				credential_input(ui, "network-auth-password", &mut self.password, true, 1024);
			});
			ui.horizontal(|ui| {
				let save = crate::i18n::translate("network-auth-save");
				if design::button(ui, &save, design::ButtonKind::Outline).clicked()
					&& let Some(endpoint) = endpoint
				{
					self.queue_save(endpoint);
				}
				// Also offered after a failed load, so a broken entry can always be cleared.
				let remove = crate::i18n::translate("network-auth-remove");
				if design::button(ui, &remove, design::ButtonKind::Neutral).clicked()
					&& let Some(endpoint) = endpoint
				{
					self.clear_draft();
					self.request = Some(Request {
						endpoint: endpoint.into(),
						credentials: None,
					});
				}
			});
		});
		if endpoint.is_none() {
			design::hint(ui, "network-auth-apply-first");
		} else if let Some(status) = self.status {
			design::hint(ui, status);
		} else if self.saved {
			design::hint(ui, "network-auth-ready");
		}
	}
}

fn credential_input(
	ui: &mut egui::Ui,
	label: &str,
	value: &mut Zeroizing<String>,
	password: bool,
	limit: usize,
) -> egui::Id {
	let mut edit = egui::TextEdit::singleline(&mut **value)
		.align(egui::Align2::LEFT_CENTER)
		.id_salt(("host-proxy-credential", password))
		.password(password)
		.char_limit(limit)
		.desired_width(ui.available_width().min(260.0))
		.show(ui);
	// Password masking still records raw text in egui's persistent undo history.
	edit.state.clear_undoer();
	edit.state.store(ui.ctx(), edit.response.id);
	let id = edit.response.id;
	edit.response.response.widget_info(|| {
		egui::WidgetInfo::labeled(egui::Role::TextInput, true, crate::i18n::translate(label))
	});
	id
}
#[cfg(test)]
mod tests {
	use super::*;
	#[test]
	fn rejected_save_keeps_the_draft_until_host_acceptance() {
		let mut form = Form {
			username: Zeroizing::new("owner".into()),
			password: Zeroizing::new("synthetic-password".into()),
			..Default::default()
		};
		form.queue_save("http://not-yet-applied.invalid/");
		// The host rejects the request without starting credential IO.
		drop(form.request.take());
		assert_eq!(form.username.as_str(), "owner");
		assert_eq!(form.password.as_str(), "synthetic-password");
		form.queue_save("http://applied.invalid/");
		form.clear_draft();
		assert!(form.username.is_empty() && form.password.is_empty());
		let (username, password) = form.request.take().unwrap().credentials.unwrap();
		assert_eq!(username.as_str(), "owner");
		assert_eq!(password.as_str(), "synthetic-password");
	}

	#[test]
	fn clearing_password_cannot_restore_it_from_widget_undo_history() {
		let ctx = egui::Context::default();
		let mut password = Zeroizing::new("synthetic-password".into());
		let mut id = None;
		let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
			id = Some(credential_input(
				ui,
				"network-auth-password",
				&mut password,
				true,
				1024,
			));
		});
		output.textures_delta.clear();
		password.zeroize();
		let state = egui::text_edit::TextEditState::load(&ctx, id.unwrap()).unwrap();
		let current = (
			egui::text::CCursorRange::one(egui::text::CCursor::new(0)),
			String::new(),
		);
		assert!(!state.undoer().has_undo(&current));
		assert!(password.is_empty());
	}
}
