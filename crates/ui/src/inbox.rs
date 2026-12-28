//! Session-only unread and mention navigation using the existing read-state ledger.
use crate::{
	design,
	i18n::{translate, translate_count},
	icons,
};
use client_core::{
	Command, MAX_NAV, State,
	notifications::{INBOX_PAGE_SIZE, InboxFilter, InboxPage, InboxRow},
};
use model::{Id, ReadingPreferences};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub struct InboxUi {
	scope: Option<(u64, Id)>,
	filter: InboxFilter,
	loaded: BTreeSet<Id>,
	page: InboxPage,
	has_more: bool,
	visible: Vec<InboxRow>,
	heights: BTreeMap<Id, f32>,
	layout: Option<(u32, u32, u32, bool, bool)>,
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
			self.page.rows.retain_mut(|row| {
				if let Some(current) = state.inbox_row(self.filter, row.channel) {
					*row = current;
					true
				} else {
					self.loaded.remove(&row.channel);
					self.heights.remove(&row.channel);
					false
				}
			});
			// Preserve measured offscreen heights across activity updates. The
			// visible card is remeasured on draw; stale geometry is only an estimate.
			// Fill holes in the visible list and restore a lookahead when the
			// service changes. Appended ordering never depends on an old cursor.
			if self.page.rows.is_empty() {
				self.load_more(state);
			} else {
				self.has_more = !state
					.inbox_page_excluding(self.filter, &self.loaded)
					.rows
					.is_empty();
			}
			self.revision = Some(state.inbox_revision());
		}
	}

	fn visible_read_rows(&self, current: &[InboxRow]) -> Vec<InboxRow> {
		current
			.iter()
			.copied()
			.filter(|row| {
				self.visible
					.iter()
					.any(|previous| previous.channel == row.channel)
			})
			.take(INBOX_PAGE_SIZE)
			.collect()
	}
	fn load_more(&mut self, state: &State) {
		let next = state.inbox_page_excluding(self.filter, &self.loaded);
		self.has_more = next.next.is_some();
		for row in next.rows {
			if self.loaded.len() < MAX_NAV && self.loaded.insert(row.channel) {
				self.page.rows.push(row);
			}
		}
	}
	pub fn show(
		&mut self,
		ctx: &egui::Context,
		state: &mut State,
		commands: &mut Vec<Command>,
		preferences: ReadingPreferences,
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
		let width = (ctx.content_rect().width() - 24.0).clamp(180.0, 490.0);
		let colors = design::palette_for(ctx);
		let layout = (
			width.to_bits(),
			ctx.pixels_per_point().to_bits(),
			egui::TextStyle::Body
				.resolve(&ctx.style_of(ctx.theme()))
				.size
				.to_bits(),
			preferences.compact_messages,
			preferences.show_avatars_in_compact,
		);
		if self.layout != Some(layout) {
			self.heights.clear();
			self.layout = Some(layout);
		}
		let mut visible = Vec::new();
		let mut load_more = false;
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
									self.visible.iter().any(|row| {
										state.can_mark_inbox_read(self.filter, row.channel)
									}),
									|ui| {
										icons::button(
											ui,
											icons::Icon::Check,
											28.0,
											&translate("inbox-mark-visible-read"),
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
						ui.horizontal(|ui| {
							let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
							for (tab, title) in [
								(InboxFilter::Unread, translate("inbox-unreads")),
								(InboxFilter::Mentions, translate("inbox-mentions")),
							] {
								let selected = filter == tab;
								let response = ui.add_sized(
									[width, 30.0],
									egui::Button::new(egui::RichText::new(&title).color(
										if selected {
											colors.text_strong
										} else {
											colors.muted
										},
									))
									.frame(false)
									.truncate(),
								);
								response.widget_info(|| {
									egui::WidgetInfo::selected(
										egui::Role::Button,
										ui.is_enabled(),
										selected,
										&title,
									)
								});
								if selected {
									ui.painter().hline(
										response.rect.x_range(),
										response.rect.bottom(),
										egui::Stroke::new(2.0, colors.accent),
									);
								}
								if response.clicked() {
									filter = tab;
								}
							}
						});
						ui.separator();
						let scroll = egui::ScrollArea::vertical()
							.id_salt(("inbox-rows", self.filter == InboxFilter::Mentions))
							.max_height(
								(ctx.content_rect().height() - anchor.bottom() - 116.0)
									.clamp(72.0, 490.0),
							)
							.show(ui, |ui| {
								if self.page.rows.is_empty() {
									ui.label(translate("inbox-empty"));
								}
								for row in self.page.rows.iter().copied() {
									let start = ui.next_widget_position().y;
									let height =
										self.heights.get(&row.channel).copied().unwrap_or(160.0);
									if start + height <= ui.clip_rect().top()
										|| start >= ui.clip_rect().bottom()
									{
										skip_card(ui, height);
										continue;
									}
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
										let card_width = ui.available_width();
										egui::Frame::new()
											.fill(colors.raised.to_opaque())
											.stroke(egui::Stroke::new(1.0, colors.border))
											.corner_radius(8)
											.inner_margin(10)
											.show(ui, |ui| {
												ui.set_width((card_width - 22.0).max(80.0));
												ui.horizontal(|ui| {
													if ui.available_width() >= 180.0 {
														let (rect, _) = ui.allocate_exact_size(
															egui::Vec2::splat(32.0),
															egui::Sense::hover(),
														);
														ui.painter().rect_filled(
															rect,
															8,
															colors.selected,
														);
														icons::paint(
															ui.painter(),
															icons::channel(channel.kind),
															egui::Rect::from_center_size(
																rect.center(),
																egui::Vec2::splat(18.0),
															),
															colors.text_strong,
														);
													}
													let context_width =
														(ui.available_width() - 72.0).max(20.0);
													ui.vertical(|ui| {
														ui.set_width(context_width);
														ui.add(
															egui::Label::new(design::semibold(
																ui,
																name.as_str(),
																14.0,
															))
															.truncate(),
														)
														.on_hover_text(&name);
														let breadcrumb = channel
															.parent_id
															.and_then(|id| state.channel(id))
															.filter(|parent| {
																parent.id != channel.id
																	&& parent.guild == channel.guild
																	&& state.can_view(parent.id)
															})
															.map_or(scope.clone(), |parent| {
																format!(
																	"{scope} › {}",
																	state.conversation_name(parent)
																)
															});
														ui.add(
															egui::Label::new(
																egui::RichText::new(&breadcrumb)
																	.small()
																	.color(colors.muted),
															)
															.truncate(),
														)
														.on_hover_text(breadcrumb);
													});
													let jump = format!(
														"{} · {label}",
														translate(if row.target.is_some() {
															"inbox-open-mention"
														} else {
															"inbox-open-conversation"
														})
													);
													if icons::button(
														ui,
														icons::Icon::ArrowRight,
														28.0,
														&jump,
													)
													.clicked()
													{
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
																	&format!(
																		"{} · {label}",
																		translate(
																			"timeline-unread-banner-mark-as-read"
																		)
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
												ui.separator();
												let previews =
													state.inbox_previews(self.filter, row.channel);
												if row.mention_count > 0 {
													ui.colored_label(
														colors.accent,
														translate_count(
															"inbox-mention-count",
															row.mention_count as usize,
															&[],
														),
													);
												}
												if previews.is_empty() {
													ui.weak(translate("inbox-preview-unavailable"));
												}
												for message in previews {
													message_preview(
														ui,
														state,
														message,
														preferences,
													);
												}
											});
										ui.add_space(6.0);
									});
									let end = ui.next_widget_position().y;
									self.heights.insert(row.channel, end - start);
									if visible.len() < INBOX_PAGE_SIZE
										&& start < ui.clip_rect().bottom()
										&& end > ui.clip_rect().top()
									{
										visible.push(row);
									}
								}
							});
						load_more = self.has_more
							&& self.loaded.len() < MAX_NAV
							&& scroll.content_size.y
								- scroll.state.clamped_offset().y
								- scroll.inner_rect.height()
								<= 100.0;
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
			let rows = self.visible_read_rows(&visible);
			self.visible = visible;
			if let Some(command) = state.prepare_inbox_page_read(scope, self.filter, &rows) {
				commands.push(command);
			}
		} else if let Some(channel) = mark {
			self.visible = visible;
			if let Some(command) = state.prepare_mark_inbox_read(scope, self.filter, channel) {
				commands.push(command);
			}
		} else if let Some(row) = target {
			self.visible = visible;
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
			self.loaded.clear();
			self.page = InboxPage::default();
			self.visible.clear();
			self.heights.clear();
			self.revision = None;
		} else {
			self.visible = visible;
			if load_more {
				self.load_more(state);
				ctx.request_repaint();
			}
		}
		None
	}
}

fn skip_card(ui: &mut egui::Ui, height: f32) {
	ui.add_space(height);
}

fn message_preview(
	ui: &mut egui::Ui,
	state: &State,
	message: &model::Message,
	preferences: ReadingPreferences,
) {
	let colors = design::palette(ui);
	let seconds = model::threads::snowflake_ms(message.id) / 1000;
	let author = state.message_author_name(message);
	let author_color = state
		.message_author_colors(message)
		.map_or(colors.text_strong, |role| {
			design::role_name_color(role.primary, colors.chat, colors.text_strong)
		});
	let time = crate::local_time::discord_timestamp(seconds, b't').unwrap_or_default();
	let body = |ui: &mut egui::Ui| {
		if crate::embeds::has_spoilers(message) {
			ui.weak(translate("attachments-spoiler-label"));
			return;
		}
		let mut job = egui::text::LayoutJob::default();
		let source = crate::mentions::MentionSource {
			state,
			channel: message.channel,
		};
		let emojis = crate::markdown::Formatted::parse(&message.content).append_chat_preview(
			&mut job,
			ui,
			&message.mentions,
			Some(&source),
			crate::mentions::known_roles(state, message.channel),
			&state.channels,
		);
		if job.text.is_empty() {
			ui.weak(translate("inbox-preview-unavailable"));
			return;
		}
		// The existing preview renderer uses inert text and local artwork;
		// links, media and profile actions are never requested from Inbox.
		job.wrap.max_width = ui.available_width().max(1.0);
		let galley = ui.painter().layout_job(job);
		let (rect, response) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
		ui.painter().galley(rect.min, galley.clone(), colors.text);
		crate::markdown::Formatted::paint_inline_preview_emojis(ui, rect.min, &galley, &emojis);
		response.widget_info(|| {
			egui::WidgetInfo::labeled(
				egui::Role::Label,
				ui.is_enabled(),
				crate::markdown::Formatted::inline_preview_text(&galley.job, &emojis),
			)
		});
	};
	let avatar = |ui: &mut egui::Ui, size: f32| {
		let (rect, response) =
			ui.allocate_exact_size(egui::Vec2::splat(size), egui::Sense::hover());
		design::paint_avatar(ui, author, size, rect);
		response
			.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, ui.is_enabled(), author));
	};
	if preferences.compact_messages {
		ui.horizontal_top(|ui| {
			let column = crate::timeline::compact_time_column(ui, colors.muted);
			crate::timeline::compact_header(
				ui,
				column,
				egui::FontId::proportional(12.0),
				true,
				|ui| {
					ui.label(egui::RichText::new(&time).size(12.0).color(colors.muted));
				},
			);
			if preferences.show_avatars_in_compact {
				avatar(ui, crate::timeline::COMPACT_AVATAR_SIZE);
			}
			ui.horizontal_wrapped(|ui| {
				ui.label(design::semibold(ui, author, 15.5).color(author_color));
				body(ui);
			});
		});
	} else {
		ui.horizontal_top(|ui| {
			avatar(ui, 40.0);
			ui.vertical(|ui| {
				ui.horizontal_wrapped(|ui| {
					ui.label(design::semibold(ui, author, 15.5).color(author_color));
					if let Some(stamp) = crate::local_time::discord_timestamp(seconds, b'f') {
						ui.label(egui::RichText::new(stamp).size(12.0).color(colors.muted));
					}
				});
				body(ui);
			});
		});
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
				let _ = inbox.show(ctx, state, commands, ReadingPreferences::default());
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
		let destination = frame(
			&ctx,
			&mut inbox,
			&mut state,
			vec![],
			&mut commands,
			&format!("{} · {name}", translate("inbox-open-mention")),
		)
		.unwrap();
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
	fn inbox_skipped_cards_preserve_measured_cursor_geometry() {
		let ctx = egui::Context::default();
		let out = ctx.run_ui(egui::RawInput::default(), |ui| {
			let start = ui.next_widget_position().y;
			egui::Frame::new().inner_margin(10).show(ui, |ui| {
				ui.label("rendered conversation");
			});
			ui.add_space(6.0);
			let end = ui.next_widget_position().y;
			let measured = end - start;
			for _ in 0..20 {
				skip_card(ui, measured);
			}
			let actual = ui.next_widget_position().y - end;
			assert!(
				(actual - 20.0 * measured).abs() < 1.0,
				"virtual offsets drift: {actual} vs {}",
				20.0 * measured
			);
		});
		out.drop_without_applying_deltas();
	}
	#[test]
	fn inbox_action_frames_replace_previous_visible_rows_even_when_ack_fails() {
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
			&translate("inbox-mark-visible-read"),
		)
		.unwrap();
		let rendered = inbox.visible.clone();
		assert!(rendered.len() >= 2);
		// Model a viewport that showed only the first row on the previous frame.
		// The following actual action draws both rows; the newly entered row
		// must not be sent, but it must become part of the next snapshot.
		inbox.visible.truncate(1);
		frame(
			&ctx,
			&mut inbox,
			&mut state,
			click(button),
			&mut commands,
			"",
		);
		let [Command::MarkAllRead { request, channels }] = commands.as_slice() else {
			panic!("one acknowledgement")
		};
		assert_eq!(channels.len(), 1);
		assert_eq!(
			inbox.visible, rendered,
			"the action frame must replace the viewport snapshot"
		);
		state
			.apply_read_state(client_core::read_state::Event::AllAck {
				request: *request,
				acked: 0,
				result: Err(client_core::auth::Failure::Ambiguous),
			})
			.unwrap();
		commands.clear();
		// No intervening idle frame: the next click uses both actually drawn rows.
		frame(
			&ctx,
			&mut inbox,
			&mut state,
			click(button),
			&mut commands,
			"",
		);
		let [Command::MarkAllRead { channels, .. }] = commands.as_slice() else {
			panic!("one retry")
		};
		assert!(channels.iter().any(|(id, _)| *id == rendered[1].channel));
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
			&translate("inbox-mark-visible-read"),
		)
		.unwrap();
		let expected: std::collections::BTreeSet<_> = inbox
			.visible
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
	fn inbox_preview_uses_only_retained_observations_and_never_loads_history() {
		let mut state = test_support::inbox_demo_state();
		let page = state.inbox_page(InboxFilter::Unread, None);
		let channel = page
			.rows
			.iter()
			.find(|row| {
				!state
					.inbox_previews(InboxFilter::Unread, row.channel)
					.is_empty()
			})
			.expect("populated resident")
			.channel;
		assert!(page.rows.iter().any(|row| {
			row.channel != channel
				&& state
					.inbox_previews(InboxFilter::Unread, row.channel)
					.is_empty()
		}));
		let ids: Vec<_> = state
			.inbox_previews(InboxFilter::Mentions, channel)
			.iter()
			.map(|message| message.id)
			.collect();
		assert!(ids.contains(&Id(1007)) && ids.contains(&Id(1009)));
		let author = state.inbox_previews(InboxFilter::Mentions, channel)[0]
			.author
			.id;
		use client_core::user_actions::Event as UserEvent;
		let apply = |state: &mut State, event| {
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::UserAction(event),
			})
		};
		apply(
			&mut state,
			UserEvent::Relationship {
				user: author,
				blocked: true,
			},
		);
		assert!(
			state
				.inbox_previews(InboxFilter::Mentions, channel)
				.is_empty()
		);
		let Command::UserAction {
			action, request, ..
		} = state.set_user_blocked(author, false).unwrap()
		else {
			panic!("unblock command")
		};
		assert!(
			state
				.inbox_previews(InboxFilter::Mentions, channel)
				.is_empty(),
			"pending unblock is not confirmed"
		);
		apply(
			&mut state,
			UserEvent::Written {
				action,
				request,
				result: Ok(()),
			},
		);
		assert!(
			!state
				.inbox_previews(InboxFilter::Mentions, channel)
				.is_empty()
		);

		let ctx = egui::Context::default();
		ctx.enable_accesskit();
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
		assert!(commands.is_empty());
		state.clear_cached_history();
		assert!(
			state
				.inbox_previews(InboxFilter::Unread, channel)
				.is_empty()
		);
		assert!(state.inbox_row_eligible(InboxFilter::Unread, channel));
		state.generation += 1;
		frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, "");
		assert!(!inbox.is_open());
		assert!(commands.is_empty());
	}
	#[test]
	fn inbox_narrow_popup_keeps_action_controls_inside_viewport() {
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut state = test_support::inbox_demo_state();
		let mut inbox = InboxUi::default();
		let mut commands = Vec::new();
		let size = egui::vec2(320.0, 600.0);
		let mut frame = |events: Vec<egui::Event>| {
			let output = ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
					events,
					..Default::default()
				},
				|ui| {
					inbox.button(ui, &state);
					let _ = inbox.show(
						&ctx,
						&mut state,
						&mut commands,
						ReadingPreferences::default(),
					);
				},
			);
			let opener = output
				.platform_output
				.accesskit_update
				.as_ref()
				.and_then(|u| {
					u.nodes
						.iter()
						.find(|(_, node)| {
							node.label() == Some(&translate("inbox-title"))
								&& node.supports_action(egui::accesskit::Action::Click)
						})
						.map(|(id, _)| *id)
				});
			output.drop_without_applying_deltas();
			opener
		};
		let entry = frame(vec![]).unwrap();
		frame(click(entry));
		for _ in 0..3 {
			frame(vec![]);
		}
		let rect = ctx
			.memory(|memory| memory.area_rect(egui::Id::unique("native-inbox")))
			.expect("popup rect");
		assert!(
			rect.left() >= 0.0 && rect.right() <= size.x + 1.0,
			"popup overflows narrow viewport: {rect:?}"
		);
		assert!(commands.is_empty());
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
		let row = inbox
			.page
			.rows
			.iter()
			.find(|row| {
				Some(row.channel) != selected
					&& state.can_mark_inbox_read(InboxFilter::Unread, row.channel)
			})
			.unwrap();
		let channel = state.channel(row.channel).unwrap();
		let name = state.conversation_name(channel);
		let single = format!(
			"{} · {name}",
			translate("timeline-unread-banner-mark-as-read")
		);
		let page = translate("inbox-mark-visible-read");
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
	fn inbox_scroll_loads_later_rows_even_when_unseen_activity_moves() {
		let ctx = egui::Context::default();
		ctx.enable_accesskit();
		let mut state = test_support::notification_demo_state();
		let template = state
			.channels
			.iter()
			.find(|c| c.guild.is_none() && c.supports_text())
			.unwrap()
			.clone();
		for n in 300..425 {
			let mut channel = template.clone();
			channel.id = Id(n);
			channel.last_message = Some(Id(n + 10_000));
			state.channels.push(channel);
		}
		state.invalidate_navigation();
		for n in 300..425 {
			state
				.apply_read_state(client_core::read_state::Event::Ack {
					channel: Id(n),
					message: Some(Id(n + 1000)),
					manual: false,
					mention_count: Some(1),
					version: None,
				})
				.unwrap();
		}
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
		frame(&ctx, &mut inbox, &mut state, vec![], &mut commands, "");
		assert_eq!(inbox.loaded.len(), INBOX_PAGE_SIZE);
		assert!(!inbox.loaded.contains(&Id(300)));
		state.observe_last_message(Id(300), Id(50_000));
		for _ in 0..100 {
			frame(
				&ctx,
				&mut inbox,
				&mut state,
				vec![
					egui::Event::PointerMoved(egui::pos2(120., 275.)),
					egui::Event::MouseWheel {
						phase: egui::TouchPhase::Move,
						source: egui::MouseWheelSource::Unknown,
						unit: egui::MouseWheelUnit::Point,
						delta: egui::vec2(0., -1400.),
						modifiers: egui::Modifiers::NONE,
					},
				],
				&mut commands,
				"",
			);
			if !inbox.has_more {
				break;
			}
		}
		assert!(inbox.is_open());
		assert!(
			!inbox.has_more,
			"scroll must reach all loaded pages: {}",
			inbox.loaded.len()
		);
		assert!((300..425).all(|id| inbox.loaded.contains(&Id(id))));
		assert_eq!(inbox.page.rows.len(), inbox.loaded.len());
		assert!(inbox.visible.len() <= INBOX_PAGE_SIZE);
		let last_visible = inbox.visible.clone();
		assert!(!last_visible.is_empty());
		let unseen = inbox
			.page
			.rows
			.iter()
			.find(|row| !last_visible.iter().any(|seen| seen.channel == row.channel))
			.copied()
			.unwrap();
		let current = [last_visible[0], unseen];
		assert_eq!(
			inbox.visible_read_rows(&current),
			vec![last_visible[0]],
			"a scroll and mark in the same frame must not acknowledge a newly visible row"
		);
		assert!(commands.is_empty());
	}
	#[test]
	fn delayed_authoritative_ack_clears_only_confirmed_inbox_failure_targets() {
		use client_core::{auth::Failure, read_state::Event};
		let mut state = test_support::notification_demo_state();
		let rows = state.inbox_page(InboxFilter::Unread, None).rows;
		let scope = state.inbox_scope().unwrap();
		let command = state
			.prepare_inbox_page_read(scope, InboxFilter::Unread, &rows)
			.unwrap();
		let Command::MarkAllRead { request, channels } = command else {
			panic!("page read")
		};
		assert!(channels.len() > 1);
		state
			.apply_read_state(Event::AllAck {
				request,
				acked: 0,
				result: Err(Failure::Ambiguous),
			})
			.unwrap();
		assert!(state.inbox_read_failed());
		let (channel, target) = channels[0];
		let ack = |channel, message, manual| Event::Ack {
			channel,
			message,
			manual,
			mention_count: None,
			version: None,
		};
		state
			.apply_read_state(ack(channel, Some(Id(target.0.saturating_sub(1))), false))
			.unwrap();
		assert!(state.inbox_read_failed());
		state
			.apply_read_state(ack(channel, Some(target), true))
			.unwrap();
		assert!(state.inbox_read_failed());
		state
			.apply_read_state(ack(channel, Some(target), false))
			.unwrap();
		assert!(state.inbox_read_failed(), "other failed targets remain");
		for (channel, target) in channels.into_iter().skip(1) {
			state
				.apply_read_state(ack(channel, Some(target), false))
				.unwrap();
		}
		assert!(!state.inbox_read_failed());
	}
	#[test]
	fn inbox_compact_avatar_preference_changes_read_only_message_row() {
		let state = test_support::inbox_demo_state();
		let row = state
			.inbox_page(InboxFilter::Unread, None)
			.rows
			.into_iter()
			.find(|row| {
				!state
					.inbox_previews(InboxFilter::Unread, row.channel)
					.is_empty()
			})
			.unwrap();
		let message = state.inbox_previews(InboxFilter::Unread, row.channel)[0];
		for (compact, avatars, expected) in [
			(false, false, true),
			(true, false, false),
			(true, true, true),
		] {
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			let preferences = ReadingPreferences {
				compact_messages: compact,
				show_avatars_in_compact: avatars,
				..Default::default()
			};
			let output = ctx.run_ui(egui::RawInput::default(), |ui| {
				message_preview(ui, &state, message, preferences);
			});
			let nodes = &output
				.platform_output
				.accesskit_update
				.as_ref()
				.unwrap()
				.nodes;
			let name = state.message_author_name(message);
			assert_eq!(
				nodes
					.iter()
					.any(|(_, node)| node.role() == egui::accesskit::Role::Image
						&& node.label() == Some(name)),
				expected
			);
			assert!(nodes.iter().any(|(_, node)| {
				node.label()
					.or_else(|| node.value())
					.is_some_and(|text| text.contains(name))
			}));
			output.drop_without_applying_deltas();
		}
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
