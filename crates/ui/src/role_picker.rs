//! The one list of toggleable roles: a member's Roles submenu, the profile card's add button
//! and the server's Members page all show it.
use crate::menu;
use egui::Color32;
use model::{Id, permissions::Role};

/// Lists this long get a filter field.
const SEARCH_FROM: usize = 9;
const LIST_HEIGHT: f32 = 306.0;

/// Fallback for roles without a colour, as Discord paints them.
const UNCOLORED: Color32 = Color32::from_rgb(153, 170, 181);

/// A role's dot colour.
pub fn color(rgb: u32) -> Color32 {
	if rgb == 0 {
		UNCOLORED
	} else {
		Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
	}
}

/// Rows of `(role, held)`, highest first; returns the role toggled and its new state. The
/// caller's popup should stay open on clicks so several roles can change in one go.
pub fn show<'a>(
	ui: &mut egui::Ui,
	roles: impl Iterator<Item = (&'a Role, bool)>,
	enabled: bool,
) -> Option<(Id, bool)> {
	let mut roles: Vec<_> = roles.collect();
	roles.sort_by(|(a, _), (b, _)| b.cmp_hierarchy(a));
	let query = ui.scope_id().with("role-filter");
	let mut text = ui
		.data(|data| data.get_temp::<String>(query))
		.unwrap_or_default();
	if roles.len() >= SEARCH_FROM {
		if menu::filter(ui, &mut text, "role-picker-search").changed() {
			ui.data_mut(|data| data.insert_temp(query, text.clone()));
		}
		let wanted = text.trim().to_lowercase();
		roles.retain(|(role, _)| role.name.to_lowercase().contains(&wanted));
		if roles.is_empty() {
			menu::note(ui, crate::i18n::translate("role-picker-none"));
		}
	}
	let mut toggled = None;
	egui::ScrollArea::vertical()
		.id_salt("role-picker")
		.max_height(LIST_HEIGHT)
		.show(ui, |ui| {
			for (role, held) in roles {
				let row = menu::Item::new(&role.name)
					.dot(color(role.color))
					.checked(held)
					.enabled(enabled);
				if ui.push_id(role.id, |ui| ui.add(row)).inner.clicked() {
					toggled = Some((role.id, !held));
				}
			}
		});
	toggled
}

/// Shows the list as a dropdown of `button` that stays open while roles are toggled.
pub fn dropdown<'a>(
	button: &egui::Response,
	id: egui::Id,
	roles: impl Iterator<Item = (&'a Role, bool)>,
	enabled: bool,
) -> Option<(Id, bool)> {
	menu::show(
		egui::Popup::menu(button)
			.id(id)
			.gap(6.0)
			.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside),
		|ui| show(ui, roles, enabled),
	)
	.and_then(|shown| shown.inner)
}
