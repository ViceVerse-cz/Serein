//! Rules screening and onboarding questions a server asks before a new member can talk, one
//! step at a time over the server's artwork, as Discord shows them.
use crate::{
	avatars::Avatars,
	community, design,
	i18n::{translate, translate_args, translate_count},
	icons,
};
use client_core::{Command, State, onboarding::Flow};
use egui::{Color32, CornerRadius, Rect, RichText, Sense, Stroke, pos2, vec2};
use model::{
	Id,
	onboarding::{Answer, Field, FieldKind, Form, Outcome, Prompt, Submission, Verification},
};

const CARD: egui::Vec2 = vec2(716.0, 576.0);
const FOOTER: f32 = 72.0;

#[derive(Default)]
pub struct OnboardingUi {
	key: Option<(Id, u64)>,
	seeded: bool,
	step: usize,
	chosen: Vec<Id>,
	answers: Vec<Answer>,
}

enum Step<'a> {
	Question(&'a Prompt),
	Rules(&'a Verification),
}
#[derive(Clone, Copy)]
enum Move {
	Back,
	Next,
	Finish,
	Retry,
	Close,
}
/// How a footer button reads.
struct Button<'a> {
	label: &'a str,
	/// Points along the direction the button moves.
	arrow: Option<icons::Icon>,
	primary: bool,
	enabled: bool,
	step: Move,
}

fn step(form: &Form, at: usize) -> Option<Step<'_>> {
	let questions = form.onboarding.as_ref().map_or(&[][..], |o| &o.prompts);
	questions
		.get(at)
		.map(Step::Question)
		.or_else(|| form.verification.as_ref().map(Step::Rules))
}
fn steps(form: &Form) -> usize {
	form.onboarding.as_ref().map_or(0, |o| o.prompts.len())
		+ usize::from(form.verification.is_some())
}

impl OnboardingUi {
	fn seed(&mut self, form: &Form) {
		self.chosen = form
			.onboarding
			.as_ref()
			.map(|o| o.responses.clone())
			.unwrap_or_default();
		self.answers = form
			.verification
			.as_ref()
			.map(|v| {
				v.fields
					.iter()
					.map(|f| match f.kind {
						// Finishing the last step under the rules is what accepts them.
						FieldKind::Terms => Answer::Terms(true),
						FieldKind::MultipleChoice => Answer::Choice(None),
						_ => Answer::Text(String::new()),
					})
					.collect()
			})
			.unwrap_or_default();
		self.seeded = true;
	}
	fn submission(&self, form: &Form) -> Submission {
		Submission {
			onboarding: form.onboarding.as_ref().map(|_| self.chosen.clone()),
			verification: form.verification.as_ref().map(|_| self.answers.clone()),
		}
	}
	fn complete(&self, form: &Form) -> bool {
		form.onboarding
			.as_ref()
			.is_none_or(|o| o.complete(&self.chosen))
			&& form
				.verification
				.as_ref()
				.is_none_or(|v| v.complete(&self.answers))
	}

	/// The server whose questions stand in for its channels right now. A newly started flow
	/// opens its server; a server that stays hidden until its rules are accepted has no tile
	/// to open, so its questions always show.
	pub(super) fn sync(
		&mut self,
		state: &mut State,
		open: &mut Option<Id>,
		commands: &mut Vec<Command>,
	) -> Option<Id> {
		let Some(flow) = state.onboarding.flow.as_ref() else {
			// Finished or put off: the server's channels take over.
			if let Some((guild, _)) = std::mem::take(self).key
				&& *open == Some(guild)
				&& let Some(command) = state.select_guild(guild)
			{
				commands.push(command);
			}
			return None;
		};
		let guild = flow.guild;
		let visible = state.guild(guild).is_some();
		if self.key != Some((guild, state.generation)) {
			*self = Self {
				key: Some((guild, state.generation)),
				..Self::default()
			};
			if visible {
				*open = Some(guild);
			}
		} else if self.seeded && flow.form.is_none() {
			// A suspended submission can finish after its form was invalidated.
			// Any fresh form needs its own answers, especially positional rules fields.
			*self = Self {
				key: self.key,
				..Self::default()
			};
		}
		(!visible || *open == Some(guild)).then_some(guild)
	}

	pub(super) fn page(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		avatars: &mut Avatars,
		commands: &mut Vec<Command>,
	) {
		if let Some(command) = state.load_onboarding() {
			commands.push(command);
		}
		let Some(guild) = state.onboarding.flow.as_ref().map(|flow| flow.guild) else {
			return;
		};
		if !self.seeded
			&& let Some(form) = state.onboarding.flow.as_ref().and_then(|f| f.form.as_ref())
		{
			self.seed(form);
		}
		let colors = design::palette(ui);
		let page = ui.max_rect();
		let base = design::window_palette(ui).base;
		community::paint_art(
			ui,
			avatars,
			community::art_key(state, guild),
			page,
			CornerRadius::ZERO,
			(
				Color32::from_gray(150),
				design::mix(base, colors.accent, 0.12),
			),
			state.demo,
		);
		paint_fade(ui, page, base);
		let size = CARD
			.min(page.size() - vec2(32.0, 32.0))
			.max(vec2(240.0, 200.0));
		let card = Rect::from_center_size(page.center(), size);
		let footer = card.with_min_y(card.bottom() - FOOTER);
		ui.painter().rect_filled(card, 12, colors.raised);
		ui.painter().rect_filled(
			footer,
			CornerRadius {
				nw: 0,
				ne: 0,
				sw: 12,
				se: 12,
			},
			design::mix(colors.raised, base, 0.6),
		);
		let mut action = None;
		let Some(flow) = state.onboarding.flow.as_ref() else {
			return;
		};
		let inset = if size.x >= 600.0 { 88.0 } else { 24.0 };
		let body = Rect::from_min_max(
			pos2(card.left() + inset, card.top()),
			pos2(card.right() - inset, footer.top()),
		);
		ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
			egui::ScrollArea::vertical()
				.id_salt(("onboarding-step", guild, self.step))
				.auto_shrink([false, false])
				.show(ui, |ui| {
					ui.add_space(if size.x >= 600.0 { 64.0 } else { 28.0 });
					self.body(ui, state, flow, avatars);
					ui.add_space(24.0);
				});
		});
		let buttons = footer.shrink2(vec2(18.0, 0.0));
		ui.scope_builder(egui::UiBuilder::new().max_rect(buttons), |ui| {
			action = self.footer(ui, state, flow);
		});
		// Leaving keeps the server; the composer offers the questions again.
		let corner = Rect::from_min_size(page.right_top() + vec2(-48.0, 12.0), vec2(36.0, 36.0));
		ui.scope_builder(egui::UiBuilder::new().max_rect(corner), |ui| {
			let label = translate("onboarding-show-not-now");
			if icons::button(ui, icons::Icon::Close, 36.0, &label).clicked() {
				action = Some(Move::Close);
			}
		});
		match action {
			Some(Move::Back) => self.step = self.step.saturating_sub(1),
			Some(Move::Next) => self.step += 1,
			Some(Move::Retry) => state.retry_onboarding(),
			Some(Move::Finish) => {
				let submission = state
					.onboarding
					.flow
					.as_ref()
					.and_then(|flow| flow.form.as_ref())
					.map(|form| self.submission(form));
				if let Some(command) = submission.and_then(|s| state.submit_onboarding(s)) {
					commands.push(command);
				}
			}
			Some(Move::Close) => state.close_onboarding(),
			None => {}
		}
		if action.is_some() {
			ui.ctx().request_repaint();
		}
	}

	fn body(&mut self, ui: &mut egui::Ui, state: &State, flow: &Flow, avatars: &mut Avatars) {
		let colors = design::palette(ui);
		ui.spacing_mut().item_spacing.y = 8.0;
		if let Some(error) = flow.error {
			design::notice(ui, design::Level::Error, error);
			ui.add_space(12.0);
		}
		let notice = match flow.outcome {
			Some(Outcome::Submitted) => Some((design::Level::Success, "onboarding-body-submitted")),
			Some(Outcome::Rejected) => Some((design::Level::Error, "onboarding-body-rejected")),
			_ => None,
		};
		if let Some((level, text)) = notice {
			design::notice(ui, level, text);
			return;
		}
		let Some(form) = flow.form.as_ref().filter(|_| !flow.loading) else {
			if flow.error.is_none() {
				pending_form(ui);
			}
			return;
		};
		match step(form, self.step) {
			None => design::notice(ui, design::Level::Success, "onboarding-body-all-set"),
			Some(Step::Question(prompt)) => {
				let total = form.onboarding.as_ref().map_or(0, |o| o.prompts.len());
				ui.horizontal(|ui| {
					let values = [
						("current", &*(self.step + 1).to_string()),
						("total", &*total.to_string()),
					];
					let text = |text: String| RichText::new(text).size(13.0);
					ui.label(text(translate_args("onboarding-step", &values)).color(colors.muted));
					if prompt.required {
						ui.label(text("•".to_owned()).color(colors.muted));
						ui.label(
							design::medium(ui, translate("onboarding-required"), 13.0)
								.color(colors.accent),
						);
					}
				});
				let title = crate::emoji::presentation(&prompt.title).into_owned();
				ui.add(
					egui::Label::new(design::semibold(ui, title, 21.0).color(colors.text_strong))
						.wrap(),
				);
				ui.add_space(4.0);
				let clicked = ui
					.add_enabled_ui(!flow.submitting, |ui| {
						ui.push_id(prompt.id, |ui| {
							community::option_grid(
								ui,
								avatars,
								prompt,
								&self.chosen,
								true,
								state.demo,
							)
						})
						.inner
					})
					.inner;
				if let Some(option) = clicked {
					self.pick(prompt, option);
					ui.ctx().request_repaint();
				}
			}
			Some(Step::Rules(verification)) => {
				ui.add_enabled_ui(!flow.submitting, |ui| self.rules(ui, verification));
			}
		}
	}
	/// Unlike a saved answer, one being picked here may leave a required question empty.
	fn pick(&mut self, prompt: &Prompt, option: Id) {
		if self.chosen.contains(&option) {
			self.chosen.retain(|id| *id != option);
			return;
		}
		if prompt.single_select {
			self.chosen
				.retain(|id| !prompt.options.iter().any(|o| o.id == *id));
		}
		self.chosen.push(option);
	}

	fn rules(&mut self, ui: &mut egui::Ui, form: &Verification) {
		let colors = design::palette(ui);
		ui.label(
			RichText::new(translate("onboarding-last-step"))
				.size(13.0)
				.color(colors.muted),
		);
		let terms = form.fields.iter().any(|f| f.kind == FieldKind::Terms);
		let title = translate(if terms {
			"onboarding-read-rules"
		} else {
			"onboarding-rules-heading"
		});
		ui.add(
			egui::Label::new(design::semibold(ui, title, 21.0).color(colors.text_strong)).wrap(),
		);
		if let Some(description) = &form.description {
			ui.label(RichText::new(description).color(colors.text));
		}
		if form.needs_review() {
			design::notice(ui, design::Level::Info, "onboarding-rules-review");
		}
		for (index, field) in form.fields.iter().enumerate() {
			let Some(answer) = self.answers.get_mut(index) else {
				break;
			};
			ui.add_space(8.0);
			ui.push_id(("onboarding-field", index), |ui| {
				field_ui(ui, field, answer)
			});
		}
	}

	fn footer(&self, ui: &mut egui::Ui, state: &State, flow: &Flow) -> Option<Move> {
		let colors = design::palette(ui);
		let mut action = None;
		let busy = flow.loading || flow.submitting;
		let form = flow.form.as_ref();
		let finished = flow.outcome.is_some() || form.is_some_and(Form::is_empty);
		let current = form.and_then(|form| step(form, self.step));
		let last = form.is_some_and(|form| self.step + 1 >= steps(form));
		let forward = if flow.error.is_some() {
			Button {
				label: "onboarding-show-try-again",
				arrow: None,
				primary: true,
				enabled: !busy,
				step: Move::Retry,
			}
		} else if finished {
			Button {
				label: "onboarding-show-close",
				arrow: None,
				primary: true,
				enabled: true,
				step: Move::Close,
			}
		} else if busy || form.is_none() {
			Button {
				label: "onboarding-show-please-wait",
				arrow: None,
				primary: false,
				enabled: false,
				step: Move::Next,
			}
		} else if last {
			Button {
				label: "onboarding-show-finish",
				arrow: Some(icons::Icon::Sparkle),
				primary: true,
				enabled: form.is_some_and(|form| self.complete(form)),
				step: Move::Finish,
			}
		} else {
			let (answered, required) = match current {
				Some(Step::Question(prompt)) => (
					prompt.options.iter().any(|o| self.chosen.contains(&o.id)),
					prompt.required,
				),
				_ => (true, false),
			};
			Button {
				label: if answered {
					"onboarding-next"
				} else {
					"onboarding-skip"
				},
				arrow: Some(icons::Icon::ArrowRight),
				primary: answered,
				enabled: answered || !required,
				step: Move::Next,
			}
		};
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
			ui.spacing_mut().item_spacing.x = 14.0;
			if footer_button(ui, &forward) {
				action = Some(forward.step);
			}
			ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
				if self.step > 0
					&& !busy
					&& !finished
					&& footer_button(
						ui,
						&Button {
							label: "onboarding-back",
							arrow: Some(icons::Icon::ArrowLeft),
							primary: false,
							enabled: true,
							step: Move::Back,
						},
					) {
					action = Some(Move::Back);
				}
				let note = match current {
					Some(Step::Question(prompt)) if !finished => {
						self.roles_note(state, flow, prompt)
					}
					Some(Step::Rules(form))
						if !finished && form.fields.iter().any(|f| f.kind == FieldKind::Terms) =>
					{
						let button = translate("onboarding-show-finish");
						Some(translate_args(
							"onboarding-agree-note",
							&[("button", &button)],
						))
					}
					_ => None,
				};
				if let Some(note) = note {
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						ui.add(
							egui::Label::new(RichText::new(note).size(12.5).color(colors.muted))
								.wrap()
								.halign(egui::Align::RIGHT),
						);
					});
				}
			});
		});
		action
	}
	/// "You will receive the @A and @B roles." for the answers picked on this step.
	fn roles_note(&self, state: &State, flow: &Flow, prompt: &Prompt) -> Option<String> {
		let roles = state.guild_roles(flow.guild)?;
		let mut names: Vec<_> = Vec::new();
		for id in prompt
			.options
			.iter()
			.filter(|option| self.chosen.contains(&option.id))
			.flat_map(|option| &option.roles)
		{
			if let Some(role) = roles.iter().find(|role| role.id == *id) {
				let name = format!("@{}", role.name);
				if !names.contains(&name) {
					names.push(name);
				}
			}
		}
		let count = names.len();
		let last = names.pop()?;
		let list = if names.is_empty() {
			last
		} else {
			translate_args(
				"onboarding-list-and",
				&[("first", &names.join(", ")), ("last", &last)],
			)
		};
		Some(translate_count(
			"onboarding-roles",
			count,
			&[("roles", &list)],
		))
	}
}

/// The artwork darkens towards the bottom so the card's footer reads on any picture.
fn paint_fade(ui: &egui::Ui, rect: Rect, color: Color32) {
	let mut mesh = egui::Mesh::default();
	let top = color.gamma_multiply(0.35);
	for (corner, color) in [
		(rect.left_top(), top),
		(rect.right_top(), top),
		(rect.right_bottom(), color),
		(rect.left_bottom(), color),
	] {
		mesh.colored_vertex(corner, color);
	}
	mesh.add_triangle(0, 1, 2);
	mesh.add_triangle(0, 2, 3);
	ui.painter().add(egui::Shape::mesh(mesh));
}

fn footer_button(ui: &mut egui::Ui, button: &Button<'_>) -> bool {
	const GLYPH: f32 = 18.0;
	let colors = design::palette(ui);
	let label = translate(button.label);
	let (fill, ink) = if button.primary {
		(colors.accent, colors.accent_text)
	} else if matches!(button.step, Move::Back) {
		(Color32::TRANSPARENT, colors.text)
	} else {
		(
			design::mix(colors.raised, colors.text_strong, 0.08),
			colors.text_strong,
		)
	};
	let dim = |color: Color32| {
		if button.enabled {
			color
		} else {
			color.gamma_multiply(0.5)
		}
	};
	let ink = dim(ink);
	let font = egui::FontId::new(15.0, design::medium_family(ui.ctx()));
	let text = ui.painter().layout_no_wrap(label.clone(), font, ink);
	let glyph = if button.arrow.is_some() {
		GLYPH + 8.0
	} else {
		0.0
	};
	let content = text.size().x + glyph;
	let sense = if button.enabled {
		Sense::click()
	} else {
		Sense::hover()
	};
	let (rect, response) = ui.allocate_exact_size(vec2((content + 34.0).max(90.0), 38.0), sense);
	response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, button.enabled, &label));
	let hot = button.enabled && (response.hovered() || response.has_focus());
	let fill = match (hot, fill == Color32::TRANSPARENT) {
		(true, true) => colors.hover,
		(true, false) => design::mix(fill, colors.text_strong, 0.1),
		(false, _) => dim(fill),
	};
	let ring = if response.has_focus() {
		Stroke::new(2.0, colors.text_strong)
	} else {
		Stroke::NONE
	};
	ui.painter()
		.rect(rect, 8, fill, ring, egui::StrokeKind::Outside);
	let leading = matches!(button.step, Move::Back);
	let left = rect.center().x - content * 0.5;
	let (text_x, glyph_x) = if leading {
		(left + glyph, left)
	} else {
		(left, left + text.size().x + 8.0)
	};
	ui.painter().galley(
		pos2(text_x, rect.center().y - text.size().y * 0.5),
		text,
		ink,
	);
	if let Some(arrow) = button.arrow {
		let at = Rect::from_min_size(
			pos2(glyph_x, rect.center().y - GLYPH * 0.5),
			vec2(GLYPH, GLYPH),
		);
		let party = (arrow == icons::Icon::Sparkle)
			.then(|| crate::emoji::image(ui.ctx(), "🎉", GLYPH))
			.flatten();
		match party {
			Some(image) => image.paint_at(ui, at),
			None => icons::paint(ui.painter(), arrow, at, ink),
		}
	}
	response
		.on_hover_cursor(if button.enabled {
			egui::CursorIcon::PointingHand
		} else {
			egui::CursorIcon::Default
		})
		.clicked()
}

fn rules_box(ui: &mut egui::Ui, rules: &[String]) {
	let colors = design::palette(ui);
	egui::Frame::new()
		.fill(design::mix(colors.raised, colors.base, 0.7))
		.corner_radius(10)
		.inner_margin(egui::Margin::symmetric(16, 6))
		.show(ui, |ui| {
			ui.set_width(ui.available_width());
			ui.spacing_mut().item_spacing.y = 0.0;
			for (index, rule) in rules.iter().enumerate() {
				if index > 0 {
					let line = ui.available_rect_before_wrap();
					ui.painter()
						.hline(line.x_range(), line.top(), Stroke::new(1.0, colors.border));
				}
				ui.add_space(12.0);
				ui.horizontal_top(|ui| {
					ui.spacing_mut().item_spacing.x = 10.0;
					ui.label(
						design::semibold(ui, format!("{}.", index + 1), 14.5)
							.color(colors.text_strong),
					);
					let rule = crate::emoji::presentation(rule).into_owned();
					ui.add(
						egui::Label::new(RichText::new(rule).size(14.5).color(colors.text)).wrap(),
					);
				});
				ui.add_space(12.0);
			}
		});
}

fn field_ui(ui: &mut egui::Ui, field: &Field, answer: &mut Answer) {
	let colors = design::palette(ui);
	if field.kind == FieldKind::Unknown {
		if field.required {
			design::notice(ui, design::Level::Warning, "onboarding-field-unsupported");
		}
		return;
	}
	// The step's own heading already names the rules.
	if !field.label.is_empty() && field.kind != FieldKind::Terms {
		ui.horizontal_wrapped(|ui| {
			ui.label(design::medium(ui, &field.label, 14.5).color(colors.text_strong));
			if field.required {
				ui.label(egui::RichText::new("*").color(colors.danger));
			}
		});
	}
	if let Some(description) = &field.description {
		ui.label(
			egui::RichText::new(description)
				.size(12.5)
				.color(colors.muted),
		);
	}
	match (&field.kind, answer) {
		(FieldKind::Terms, _) => rules_box(ui, &field.rules),
		(FieldKind::TextInput | FieldKind::Paragraph, Answer::Text(text)) => {
			let editor = if field.kind == FieldKind::Paragraph {
				egui::TextEdit::multiline(text).desired_rows(4)
			} else {
				egui::TextEdit::singleline(text)
			};
			ui.add(
				editor
					.char_limit(field.max_chars())
					.hint_text(field.placeholder.as_deref().unwrap_or_default())
					.desired_width(f32::INFINITY),
			);
		}
		(FieldKind::MultipleChoice, Answer::Choice(choice)) => {
			for (index, label) in field.choices.iter().enumerate() {
				if design::radio_row(ui, *choice == Some(index), label, None).clicked() {
					*choice = Some(index);
				}
			}
		}
		_ => {}
	}
}

/// The form while it loads. Whether it opens with a question, the server rules or nothing to
/// answer is unknown until it arrives, so this is the one heading every form has, in the
/// title size questions and the rules share, over a few lines of body text.
fn pending_form(ui: &mut egui::Ui) {
	use crate::skeleton::{bar, width_factor};
	use egui::{pos2, vec2};
	const LINES: usize = 3;
	let spacing = ui.spacing().item_spacing.y;
	let control = ui.spacing().interact_size.y;
	let body = ui.text_style_height(&egui::TextStyle::Body);
	let title = ui.fonts_mut(|fonts| {
		fonts.row_height(&egui::FontId::new(16.0, design::semibold_family(ui.ctx())))
	});
	// A question's title shares a wrapped row with its required marker: one control tall.
	let title = title.max(control);
	let height = title + LINES as f32 * (spacing + body);
	crate::skeleton::custom(
		ui,
		&translate("onboarding-body-loading"),
		vec2(ui.available_width(), height),
		|painter, rect, fill| {
			let width = rect.width().min(440.0);
			bar(
				painter,
				fill,
				pos2(rect.left(), rect.top() + (title - 12.0) * 0.5),
				vec2(width * 0.45, 12.0),
			);
			for line in 0..LINES {
				let top = rect.top() + title + spacing + line as f32 * (spacing + body);
				bar(
					painter,
					fill,
					pos2(rect.left(), top + (body - 10.0) * 0.5),
					vec2(width * width_factor(line), 10.0),
				);
			}
		},
	);
}

#[cfg(test)]
mod tests {
	use super::*;
	use client_core::onboarding::{Action, Event};
	use model::onboarding::{Onboarding, PromptOption};

	struct Page {
		ctx: egui::Context,
		ui: OnboardingUi,
		avatars: Avatars,
	}
	impl Page {
		/// Draws one frame and returns where each enabled control is.
		fn frame(
			&mut self,
			state: &mut State,
			events: Vec<egui::Event>,
		) -> (Vec<(String, egui::Pos2)>, Vec<Command>) {
			let mut commands = Vec::new();
			let output = self.ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 760.0))),
					events,
					..Default::default()
				},
				|ui| self.ui.page(ui, state, &mut self.avatars, &mut commands),
			);
			let controls = output
				.platform_output
				.accesskit_update
				.iter()
				.flat_map(|update| &update.nodes)
				.filter(|(_, node)| !node.is_disabled())
				.filter_map(|(_, node)| {
					let bounds = node.bounds()?;
					let center = pos2(
						(bounds.x0 + bounds.x1) as f32 * 0.5,
						(bounds.y0 + bounds.y1) as f32 * 0.5,
					);
					Some((node.label()?.to_owned(), center))
				})
				.collect();
			output.drop_without_applying_deltas();
			(controls, commands)
		}
		fn click(&mut self, state: &mut State, label: &str) -> Option<Vec<Command>> {
			self.frame(state, Vec::new());
			let (controls, _) = self.frame(state, Vec::new());
			let (_, pos) = controls.into_iter().find(|(name, _)| name == label)?;
			let button = |pressed| egui::Event::PointerButton {
				pos,
				button: egui::PointerButton::Primary,
				pressed,
				modifiers: Default::default(),
			};
			self.frame(state, vec![egui::Event::PointerMoved(pos)]);
			self.frame(state, vec![button(true)]);
			Some(self.frame(state, vec![button(false)]).1)
		}
	}

	#[test]
	fn a_reloaded_admission_form_does_not_reuse_invalidated_answers() {
		let mut state = State {
			demo: true,
			..State::default()
		};
		let guild = Id(10);
		state.open_onboarding(guild);
		let mut page = Page {
			ctx: egui::Context::default(),
			ui: OnboardingUi {
				key: Some((guild, state.generation)),
				seeded: true,
				step: 2,
				chosen: vec![Id(11)],
				answers: vec![Answer::Text("Answer for an old form".into())],
			},
			avatars: Avatars::default(),
		};
		let mut open = Some(guild);
		assert_eq!(
			page.ui.sync(&mut state, &mut open, &mut Vec::new()),
			Some(guild)
		);
		let Some(Command::Onboarding { request, .. }) = state.load_onboarding() else {
			panic!("expected a fresh form load");
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Onboarding(Event::Loaded {
				guild,
				request,
				result: Ok(Box::new(Form {
					onboarding: None,
					verification: Some(Verification {
						version: None,
						description: None,
						fields: vec![Field {
							kind: FieldKind::TextInput,
							wire_kind: "TEXT_INPUT".into(),
							label: "A different question".into(),
							description: None,
							placeholder: None,
							rules: Vec::new(),
							choices: Vec::new(),
							required: true,
						}],
					}),
				})),
			}),
		});
		page.frame(&mut state, Vec::new());
		let form = state
			.onboarding
			.flow
			.as_ref()
			.unwrap()
			.form
			.as_ref()
			.unwrap();
		assert_eq!(page.ui.step, 0);
		assert!(page.ui.chosen.is_empty());
		assert_eq!(
			page.ui.submission(form).verification,
			Some(vec![Answer::Text(String::new())])
		);
		assert!(!page.ui.complete(form));
	}

	#[test]
	fn steps_hold_required_questions_and_finish_with_the_rules_accepted() {
		let option = |id: u64, title: &str| PromptOption {
			id: Id(id),
			title: title.into(),
			description: None,
			emoji: None,
			roles: Vec::new(),
			channels: Vec::new(),
			members: None,
		};
		let mut state = State {
			demo: true,
			..State::default()
		};
		state.open_onboarding(Id(10));
		let Some(Command::Onboarding { request, .. }) = state.load_onboarding() else {
			panic!("expected the form load");
		};
		let form = Form {
			onboarding: Some(Onboarding {
				prompts: vec![Prompt {
					id: Id(1),
					title: "Pick".into(),
					single_select: true,
					required: true,
					joining: true,
					fresh: false,
					options: vec![option(11, "Tea"), option(12, "Coffee")],
				}],
				responses: Vec::new(),
				responses_known: true,
				default_channels: vec![],
			}),
			verification: Some(Verification {
				version: None,
				description: None,
				fields: vec![Field {
					kind: FieldKind::Terms,
					wire_kind: "TERMS".into(),
					label: String::new(),
					description: None,
					placeholder: None,
					rules: vec!["Be kind".into()],
					choices: Vec::new(),
					required: true,
				}],
			}),
		};
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Onboarding(Event::Loaded {
				guild: Id(10),
				request,
				result: Ok(Box::new(form)),
			}),
		});
		let mut page = Page {
			ctx: egui::Context::default(),
			ui: OnboardingUi::default(),
			avatars: Avatars::default(),
		};
		page.ctx.enable_accesskit();
		design::apply(&page.ctx);
		let label = translate;
		assert!(
			page.click(&mut state, &label("onboarding-skip")).is_none(),
			"a required question cannot be skipped"
		);
		page.click(&mut state, "Tea").unwrap();
		page.click(&mut state, "Coffee").unwrap();
		page.click(&mut state, &label("onboarding-next")).unwrap();
		page.click(&mut state, &label("onboarding-back")).unwrap();
		page.click(&mut state, &label("onboarding-next")).unwrap();
		let commands = page
			.click(&mut state, &label("onboarding-show-finish"))
			.unwrap();
		let [
			Command::Onboarding {
				action: Action::Submit { submission, .. },
				..
			},
		] = &commands[..]
		else {
			panic!("expected one submission");
		};
		assert_eq!(submission.onboarding, Some(vec![Id(12)]));
		assert_eq!(submission.verification, Some(vec![Answer::Terms(true)]));
	}
}
