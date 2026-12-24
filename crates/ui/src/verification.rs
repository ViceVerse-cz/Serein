//! Native chrome around the temporary, manually completed invite verification widget.
use crate::{design, dialog};

#[derive(Default)]
pub struct VerificationUi {
	pub verification: Option<client_core::captcha::Verification>,
	pub bounds: Option<egui::Rect>,
	pub start_requested: bool,
	pub active: bool,
	pub error: Option<&'static str>,
	generation: u64,
}

impl VerificationUi {
	/// Renders the one pending verification dialog for the active flow.
	pub(super) fn show(&mut self, ctx: &egui::Context, state: &mut client_core::State) {
		self.bounds = None;
		let Some((verification, _)) = state.verification() else {
			*self = Self::default();
			return;
		};
		if self.verification != Some(verification) || self.generation != state.generation {
			*self = Self {
				verification: Some(verification),
				generation: state.generation,
				..Self::default()
			};
		}
		use client_core::captcha::Verification;
		let invite = matches!(verification, Verification::Invite { .. });
		let (id, subtitle, body) = match verification {
			Verification::Invite { .. } => (
				"invite-verification",
				"verification-show-complete-the-check-to-join-this-server",
				"verification-show-discord-requires-a-security-check-before-you-can-join",
			),
			Verification::Friend { .. } => (
				"friend-verification",
				"verification-show-complete-the-check-to-send-this-friend-request",
				"verification-show-discord-requires-a-security-check-before-you-can-add-this",
			),
			Verification::Direct { .. } => (
				"direct-verification",
				"verification-show-complete-the-check-to-open-this-conversation",
				"verification-show-discord-requires-a-security-check-before-you-can-message",
			),
			Verification::Message { .. } => (
				"message-verification",
				"verification-show-complete-the-check-to-send-this-message",
				"verification-show-discord-requires-a-security-check-before-this-message",
			),
		};
		let title = invite
			.then(|| {
				state
					.invites
					.get(&state.invite_join.code)
					.and_then(|(_, preview)| preview.as_ref())
					.and_then(|preview| preview.as_ref().ok())
					.and_then(|preview| preview.embed.title.as_deref())
			})
			.flatten();
		// Where the same step can be finished in Discord itself: the invite, or the web app.
		let official = if invite {
			format!("https://discord.com/invite/{}", state.invite_join.code)
		} else {
			"https://discord.com/channels/@me".to_owned()
		};
		let mut cancel = false;
		let response = dialog::Dialog::new(
			id,
			crate::i18n::translate("verification-show-verification-required"),
		)
		.subtitle(crate::i18n::translate_if_key(subtitle))
		.width(520.0)
		.show(ctx, |d| {
			d.content(|ui| {
				let colors = design::palette(ui);
				if let Some(title) = title {
					ui.add(egui::Label::new(design::semibold(ui, title, 16.0)).truncate())
						.on_hover_text(title);
					ui.add_space(12.0);
				}
				let body = crate::i18n::translate_if_key(if state.demo {
					"verification-show-offline-preview-no-verification-service-is-contacted"
				} else {
					body
				});
				if self.active {
					// The widget is laid over this rectangle; the text shows only while it loads.
					let height = (ctx.content_rect().height() - 260.0).clamp(160.0, 480.0);
					let (rect, _) = ui.allocate_exact_size(
						egui::vec2(ui.available_width(), height),
						egui::Sense::hover(),
					);
					ui.painter().rect_filled(rect, 10, colors.base);
					ui.scope_builder(egui::UiBuilder::new().max_rect(rect.shrink(16.0)), |ui| {
						ui.vertical_centered(|ui| {
							ui.add_space(28.0);
							ui.label(design::semibold(
								ui,
								crate::i18n::translate("verification-show-loading-verification"),
								16.0,
							));
							ui.add_space(6.0);
							ui.add(
								egui::Label::new(
									egui::RichText::new(&body).size(13.0).color(colors.muted),
								)
								.wrap(),
							);
						});
					});
					self.bounds = Some(rect);
				} else {
					egui::Frame::new()
						.fill(colors.base)
						.corner_radius(10)
						.inner_margin(egui::Margin::same(16))
						.show(ui, |ui| {
							ui.set_width(ui.available_width());
							ui.horizontal_top(|ui| {
								ui.spacing_mut().item_spacing.x = 12.0;
								let (badge, _) = ui.allocate_exact_size(
									egui::Vec2::splat(36.0),
									egui::Sense::hover(),
								);
								ui.painter().circle_filled(
									badge.center(),
									18.0,
									colors.accent.gamma_multiply(0.16),
								);
								crate::icons::paint(
									ui.painter(),
									crate::icons::Icon::Lock,
									egui::Rect::from_center_size(
										badge.center(),
										egui::Vec2::splat(18.0),
									),
									colors.accent,
								);
								ui.vertical(|ui| {
									ui.spacing_mut().item_spacing.y = 4.0;
									ui.label(design::semibold(
										ui,
										crate::i18n::translate("verification-show-one-quick-check"),
										15.0,
									));
									ui.add(
										egui::Label::new(
											egui::RichText::new(&body)
												.size(13.0)
												.color(colors.muted),
										)
										.wrap(),
									);
								});
							});
						});
					ui.add_space(12.0);
					dialog::notice(
						ui,
						dialog::Level::Warning,
						"verification-show-safer-in-the-official-discord-app",
					);
					ui.add_space(8.0);
					if dialog::action(
						ui,
						"verification-show-open-discord",
						dialog::Action::Outline,
					)
					.on_hover_text(&official)
					.clicked()
					{
						// The step is finished in Discord instead, so this pending write ends here.
						ctx.open_url(egui::OpenUrl::new_tab(&official));
						cancel = true;
					}
				}
				if let Some(error) = self.error {
					ui.add_space(12.0);
					dialog::notice(ui, dialog::Level::Error, &webview_error(error));
				}
				ui.add_space(16.0);
			});
			d.footer(|ui| {
				if !self.active
					&& dialog::action(ui, "verification-show-verify", dialog::Action::Primary)
						.clicked()
				{
					self.error = None;
					self.active = true;
					self.start_requested = !state.demo;
				}
				cancel |= dialog::action(ui, "verification-show-cancel", dialog::Action::Neutral)
					.clicked();
			});
		});
		if cancel || response.close {
			state.cancel_verification(verification);
			*self = Self::default();
		}
	}
}

/// A login or verification window error, translated when it is one the person can act on.
pub fn webview_error(error: &str) -> String {
	if error == client_core::auth::WEBKIT_MISSING {
		crate::i18n::translate("sign-in-status-webkit")
	} else {
		error.to_owned()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	/// Synthetic state holding one pending invite challenge.
	fn fixture() -> client_core::State {
		let mut state = client_core::State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			..Default::default()
		};
		state.invites.insert(
			"synthetic".into(),
			(
				std::time::Instant::now(),
				Some(Ok(model::InvitePreview {
					guild: Some(model::Id(42)),
					about: None,
					guild_icon: None,
					voice_channel: None,
					channel: None,
					embed: model::Embed {
						title: Some(
							"A synthetic server with a very long name for narrow windows".into(),
						),
						..Default::default()
					},
				})),
			),
		);
		let Some(client_core::Command::JoinInvite { request, .. }) =
			state.join_invite("synthetic".into())
		else {
			panic!("join");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::InviteChallenge {
				request,
				challenge: Box::new(
					client_core::captcha::Challenge::new(
						"synthetic-key".into(),
						None,
						None,
						None,
						false,
					)
					.unwrap(),
				),
			},
		});
		state
	}
	/// Runs one frame and returns the rendered text labels with their rectangles.
	fn frame(
		ctx: &egui::Context,
		view: &mut VerificationUi,
		state: &mut client_core::State,
		size: egui::Vec2,
		events: Vec<egui::Event>,
	) -> Vec<(String, egui::Rect)> {
		/// Collects text labels from a shape tree.
		fn labels(shape: &egui::Shape, out: &mut Vec<(String, egui::Rect)>) {
			match shape {
				egui::Shape::Text(text) => out.push((
					text.galley.job.text.clone(),
					text.galley.rect.translate(text.pos.to_vec2()),
				)),
				egui::Shape::Vec(shapes) => {
					for shape in shapes {
						labels(shape, out);
					}
				}
				_ => {}
			}
		}
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
				events,
				..Default::default()
			},
			|ui| view.show(ui.ctx(), state),
		);
		let mut texts = Vec::new();
		for shape in &output.shapes {
			labels(&shape.shape, &mut texts);
		}
		output.drop_without_applying_deltas();
		texts
	}
	/// Regression: verification needs a click, fits the viewport and cancels with Escape.
	#[test]
	fn verification_requires_a_click_fits_viewport_and_cancels_with_escape() {
		for (light, size) in [
			(false, egui::vec2(960.0, 760.0)),
			(true, egui::vec2(320.0, 600.0)),
		] {
			for demo in [false, true] {
				let ctx = egui::Context::default();
				design::apply(&ctx);
				ctx.set_visuals(if light {
					egui::Visuals::light()
				} else {
					egui::Visuals::dark()
				});
				let mut state = fixture();
				state.demo = demo;
				let mut view = VerificationUi::default();
				for _ in 0..3 {
					frame(&ctx, &mut view, &mut state, size, vec![]);
				}
				assert!(!view.start_requested && !view.active && view.bounds.is_none());
				let texts = frame(&ctx, &mut view, &mut state, size, vec![]);
				let viewport = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
				assert!(
					texts.iter().all(|(_, rect)| viewport.contains_rect(*rect)),
					"{texts:?}"
				);
				let rect = texts.iter().find(|(text, _)| text == "Verify").unwrap().1;
				for pressed in [true, false] {
					frame(
						&ctx,
						&mut view,
						&mut state,
						size,
						vec![
							egui::Event::PointerMoved(rect.center()),
							egui::Event::PointerButton {
								pos: rect.center(),
								button: egui::PointerButton::Primary,
								pressed,
								modifiers: egui::Modifiers::NONE,
							},
						],
					);
				}
				for _ in 0..3 {
					frame(&ctx, &mut view, &mut state, size, vec![]);
				}
				assert!(view.active);
				assert_eq!(view.start_requested, !demo);
				assert!(
					egui::Rect::from_min_size(egui::Pos2::ZERO, size)
						.contains_rect(view.bounds.unwrap())
				);
				view.active = false;
				view.start_requested = false;
				view.error =
					Some("The verification could not load. Check your connection and try again.");
				for _ in 0..3 {
					frame(&ctx, &mut view, &mut state, size, vec![]);
				}
				let texts = frame(&ctx, &mut view, &mut state, size, vec![]);
				assert!(texts.iter().any(|(text, _)| text == "Verify"));
				assert!(
					texts.iter().all(|(_, rect)| viewport.contains_rect(*rect)),
					"{texts:?}"
				);
				frame(
					&ctx,
					&mut view,
					&mut state,
					size,
					vec![egui::Event::Key {
						key: egui::Key::Escape,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}],
				);
				assert!(view.verification.is_none() && view.bounds.is_none() && !view.active);
				assert!(state.invite_challenge().is_none());
			}
		}
	}

	/// Regression: friendship verification uses friend copy and cancels its write.
	#[test]
	fn friend_verification_uses_friend_copy_and_cancels_the_pending_write() {
		let ctx = egui::Context::default();
		design::apply(&ctx);
		let mut state = client_core::State {
			auth: client_core::auth::AuthState::Authenticated,
			gateway_connected: true,
			..Default::default()
		};
		let Some(client_core::Command::UserAction {
			action, request, ..
		}) = state.add_friend("synthetic_friend")
		else {
			panic!("friend request")
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Challenge {
				action,
				request,
				challenge: Box::new(
					client_core::captcha::Challenge::new(
						"synthetic-key".into(),
						None,
						None,
						None,
						false,
					)
					.unwrap(),
				),
			}),
		});
		let mut view = VerificationUi::default();
		let size = egui::vec2(960.0, 760.0);
		let texts = frame(&ctx, &mut view, &mut state, size, vec![]);
		assert!(
			texts
				.iter()
				.any(|(text, _)| text == "Complete the check to send this friend request."),
			"{texts:?}"
		);
		assert!(
			texts.iter().any(|(text, _)| text
				== "Discord requires a security check before you can add this person."),
			"{texts:?}"
		);
		// Cancelling releases the pending friend write so the user can retry.
		frame(
			&ctx,
			&mut view,
			&mut state,
			size,
			vec![egui::Event::Key {
				key: egui::Key::Escape,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}],
		);
		assert!(state.verification().is_none());
		assert!(!state.user_action_pending());
	}
}
