//! Session-only unread and mention navigation using the existing read-state ledger.
use crate::{dialog, i18n::translate, icons};
use client_core::{
	Command, MAX_NAV, State,
	notifications::{INBOX_PAGE_SIZE, InboxCursor, InboxFilter, InboxPage, InboxRow},
};
use model::Id;

#[derive(Default)]
pub struct InboxUi {
	scope: Option<(u64, Id)>,
	filter: InboxFilter,
	before: Option<InboxCursor>,
	previous: Vec<Option<InboxCursor>>,
	page: InboxPage,
	revision: Option<(u64, u64)>,
	failed: bool,
	opener: Option<egui::Id>,
}

impl InboxUi {
	pub fn is_open(&self) -> bool {
		self.scope.is_some()
	}

	pub fn sync_scope(&mut self, state: &State) {
		if self.scope != state.inbox_scope() && self.is_open() {
			*self = Self::default();
		}
	}

	pub fn button(&mut self, ui: &mut egui::Ui, state: &State) {
		let response = ui
			.add_enabled_ui(state.inbox_scope().is_some(), |ui| {
				icons::button(ui, icons::Icon::Inbox, 28.0, &translate("inbox-title"))
			})
			.inner;
		if response.clicked() {
			*self = Self {
				scope: state.inbox_scope(),
				opener: Some(response.id),
				..Self::default()
			};
		}
	}

	fn refresh(&mut self, state: &State) {
		if self.revision != Some(state.inbox_revision()) {
			self.page = state.inbox_page(self.filter, self.before);
			self.revision = Some(state.inbox_revision());
		}
	}

	pub fn show(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
	) -> Option<Id> {
		self.sync_scope(state);
		let scope = self.scope?;
		self.refresh(state);
		let mut filter = self.filter;
		let mut target: Option<InboxRow> = None;
		let response = dialog::Dialog::new("native-inbox", translate("inbox-title"))
			.icon(icons::Icon::Inbox)
			.width(480.0)
			.show(ctx, |d| {
				d.content(|ui| {
					if self.failed {
						ui.colored_label(
							crate::design::palette(ui).warning,
							translate("inbox-unavailable"),
						);
					}
					ui.horizontal_wrapped(|ui| {
						ui.selectable_value(
							&mut filter,
							InboxFilter::Unread,
							translate("timeline-unread-banner-unread-messages"),
						);
						ui.selectable_value(
							&mut filter,
							InboxFilter::Mentions,
							translate("search-filter-mentions"),
						);
					});
					ui.label(translate(if self.filter == InboxFilter::Mentions {
						"inbox-mentions-note"
					} else {
						"inbox-unread-note"
					}));
					egui::ScrollArea::vertical()
						.id_salt((
							"inbox-rows",
							self.filter == InboxFilter::Mentions,
							self.before,
						))
						.max_height((ctx.content_rect().height() - 200.0).max(100.0))
						.show(ui, |ui| {
							if self.page.rows.is_empty() {
								ui.label(translate("inbox-empty"));
							}
							for row in self.page.rows.iter().copied() {
								let Some(channel) = state.channel(row.channel) else {
									continue;
								};
								let name = state.conversation_name(channel);
								let name = if name.is_empty() {
									channel.recipients.first().map_or_else(
										|| translate("switcher-kind-direct-message"),
										|user| state.user_display_name(user).to_owned(),
									)
								} else {
									name.to_owned()
								};
								let scope =
									channel.guild.and_then(|id| state.guild(id)).map_or_else(
										|| translate("direct-messages"),
										|guild| guild.name.clone(),
									);
								let label = if row.mention_count > 0 {
									format!(
										"{name} · {scope} · {} {}",
										row.mention_count,
										translate("search-filter-mentions")
									)
								} else {
									format!("{name} · {scope}")
								};
								ui.push_id(row.channel.0, |ui| {
									let response = ui
										.add_sized(
											[ui.available_width(), 32.0],
											egui::Button::new(&label).truncate(),
										)
										.on_hover_text(translate(if row.target.is_some() {
											"inbox-open-mention"
										} else {
											"markdown-show-run-open-channel"
										}));
									if response.clicked() {
										target = Some(row);
									}
								});
							}
						});
				});
				d.content(|ui| {
					ui.horizontal_wrapped(|ui| {
						if ui
							.add_enabled(
								!self.previous.is_empty(),
								egui::Button::new(translate("search-page-previous-short")),
							)
							.clicked()
						{
							self.before = self.previous.pop().flatten();
							self.revision = None;
							self.failed = false;
						}
						if ui
							.add_enabled(
								self.page.next.is_some()
									&& self.previous.len() < MAX_NAV.div_ceil(INBOX_PAGE_SIZE),
								egui::Button::new(translate("search-page-next-short")),
							)
							.clicked()
						{
							self.previous.push(self.before);
							self.before = self.page.next;
							self.revision = None;
							self.failed = false;
						}
						if ui.button(translate("screen-body-refresh")).clicked() {
							self.before = None;
							self.previous.clear();
							self.revision = None;
							self.failed = false;
						}
					});
				});
			});
		if response.close {
			if let Some(id) = self.opener {
				ctx.memory_mut(|memory| memory.request_focus(id));
			}
			*self = Self::default();
		} else if let Some(row) = target {
			match state.open_inbox_row(scope, self.filter, row) {
				Ok(command) => {
					commands.extend(command);
					*self = Self::default();
					return Some(row.channel);
				}
				Err(_) => {
					self.failed = true;
					self.revision = None;
				}
			}
		} else if self.filter != filter {
			self.filter = filter;
			self.failed = false;
			self.before = None;
			self.previous.clear();
			self.revision = None;
		}
		None
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn frame(
		ctx: &egui::Context,
		inbox: &mut InboxUi,
		state: &mut State,
		events: Vec<egui::Event>,
		commands: &mut Vec<Command>,
		label: &str,
	) -> Option<egui::accesskit::NodeId> {
		let output = ctx.run_ui(
			egui::RawInput {
				screen_rect: Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(700.0, 550.0),
				)),
				events,
				..Default::default()
			},
			|ui| {
				inbox.button(ui, state);
				let _ = inbox.show(ctx, state, commands);
			},
		);
		let node = output
			.platform_output
			.accesskit_update
			.as_ref()
			.and_then(|update| {
				update
					.nodes
					.iter()
					.find(|(_, node)| {
						node.label().is_some_and(|value| value.contains(label))
							&& node.supports_action(egui::accesskit::Action::Click)
					})
					.map(|(id, _)| *id)
			});
		output.drop_without_applying_deltas();
		node
	}

	fn click(id: egui::accesskit::NodeId) -> Vec<egui::Event> {
		vec![egui::Event::AccessKitActionRequest(
			egui::accesskit::ActionRequest {
				action: egui::accesskit::Action::Click,
				target_tree: egui::accesskit::TreeId::ROOT,
				target_node: id,
				data: None,
			},
		)]
	}

	#[test]
	fn inbox_accessible_button_opens_mention_and_clears_on_account_change() {
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut state = test_support::notification_demo_state();
		let mut inbox = InboxUi::default();
		let mut commands = Vec::new();
		let entry = frame(
			&ctx,
			&mut inbox,
			&mut state,
			vec![],
			&mut commands,
			&translate("inbox-title"),
		)
		.unwrap();
		frame(
			&ctx,
			&mut inbox,
			&mut state,
			click(entry),
			&mut commands,
			"",
		);
		assert!(inbox.is_open());
		assert!(commands.is_empty(), "opening Inbox must not fetch history");
		let mentions = frame(
			&ctx,
			&mut inbox,
			&mut state,
			vec![],
			&mut commands,
			&translate("search-filter-mentions"),
		)
		.unwrap();
		frame(
			&ctx,
			&mut inbox,
			&mut state,
			click(mentions),
			&mut commands,
			"",
		);
		assert_eq!(inbox.filter, InboxFilter::Mentions);
		let row = state.inbox_page(InboxFilter::Mentions, None).rows[0];
		assert!(row.target.is_some());
		let name = state
			.conversation_name(state.channel(row.channel).unwrap())
			.to_owned();
		let destination =
			frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, &name).unwrap();
		frame(
			&ctx,
			&mut inbox,
			&mut state,
			click(destination),
			&mut commands,
			"",
		);
		assert!(!inbox.is_open());
		assert_eq!(state.selected, Some(row.channel));
		assert!(!commands.is_empty());
		inbox.scope = state.inbox_scope();
		state.generation += 1;
		frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, "");
		assert!(!inbox.is_open());
		assert!(inbox.page.rows.is_empty());
	}
	#[test]
	fn inbox_sidebar_entry_opens_real_messaging_modal_and_restores_focus() {
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut state = test_support::notification_demo_state();
		let mut view = crate::MessagingUi::default();
		let mut frame = |view: &mut crate::MessagingUi, events: Vec<egui::Event>, label: &str| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1024.0, 720.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					let _ = view.show(ui, &mut state);
				},
			);
			let node = output
				.platform_output
				.accesskit_update
				.as_ref()
				.and_then(|update| {
					update
						.nodes
						.iter()
						.find(|(_, node)| {
							node.label() == Some(label)
								&& node.supports_action(egui::accesskit::Action::Click)
						})
						.map(|(id, _)| *id)
				});
			output.drop_without_applying_deltas();
			node
		};
		let entry = frame(&mut view, vec![], &translate("inbox-title")).unwrap();
		frame(&mut view, click(entry), "");
		assert!(view.inbox.is_open());
		let opener = view.inbox.opener.unwrap();
		frame(&mut view, vec![], "");
		frame(
			&mut view,
			vec![egui::Event::Key {
				key: egui::Key::Escape,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}],
			"",
		);
		assert!(!view.inbox.is_open());
		assert_eq!(ctx.memory(|m| m.focused()), Some(opener));
	}
}
