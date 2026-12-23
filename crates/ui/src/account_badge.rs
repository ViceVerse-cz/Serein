//! One compact, theme-aware account name/badge row for chat and people.
use crate::{design, icons};
use egui::{Color32, Response, Sense, Ui, vec2};
use model::User;

const OWNER_BADGE_SIZE: f32 = 14.0;
pub(super) const OWNER_CROWN_COLOR: Color32 = Color32::from_rgb(0xf5, 0xc5, 0x42);

fn paint_owner_crown(painter: &egui::Painter, rect: egui::Rect) {
	let point = |x: f32, y: f32| {
		egui::pos2(
			rect.left() + x / 14.0 * rect.width(),
			rect.top() + y / 14.0 * rect.height(),
		)
	};
	let shape = |points: &[(f32, f32)]| {
		egui::Shape::convex_polygon(
			points.iter().map(|&(x, y)| point(x, y)).collect(),
			OWNER_CROWN_COLOR,
			egui::Stroke::NONE,
		)
	};
	// One flat silhouette: rounded band and three simple spikes with soft tips.
	painter.rect_filled(
		egui::Rect::from_min_max(point(1.6, 8.8), point(12.4, 12.0)),
		1.4,
		OWNER_CROWN_COLOR,
	);
	let tip_radius = 1.2 * rect.width() / 14.0;
	for (base_left, tip, base_right) in [
		((1.6, 9.4), (1.4, 4.0), (4.9, 9.4)),
		((4.3, 9.4), (7.0, 2.0), (9.7, 9.4)),
		((9.1, 9.4), (12.6, 4.0), (12.4, 9.4)),
	] {
		painter.add(shape(&[base_left, tip, base_right]));
		painter.circle_filled(point(tip.0, tip.1), tip_radius, OWNER_CROWN_COLOR);
	}
}

#[derive(Clone, Copy)]
pub(super) enum OwnerBadge {
	Server,
	GroupDm,
}

impl OwnerBadge {
	pub(super) fn label(self) -> String {
		crate::i18n::translate(match self {
			Self::Server => "owner-badge-server",
			Self::GroupDm => "owner-badge-group-dm",
		})
	}
}

pub(super) fn owner_badge(
	state: &client_core::State,
	channel: model::Id,
	user: model::Id,
) -> Option<OwnerBadge> {
	let channel = state.channel(channel)?;
	if let Some(guild) = channel.guild {
		(state
			.permissions
			.guilds
			.get(&guild)
			.and_then(|guild| guild.owner)
			== Some(user))
		.then_some(OwnerBadge::Server)
	} else if channel.kind == 3 && channel.owner == Some(user) {
		Some(OwnerBadge::GroupDm)
	} else {
		None
	}
}

pub(super) fn name(
	ui: &mut Ui,
	user: &User,
	name: &str,
	size: f32,
	color: (Color32, Option<model::server_roles::Colors>, Color32),
	sense: Sense,
	trailing: f32,
) -> Response {
	name_with_owner(ui, user, name, size, color, sense, trailing, None)
}

#[allow(clippy::too_many_arguments)] // Layout, colour and badging inputs of one name row.
pub(super) fn name_with_owner(
	ui: &mut Ui,
	user: &User,
	name: &str,
	size: f32,
	color: (Color32, Option<model::server_roles::Colors>, Color32),
	sense: Sense,
	trailing: f32,
	owner: Option<OwnerBadge>,
) -> Response {
	let colors = design::palette(ui);
	let account_label = user.account_label();
	let verified = user.kind == model::AccountKind::VerifiedBot;
	let badge = account_label.map(|text| {
		let key = match text {
			"APP" => "account-badge-app",
			_ => "account-badge-webhook",
		};
		ui.painter().layout_no_wrap(
			crate::i18n::translate_if_key(key),
			egui::FontId::new(
				10.0,
				design::ink_family(
					ui,
					design::Weight::Regular,
					colors.accent_text,
					colors.accent,
				),
			),
			colors.accent_text,
		)
	});
	let owner_reserve = owner.map_or(0.0, |_| OWNER_BADGE_SIZE + ui.spacing().item_spacing.x);
	let reserve = owner_reserve
		+ badge.as_ref().map_or(0.0, |text| {
			text.size().x + 8.0 + if verified { 10.0 } else { 0.0 } + ui.spacing().item_spacing.x
		});
	let width = (ui.available_width() - reserve - trailing).max(0.0);
	// A Nitro name style, when switched on, replaces the role colour like Discord's.
	let response = ui
		.scope(|ui| {
			ui.set_max_width(width);
			crate::name_styles::label(
				ui,
				crate::name_styles::style(user),
				name,
				egui::FontId::new(size, design::medium_family(ui.ctx())),
				color.1,
				color.2,
				color.0,
				sense,
				false,
				false,
			)
		})
		.inner;
	if let Some(owner) = owner {
		let description = owner.label();
		let (rect, crown) =
			ui.allocate_exact_size(vec2(OWNER_BADGE_SIZE, OWNER_BADGE_SIZE), Sense::hover());
		paint_owner_crown(ui.painter(), rect);
		crown.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &description));
		crown.on_hover_text(&description);
	}
	if let Some(text) = badge {
		let verified_width = if verified { 10.0 } else { 0.0 };
		let (rect, badge) = ui.allocate_exact_size(
			vec2(text.size().x + 8.0 + verified_width, 16.0),
			Sense::hover(),
		);
		ui.painter().rect_filled(rect, 3, colors.accent);
		if verified {
			icons::paint(
				ui.painter(),
				icons::Icon::Check,
				egui::Rect::from_center_size(
					egui::pos2(rect.left() + 8.5, rect.center().y),
					vec2(9.0, 9.0),
				),
				colors.accent_text,
			);
		}
		ui.painter().galley(
			egui::pos2(
				rect.left() + 4.0 + verified_width,
				rect.center().y - text.size().y * 0.5,
			),
			text,
			colors.accent_text,
		);
		let description_key = match (account_label, user.kind) {
			(_, model::AccountKind::VerifiedBot) => "account-badge-verified-bot-description",
			(Some("APP"), model::AccountKind::Bot) => "account-badge-bot-description",
			(Some("APP"), _) => "account-badge-app-description",
			_ => "account-badge-webhook-description",
		};
		let description = crate::i18n::translate_if_key(description_key);
		badge.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &description));
		badge.on_hover_text(description);
	}
	response
}

#[cfg(test)]
mod tests {
	use super::*;

	fn painted(shape: &egui::Shape, name: &mut Option<egui::Rect>, crown: &mut Option<egui::Rect>) {
		match shape {
			egui::Shape::Text(text) if text.galley.job.text == "Owner" => {
				*name = Some(text.galley.rect.translate(text.pos.to_vec2()));
			}
			egui::Shape::Path(path) if path.fill == OWNER_CROWN_COLOR => {
				let mut bounds = crown.unwrap_or(egui::Rect::NOTHING);
				for point in &path.points {
					bounds.extend_with(*point);
				}
				*crown = Some(bounds);
			}
			egui::Shape::Rect(rect) if rect.fill == OWNER_CROWN_COLOR => {
				let mut bounds = crown.unwrap_or(egui::Rect::NOTHING);
				bounds.extend_with(rect.rect.min);
				bounds.extend_with(rect.rect.max);
				*crown = Some(bounds);
			}
			egui::Shape::Circle(circle) if circle.fill == OWNER_CROWN_COLOR => {
				let mut bounds = crown.unwrap_or(egui::Rect::NOTHING);
				bounds.extend_with(circle.center - egui::vec2(circle.radius, circle.radius));
				bounds.extend_with(circle.center + egui::vec2(circle.radius, circle.radius));
				*crown = Some(bounds);
			}
			egui::Shape::Vec(shapes) => {
				for shape in shapes {
					painted(shape, name, crown);
				}
			}
			_ => {}
		}
	}

	#[test]
	fn owner_crown_is_painted_immediately_right_of_the_name() {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let user = User {
			id: model::Id(1),
			name: "Owner".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		};
		let render = |owner: Option<OwnerBadge>| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						vec2(320.0, 80.0),
					)),
					..Default::default()
				},
				|ui| {
					let colors = design::palette(ui);
					ui.allocate_ui_with_layout(
						vec2(280.0, 24.0),
						egui::Layout::left_to_right(egui::Align::Center),
						|ui| {
							ui.spacing_mut().item_spacing.x = 5.0;
							name_with_owner(
								ui,
								&user,
								"Owner",
								15.5,
								(colors.text_strong, None, colors.chat),
								Sense::hover(),
								0.0,
								owner,
							);
						},
					);
				},
			);
			let mut name_rect = None;
			let mut crown_rect = None;
			for shape in &output.shapes {
				painted(&shape.shape, &mut name_rect, &mut crown_rect);
			}
			output.drop_without_applying_deltas();
			(name_rect.expect("name"), crown_rect)
		};
		let (_, without) = render(None);
		assert!(without.is_none(), "names without an owner carry no crown");
		for owner in [OwnerBadge::Server, OwnerBadge::GroupDm] {
			let (name, crown) = render(Some(owner));
			let crown = crown.expect("owner crown");
			assert!(crown.left() >= name.right() - 0.5);
			assert!(crown.left() - name.right() < 12.0);
			assert!(crown.center().y >= name.top() && crown.center().y <= name.bottom());
		}
	}
}
