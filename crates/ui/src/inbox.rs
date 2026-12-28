//! Session-only unread and mention navigation using the existing read-state ledger.
use crate::{
	design,
	i18n::{translate, translate_count},
	icons,
};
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
	opener: Option<(egui::Id, egui::Rect, egui::LayerId)>,
	anchor_pass: u64,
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
				icons::toggle(
					ui,
					icons::Icon::Inbox,
					28.0,
					self.is_open(),
					&translate("inbox-title"),
				)
			})
			.inner;
		if response.clicked() {
			if self.is_open() {
				*self = Self::default();
			} else {
				*self = Self {
					scope: state.inbox_scope(),
					opener: Some((response.id, response.rect, response.layer_id)),
					anchor_pass: ui.ctx().cumulative_pass_nr(),
					..Self::default()
				};
			}
		} else if self.is_open() && self.opener.is_some_and(|(id, _, _)| id == response.id) {
			self.opener = Some((response.id, response.rect, response.layer_id));
			self.anchor_pass = ui.ctx().cumulative_pass_nr();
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
		let (opener, anchor, layer) = self.opener?;
		if self.anchor_pass != ctx.cumulative_pass_nr()
			|| ctx.memory(|memory| memory.top_modal_layer().is_some())
		{
			*self = Self::default();
			return None;
		}
		if ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
			ctx.memory_mut(|memory| memory.request_focus(opener));
			*self = Self::default();
			ctx.request_repaint();
			return None;
		}
		self.refresh(state);
		let mut filter = self.filter;
		let mut target: Option<InboxRow> = None;
		let mut close = false;
		let mut mark = None;
		let mut all = false;
		let mut open = true;
		let width = (ctx.content_rect().width() - 24.0).clamp(180.0, 460.0);
		let colors = design::palette_for(ctx);
		let response =
			egui::Popup::new(egui::Id::unique("native-inbox"), ctx.clone(), anchor, layer)
				.anchor_widget(opener)
				.accessible_name(translate("inbox-title"))
				.align(egui::RectAlign::BOTTOM_END)
				.gap(8.0)
				.width(width)
				.close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
				.open_bool(&mut open)
				.frame(
					egui::Frame::new()
						.fill(colors.sidebar.to_opaque())
						.stroke(egui::Stroke::new(1.0, colors.border))
						.corner_radius(10)
						.inner_margin(12),
				)
				.show(|ui| {
					ui.set_width(width - 24.0);
					ui.horizontal(|ui| {
						icons::inline(ui, icons::Icon::Inbox, 20.0, colors.muted);
						ui.label(design::semibold(ui, translate("inbox-title"), 16.0));
						ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
							close = icons::button(
								ui,
								icons::Icon::Close,
								28.0,
								&translate("search-pins-popout-close"),
							)
							.clicked();
							if ui
								.add_enabled_ui(
									self.page.rows.iter().any(|row| {
										state.can_mark_inbox_read(self.filter, row.channel)
									}),
									|ui| {
										icons::button(
											ui,
											icons::Icon::Check,
											28.0,
											&translate("inbox-mark-page-read"),
										)
									},
								)
								.inner
								.clicked()
							{
								all = true;
							}
						});
					});
					ui.separator();
					{
						if state.inbox_read_failed() {
							ui.colored_label(colors.warning, translate("inbox-read-failed"));
						}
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
								translate("inbox-mentions"),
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
							.max_height(
								(ctx.content_rect().height() - anchor.bottom() - 168.0)
									.clamp(72.0, 440.0),
							)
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
											"{name} · {scope} · {}",
											translate_count(
												"inbox-mention-count",
												row.mention_count as usize,
												&[]
											)
										)
									} else {
										format!("{name} · {scope}")
									};
									ui.push_id(row.channel.0, |ui| {
										ui.horizontal(|ui| {
											icons::inline(
												ui,
												icons::channel(channel.kind),
												17.0,
												colors.muted,
											);
											let mark_width = 32.0;
											let response = ui
												.add_sized(
													[
														(ui.available_width() - mark_width)
															.max(40.0),
														32.0,
													],
													egui::Button::new(&label).truncate(),
												)
												.on_hover_text(&label);
											if response.clicked() {
												target = Some(row);
											}
											if ui
												.add_enabled_ui(
													state.can_mark_inbox_read(
														self.filter,
														row.channel,
													),
													|ui| {
														icons::button(
															ui,
															icons::Icon::Check,
															28.0,
															&translate(
																"timeline-unread-banner-mark-as-read",
															),
														)
													},
												)
												.inner
												.clicked()
											{
												mark = Some(row.channel);
											}
										});
									});
								}
							});
					}
					{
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
					}
				});
		if close || !open || response.is_none() {
			// A popover has no modal layer. Restore keyboard focus on Escape/close only;
			// an outside pointer click belongs to its new destination.
			if close {
				ctx.memory_mut(|memory| memory.request_focus(opener));
			}
			*self = Self::default();
			ctx.request_repaint();
		} else if all {
			if let Some(command) =
				state.prepare_inbox_page_read(scope, self.filter, &self.page.rows)
			{
				commands.push(command);
			}
		} else if let Some(channel) = mark {
			if let Some(command) = state.prepare_mark_inbox_read(scope, self.filter, channel) {
				commands.push(command);
			}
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
						(node.label().is_some_and(|value| value.contains(label))
							&& node.supports_action(egui::accesskit::Action::Click)
							&& !node.is_disabled())
							|| (label == translate("inbox-read-failed")
								&& node.label().or_else(|| node.value()) == Some(label))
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
			&translate("inbox-mentions"),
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
	fn inbox_page_read_button_only_sends_displayed_channel_ids() {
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
		let button = frame(
			&ctx,
			&mut inbox,
			&mut state,
			vec![],
			&mut commands,
			&translate("inbox-mark-page-read"),
		)
		.unwrap();
		let expected: std::collections::BTreeSet<_> = inbox
			.page
			.rows
			.iter()
			.filter(|row| state.can_mark_inbox_read(InboxFilter::Unread, row.channel))
			.map(|row| row.channel)
			.collect();
		assert!(!expected.is_empty());
		frame(
			&ctx,
			&mut inbox,
			&mut state,
			click(button),
			&mut commands,
			"",
		);
		assert!(inbox.is_open());
		let [Command::MarkAllRead { channels, .. }] = commands.as_slice() else {
			panic!("expected one explicit scoped acknowledgement")
		};
		let actual: std::collections::BTreeSet<_> = channels.iter().map(|(id, _)| *id).collect();
		assert_eq!(actual, expected);
	}
	#[test]
	fn inbox_read_failures_are_visible_and_retryable_without_selecting_channels() {
		use client_core::{auth::Failure, read_state::Event};
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut state = test_support::notification_demo_state();
		let selected = state.selected;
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
		let single = translate("timeline-unread-banner-mark-as-read");
		let page = translate("inbox-mark-page-read");
		let warning = translate("inbox-read-failed");
		for label in [&single, &page] {
			let button = frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, label).unwrap();
			frame(
				&ctx,
				&mut inbox,
				&mut state,
				click(button),
				&mut commands,
				"",
			);
			let failed = commands.pop().expect("read command");
			let affected: Vec<_> = match &failed {
				Command::MarkRead { channel, .. } => {
					assert_ne!(Some(*channel), selected);
					vec![*channel]
				}
				Command::MarkAllRead { channels, .. } => {
					assert!(
						channels
							.iter()
							.any(|(channel, _)| Some(*channel) != selected)
					);
					channels.iter().map(|(channel, _)| *channel).collect()
				}
				_ => panic!("expected read command"),
			};
			let failure = || match &failed {
				Command::MarkRead {
					channel,
					message,
					request,
					..
				} => Event::Result {
					channel: *channel,
					message: *message,
					request: *request,
					result: Err(Failure::Network),
				},
				Command::MarkAllRead { request, .. } => Event::AllAck {
					request: *request,
					acked: 0,
					result: Err(Failure::Ambiguous),
				},
				_ => unreachable!(),
			};
			state.apply_read_state(failure()).unwrap();
			assert!(state.inbox_read_failed());
			assert!(
				frame(
					&ctx,
					&mut inbox,
					&mut state,
					vec![],
					&mut commands,
					&warning
				)
				.is_some()
			);
			assert!(frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, label).is_some());
			assert!(
				affected
					.iter()
					.all(|channel| state.can_mark_inbox_read(InboxFilter::Unread, *channel))
			);
			assert_eq!(state.selected, selected);
			let retry = frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, label).unwrap();
			frame(
				&ctx,
				&mut inbox,
				&mut state,
				click(retry),
				&mut commands,
				"",
			);
			assert!(!state.inbox_read_failed());
			state.apply_read_state(failure()).unwrap();
			assert!(
				!state.inbox_read_failed(),
				"old results must not contaminate the retry"
			);
			let result = match commands.pop().expect("retry read command") {
				Command::MarkRead {
					channel,
					message,
					request,
					..
				} => Event::Result {
					channel,
					message,
					request,
					result: Ok(()),
				},
				Command::MarkAllRead { channels, request } => Event::AllAck {
					request,
					acked: channels.len(),
					result: Ok(()),
				},
				_ => panic!("expected read retry"),
			};
			state.apply_read_state(result).unwrap();
			assert!(!state.inbox_read_failed());
			assert!(
				affected
					.iter()
					.all(|channel| !state.can_mark_inbox_read(InboxFilter::Unread, *channel))
			);
			assert!(
				frame(
					&ctx,
					&mut inbox,
					&mut state,
					vec![],
					&mut commands,
					&warning
				)
				.is_none()
			);
		}
		state.generation += 1;
		assert!(!state.inbox_read_failed());
		frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, "");
		assert!(!inbox.is_open());
	}
	#[test]
	fn inbox_header_entry_opens_real_messaging_popover_and_restores_focus() {
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut state = test_support::notification_demo_state();
		let reply = state.timeline.iter().next().unwrap().id;
		state.reply = Some(client_core::Reply::to(reply));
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
		for _ in 0..2 {
			frame(&mut view, vec![], "");
		}
		let composer = ctx
			.memory(|memory| memory.focused())
			.expect("composer focused");
		assert!(ctx.read_response(composer).is_some());
		frame(&mut view, click(entry), "");
		assert!(view.inbox.is_open());
		let opener = view.inbox.opener.unwrap().0;
		frame(&mut view, vec![], "");
		ctx.memory_mut(|memory| memory.request_focus(composer));
		frame(&mut view, vec![], "");
		assert_eq!(ctx.memory(|memory| memory.focused()), Some(composer));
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
		for _ in 0..3 {
			frame(&mut view, vec![], "");
		}
		assert_eq!(ctx.memory(|m| m.top_modal_layer()), None);
		assert_eq!(ctx.memory(|m| m.focused()), Some(opener));
		assert_eq!(state.reply, Some(client_core::Reply::to(reply)));
	}
	#[test]
	fn inbox_accessible_mentions_use_the_localized_noun_and_count() {
		use crate::i18n::{Language, set_current};
		set_current(Language::Czech);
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
		let noun = translate("inbox-mentions");
		assert_ne!(noun, translate("search-filter-mentions"));
		let mentions = frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, &noun).unwrap();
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
		let count = translate_count("inbox-mention-count", row.mention_count as usize, &[]);
		assert!(frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, &count).is_some());
		assert!(commands.is_empty());
	}
}
