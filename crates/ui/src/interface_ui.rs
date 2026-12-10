//! Generic renderer for a plugin's declarative interface tree ([`extensions::InterfaceUi`]):
//! the host paints rows with indent, icon, tint, badge, emphasis and a selected fill, and
//! routes clicks back through the plugin's declared `interface_click` panel action, with
//! `double_clicked` marking double clicks and Enter on a focused row. The renderer knows
//! nothing about servers, voice or any particular product: the tree is data; only the
//! dock's server tiles, the native controls and native join rows are the host's own,
//! painted and run from its own state.
use crate::{MessagingUi, design, icons};
use client_core::{Command, State, voice::Phase};
use egui::RichText;
use model::Id;

/// Tree rows: the slim lines the channel list uses.
const ROW: f32 = 22.0;
/// Horizontal step between tree levels.
const INDENT: f32 = 14.0;
/// Row glyphs.
const GLYPH: f32 = 14.0;
/// Dock tiles in the bottom control row.
const DOCK: f32 = 24.0;

/// The interface one enabled granted plugin last returned, with its owning plugin id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginInterface {
	pub plugin: String,
	pub tree: extensions::InterfaceUi,
}

/// Which host page a page control (Friends/Messages) opened in place of the
/// plugin's tree and window; Tree is the plugin layout itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum InterfacePage {
	#[default]
	Tree,
	Friends,
	Messages,
}

/// Maps a tree row's glyph onto the icons the host already paints.
fn icon(icon: extensions::InterfaceIcon) -> icons::Icon {
	match icon {
		extensions::InterfaceIcon::Speaker => icons::Icon::Speaker,
		extensions::InterfaceIcon::MicrophoneSlash => icons::Icon::MicrophoneSlash,
		extensions::InterfaceIcon::HeadphonesSlash => icons::Icon::HeadphonesSlash,
		extensions::InterfaceIcon::ChevronDown => icons::Icon::ChevronDown,
		extensions::InterfaceIcon::ChevronRight => icons::Icon::ChevronRight,
		extensions::InterfaceIcon::Server => icons::Icon::Servers,
		extensions::InterfaceIcon::Hash => icons::Icon::Hash,
		extensions::InterfaceIcon::Gear => icons::Icon::Gear,
		extensions::InterfaceIcon::HangUp => icons::Icon::HangUp,
	}
}

/// A row's semantic tint, mapped onto the host palette.
fn tint(
	tint: Option<extensions::InterfaceTint>,
	colors: &design::Palette,
	fallback: egui::Color32,
) -> egui::Color32 {
	match tint {
		Some(extensions::InterfaceTint::Positive) => colors.positive,
		Some(extensions::InterfaceTint::Danger) => colors.danger,
		Some(extensions::InterfaceTint::Muted) => colors.muted,
		None => fallback,
	}
}

impl MessagingUi {
	/// The client surface between the title bar and the overlays while a plugin interface is
	/// active: the tree pane, with the host's call stage or a conversation beside it when the
	/// plugin asked for one, or a host page (Friends, or the direct-message list) in place of
	/// both while its control is on. Stands in for the navigation, conversation and member
	/// panes.
	pub(super) fn show_plugin_interface(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		interface: &PluginInterface,
	) {
		// The member pane is replaced too, so its subscription closes as when the pane hides.
		if state.members.is_some() {
			commands.push(state.close_members());
		}
		match self.interface_page {
			InterfacePage::Friends | InterfacePage::Messages => {
				self.interface_page_pane(ui, state, commands, interface);
				// A call stage in its conversation raises watch requests too, applied after it.
				self.apply_stream_preview_watch(state, commands);
				return;
			}
			InterfacePage::Tree => {}
		}
		let pane = egui::Frame::new()
			.fill(design::section_surface(
				ui,
				design::window_palette(ui).sidebar,
				design::ImageSection::ChannelList,
			))
			.inner_margin(0);
		let chat = match &interface.tree.window {
			Some(extensions::InterfaceWindow::Chat { channel_id }) => {
				channel_id.parse().ok().map(Id)
			}
			_ => None,
		};
		self.select_interface_chat(state, chat, commands);
		if let Some(window) = &interface.tree.window {
			egui::Panel::left("plugin-interface")
				.resizable(true)
				.resize_line_stroke(
					design::resize_line_edge(ui).0,
					design::resize_line_edge(ui).1,
				)
				.show_separator_line(false)
				.default_size(280.0)
				.size_range(200.0..=480.0)
				.frame(pane)
				.show(ui, |ui| {
					self.plugin_interface_pane(ui, state, commands, interface)
				});
			egui::CentralPanel::default()
				.frame(window_frame(ui))
				.show(ui, |ui| match window {
					extensions::InterfaceWindow::Call => self.interface_call(ui, state, commands),
					extensions::InterfaceWindow::Chat { .. } => {
						self.interface_chat(ui, state, chat, commands)
					}
				});
		} else {
			egui::CentralPanel::default().frame(pane).show(ui, |ui| {
				self.plugin_interface_pane(ui, state, commands, interface)
			});
		}
		// The stage raises watch requests that apply after the panes, as beside the channel list.
		self.apply_stream_preview_watch(state, commands);
	}

	/// A page control's pane in place of the tree and window: the client's own Friends page
	/// or direct-message list, full width, since the plugin's slim window leaves no room for
	/// a tree beside it. A conversation opened there shows in the same pane. A server voice
	/// channel shows its stage, with the call's controls, while its call is in progress (a
	/// friend's profile Join), and its text otherwise (a followed chat link). The control row
	/// stays, so the toggles and the call controls remain reachable.
	fn interface_page_pane(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		interface: &PluginInterface,
	) {
		self.interface_control_row(ui, state, commands, interface);
		egui::CentralPanel::default()
			.frame(window_frame(ui))
			.show(ui, |ui| {
				// As above the usual Friends page and conversations: the incoming-call banner,
				// and an open DM's call stage with its camera, screen and hang-up controls.
				let ringing = state.voice.incoming;
				self.call_bar(ui, state, commands, None);
				// A call answered here opens its conversation once it starts, so its stage, with
				// the call's controls, shows: the plugin's own row may carry none.
				if let Some(channel) = ringing {
					self.open_once_started(state, None, channel, commands);
				}
				// The server voice channel of the call in progress shows its stage: the plugin's
				// own row may carry no call controls. Its text stays for any other.
				let call = state.voice.active.as_ref().map(|call| call.channel);
				match state.selected {
					None => match self.interface_page {
						// The pane only runs for the Friends and Messages pages, so Tree is its
						// harmless default and keeps the Friends page.
						InterfacePage::Friends | InterfacePage::Tree => {
							self.friends_page(ui, state, commands)
						}
						InterfacePage::Messages
							if self.requests.page
								== crate::message_requests::HomePage::Requests =>
						{
							self.message_requests_page(ui, state, commands);
						}
						InterfacePage::Messages => self.interface_dm_list(ui, state, commands),
					},
					Some(channel)
						if call == Some(channel)
							&& state.can_view(channel)
							&& state.channel(channel).is_some_and(|known| known.kind == 2) =>
					{
						self.voice_channel(ui, state, channel, commands);
					}
					Some(_) => self.interface_conversation(ui, state, commands),
				}
			});
	}

	/// The Messages page's direct-message list: message requests, pinned DMs, then every
	/// direct and group conversation. Picking a row selects it through the usual path, so
	/// its conversation shows in this pane.
	fn interface_dm_list(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let colors = design::palette(ui);
		let language = self.language;
		egui::Frame::new()
			.inner_margin(egui::Margin::symmetric(16, 8))
			.show(ui, |ui| {
				ui.horizontal(|ui| {
					ui.set_min_height(32.0);
					ui.spacing_mut().item_spacing.x = 8.0;
					icons::inline(ui, icons::Icon::Threads, 20.0, colors.muted);
					ui.label(
						design::semibold(ui, language.text("direct-messages"), 16.0)
							.color(colors.text_strong),
					);
				});
			});
		ui.separator();
		// No guild banner here; a stale count from the normal layout would blank rows.
		self.banner_rows = 0;
		if let Some(id) = self.channel_list(ui, state)
			&& let Some(command) = state.select(id)
		{
			commands.push(command);
		}
		self.apply_voice_join(state, commands);
		if self.channel_preferences_changed {
			self.channel_cache.invalidate();
		}
	}

	/// Opens the chat window's channel through the usual selection path, once per requested
	/// channel, so its history loads and access is rechecked like a channel-list click. The
	/// request counts as applied only once its channel is selected: a channel that is not
	/// loaded or viewable yet is retried on later frames, without selection side effects.
	fn select_interface_chat(
		&mut self,
		state: &mut State,
		chat: Option<Id>,
		commands: &mut Vec<Command>,
	) {
		if self.interface_chat == chat {
			return;
		}
		self.interface_chat = None;
		let Some(channel) = chat else {
			return;
		};
		if state.selected != Some(channel) {
			if !state.can_view(channel)
				|| !state
					.channel(channel)
					.is_some_and(|known| known.supports_text())
			{
				return;
			}
			if let Some(command) = state.select(channel) {
				commands.push(command);
			}
			if state.selected != Some(channel) {
				return;
			}
		}
		self.interface_chat = chat;
	}

	/// The host's native call stage for the active call. The plugin only asked for the window;
	/// which call shows stays the host's own, and only while its channel stays viewable.
	fn interface_call(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let channel = state.voice.active.as_ref().map(|call| call.channel);
		if let Some(channel) = channel
			&& state.channel(channel).is_some()
			&& state.can_view(channel)
		{
			self.voice_channel(ui, state, channel, commands);
		}
	}

	/// The selected conversation, rendered as in the usual layout, once selection has opened
	/// the requested channel. Native navigation afterwards (a link, an invite, the switcher)
	/// moves the window along to the newly selected conversation instead of blanking it. A
	/// pending request, or an inaccessible or non-text selection, leaves the window empty.
	fn interface_chat(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		chat: Option<Id>,
		commands: &mut Vec<Command>,
	) {
		if chat.is_none() || self.interface_chat != chat {
			return;
		}
		self.interface_conversation(ui, state, commands);
	}

	/// The selected conversation as in the usual layout; nothing for an inaccessible or
	/// non-text selection.
	fn interface_conversation(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let Some(channel) = state.selected.filter(|channel| {
			state.can_view(*channel)
				&& state
					.channel(*channel)
					.is_some_and(|known| known.supports_text())
		}) else {
			return;
		};
		self.conversation(ui, state, channel, commands, None);
	}

	/// The tree pane: the plugin's native control row, then its rows.
	fn plugin_interface_pane(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		interface: &PluginInterface,
	) {
		self.interface_control_row(ui, state, commands, interface);
		self.interface_tree(ui, state, interface);
		// A double-clicked native join row runs the channel list's own join path.
		self.apply_voice_join(state, commands);
	}

	/// The bottom control row: the plugin's dock, then its native controls at the right.
	fn interface_control_row(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		interface: &PluginInterface,
	) {
		egui::Panel::bottom("plugin-interface-controls")
			.show_separator_line(!design::has_window_background(ui))
			.frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)))
			.show(ui, |ui| {
				self.interface_controls(ui, state, commands, interface)
			});
	}

	/// The plugin's chosen native controls, left to right, at the right of the bottom row:
	/// the account card's own buttons, sending the same commands, and the Friends and Messages toggles.
	/// Settings is appended when missing, so the user can always reach the extension settings
	/// and turn the plugin off; Disconnect shows only during a call. Every control is as tall
	/// as Settings, so the row keeps its height whatever the plugin lists.
	fn interface_controls(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
		interface: &PluginInterface,
	) {
		use extensions::InterfaceControl;
		let listed = &interface.tree.controls;
		let appended =
			(!listed.contains(&InterfaceControl::Settings)).then_some(InterfaceControl::Settings);
		let in_call = state.voice.active.is_some();
		ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
			ui.spacing_mut().item_spacing.x = 2.0;
			// Right to left: the rightmost control is laid out first.
			let shown = appended
				.into_iter()
				.chain(listed.iter().rev().copied())
				.filter(|control| in_call || *control != InterfaceControl::Disconnect);
			for (index, control) in shown.enumerate() {
				if index > 0 {
					ui.add_space(4.0);
				}
				match control {
					InterfaceControl::Settings => {
						let settings = icons::button(
							ui,
							icons::Icon::Gear,
							32.0,
							&crate::i18n::translate("user-settings"),
						);
						if settings.clicked() {
							self.settings.open = true;
							egui::Popup::close_all(ui.ctx());
						}
					}
					InterfaceControl::Deafen => {
						self.mute_toggle_with_settings(ui, state, commands, true)
					}
					InterfaceControl::Mute => {
						self.mute_toggle_with_settings(ui, state, commands, false)
					}
					InterfaceControl::Disconnect => self.interface_disconnect(ui, state, commands),
					InterfaceControl::Friends => self.interface_friends(ui, state),
					InterfaceControl::Messages => self.interface_messages(ui, state),
				}
			}
			self.interface_dock(ui, state, interface);
		});
	}

	/// The Friends control: toggles the client's own Friends page in place of the plugin's
	/// tree and window, opening it as the rail's Friends button does, so the title bar and
	/// pane agree with the page. Clicking while the page or one of its conversations shows
	/// closes back to the tree.
	fn interface_friends(&mut self, ui: &mut egui::Ui, state: &mut State) {
		let label = crate::i18n::translate("friends");
		let on = self.interface_page == InterfacePage::Friends;
		if !icons::toggle(ui, icons::Icon::People, 32.0, on, &label).clicked() {
			return;
		}
		if on {
			self.interface_page = InterfacePage::Tree;
			return;
		}
		self.requests.page = Default::default();
		state.open_home();
		self.guild = None;
		// Home deselected the plugin's chat, so its window reopens it once the page closes.
		self.interface_chat = None;
		self.interface_page = InterfacePage::Friends;
	}

	/// The Messages control: toggles the client's direct-message list in place of the
	/// plugin's tree and window. With a conversation open it returns to the list; with
	/// nothing open it closes back to the tree.
	fn interface_messages(&mut self, ui: &mut egui::Ui, state: &mut State) {
		let label = crate::i18n::translate("direct-messages");
		let on = self.interface_page == InterfacePage::Messages;
		if !icons::toggle(ui, icons::Icon::Threads, 32.0, on, &label).clicked() {
			return;
		}
		if on && (state.selected.is_some() || self.requests.page != Default::default()) {
			self.requests.page = Default::default();
			state.open_home();
			self.guild = None;
			self.interface_chat = None;
			return;
		}
		if on {
			self.interface_page = InterfacePage::Tree;
		} else {
			self.requests.page = Default::default();
			state.open_home();
			self.guild = None;
			self.interface_chat = None;
			self.interface_page = InterfacePage::Messages;
		}
	}

	/// The account card's hang-up button for the active call, or its dismiss button once the
	/// call failed.
	fn interface_disconnect(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		commands: &mut Vec<Command>,
	) {
		let Some(phase) = state.voice.active.as_ref().map(|call| call.phase) else {
			return;
		};
		let leave = ui
			.add_enabled_ui(!state.demo, |ui| {
				icons::button(
					ui,
					icons::Icon::HangUp,
					32.0,
					&crate::i18n::translate(if phase == Phase::Failed {
						"voice-voice-card-section-dismiss-call"
					} else {
						"voice-voice-card-section-disconnect"
					}),
				)
			})
			.inner;
		if leave.clicked()
			&& let Some(command) = state.leave_call()
		{
			commands.push(command);
		}
	}

	/// The plugin's dock at the left of the control row: small server tiles in dock order,
	/// then the client's own add-a-server tile when asked. Items overflow into horizontal
	/// scrolling without wrapping, and the row's height never grows.
	fn interface_dock(&mut self, ui: &mut egui::Ui, state: &State, interface: &PluginInterface) {
		if interface.tree.dock.is_empty() && !interface.tree.add_server {
			return;
		}
		let area = ui.available_rect_before_wrap();
		ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
			// A plain wheel over the dock scrolls it, like any other single-direction area.
			ui.style_mut().always_scroll_the_only_direction = true;
			egui::ScrollArea::horizontal()
				.min_scrolled_width(0.0)
				.id_salt("plugin-interface-dock")
				.auto_shrink([false, false])
				.scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
				.show(ui, |ui| {
					ui.set_min_height(area.height());
					ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
						ui.spacing_mut().item_spacing.x = 6.0;
						for item in &interface.tree.dock {
							self.interface_dock_item(ui, state, &interface.plugin, item);
						}
						if interface.tree.add_server {
							self.add_server_tile(ui, state, DOCK);
						}
					});
				});
		});
	}

	/// One dock item: the loaded server's icon through the rail's own painting and cache, the
	/// label's initials otherwise, an accent ring when selected, and the label on hover.
	/// Clicks, double clicks and keyboard activation route the item's id exactly like a row's;
	/// without the plugin's declared `interface_click` action the tile is inert.
	fn interface_dock_item(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		plugin: &str,
		item: &extensions::InterfaceDockItem,
	) {
		let unknown;
		let guild = item
			.guild_id
			.as_deref()
			.and_then(|id| id.parse().ok())
			.and_then(|id| state.guild(Id(id)));
		let guild = match guild {
			Some(known) => known,
			None => {
				unknown = model::Guild {
					default_message_notifications: None,
					stickers: None,
					emojis: None,
					id: Id(0),
					name: item.label.clone(),
					icon: None,
					banner: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
				};
				&unknown
			}
		};
		let declared = self
			.extensions
			.panel_action_declared(plugin, extensions::INTERFACE_CLICK_ACTION);
		let response = if declared {
			self.avatars
				.show_guild_dock(ui, guild, item.selected, state.demo, DOCK, &item.label)
		} else {
			self.avatars
				.paint_guild_dock(ui, guild, item.selected, state.demo, DOCK)
		};
		if item.selected {
			ui.painter().rect_stroke(
				response.rect,
				(DOCK * 0.3) as u8,
				egui::Stroke::new(2.0, design::palette(ui).accent),
				egui::StrokeKind::Inside,
			);
		}
		let double = opened(ui, &response);
		if response.clicked() {
			self.extensions
				.invoke_interface_row(ui.ctx(), state, plugin, &item.id, double);
			ui.ctx().request_repaint();
		}
	}

	/// The plugin's rows in a scrolling tree. A click on a row with an id routes to the owning
	/// plugin through its declared `interface_click` panel action. A double click, or Enter
	/// on a focused row, sets `double_clicked` (the row's primary open action, as in file
	/// managers); Space on a focused row counts as a single click. Rows without ids are inert.
	/// A row naming a native voice join shows the channel's real name and, on its open action
	/// with a `voice_connect` grant, also joins through the client's own path.
	fn interface_tree(&mut self, ui: &mut egui::Ui, state: &State, interface: &PluginInterface) {
		if interface.tree.nodes.is_empty() {
			ui.add_space((ui.available_height() * 0.32).max(24.0));
			ui.vertical_centered(|ui| {
				let empty = RichText::new(crate::i18n::translate("interface-ui-empty"));
				ui.label(empty.color(design::palette(ui).muted));
			});
			return;
		}
		self.scroll
			.attach(
				ui,
				"plugin-interface-tree",
				egui::ScrollArea::vertical().auto_shrink([false, false]),
			)
			.show(ui, |ui| {
				ui.spacing_mut().item_spacing.y = 0.0;
				for (index, node) in interface.tree.nodes.iter().enumerate() {
					self.interface_row(ui, state, &interface.plugin, node, index);
				}
			});
	}

	/// One row of the plugin's tree: glyph, label and badge over an indent step, with the
	/// selected fill the channel list uses. Clicks route the row's id to the plugin.
	///
	/// A native join row is labelled with the loaded, viewable voice channel's own name (the
	/// plugin's `text` is ignored). Its open action queues the channel list's double-click
	/// join, with the current mute and deafen state and the call-switch confirmation, when
	/// the plugin holds `voice_connect`; no Apply step, since the double-clicked row bearing
	/// the host's own label is the confirmation. The click then routes as usual. A native
	/// row whose channel is unknown, not a voice channel or not viewable keeps the plugin's
	/// text and stays inert, so nothing the plugin names can run unverified.
	fn interface_row(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		plugin: &str,
		node: &extensions::InterfaceNode,
		index: usize,
	) {
		let id = row_id(plugin, node, index);
		let join = native_join(state, node);
		// Rows route clicks through the declared `interface_click` action; without the
		// declaration they are inert. Native join rows keep their own grant check.
		let active = match node.native {
			Some(_) => join.is_some(),
			None => {
				!node.id.is_empty()
					&& self
						.extensions
						.panel_action_declared(plugin, extensions::INTERFACE_CLICK_ACTION)
			}
		};
		let Some((rect, response)) = tree_row(ui, ROW, id, active) else {
			return;
		};
		let colors = design::palette(ui);
		let hovered = response.hovered() || response.has_focus();
		if node.selected {
			ui.painter().rect_filled(rect, 4, colors.selected);
		} else if hovered {
			paint_hover(ui, rect);
		}
		// A double click also reports a click, as do Enter and Space on the focused row;
		// route it once, flagged.
		let double = opened(ui, &response);
		if active && response.clicked() {
			if double
				&& let Some(channel) = join
				&& self.extensions.entries.iter().any(|entry| {
					entry.manifest.id == plugin
						&& entry.enabled
						&& entry
							.manifest
							.capabilities
							.contains(&extensions::Capability::VoiceConnect)
				}) {
				self.voice_join = Some(channel.id);
			}
			if !node.id.is_empty() {
				self.extensions
					.invoke_interface_row(ui.ctx(), state, plugin, &node.id, double);
			}
			ui.ctx().request_repaint();
		}
		let text = join.map_or(node.text.as_str(), |channel| channel.name.as_str());
		let row = rect.shrink2(egui::vec2(4.0, 0.0));
		let mut left = row.left() + f32::from(node.indent) * INDENT;
		let color = if node.selected || hovered || node.emphasis {
			colors.text_strong
		} else {
			colors.text
		};
		if let Some(glyph) = node.icon {
			icons::paint(
				ui.painter(),
				icon(glyph),
				glyph_rect(row, left),
				tint(node.tint, &colors, color),
			);
			left += GLYPH + 4.0;
		}
		let mut right = row.right();
		if let Some(badge) = node.badge.as_deref() {
			right = paint_badge(ui, row, right, badge) - 4.0;
		}
		let font = egui::FontId::new(
			13.0,
			if node.emphasis {
				design::semibold_family(ui.ctx())
			} else {
				design::medium_family(ui.ctx())
			},
		);
		paint_text(
			ui,
			row.with_min_x(left).with_max_x(right),
			text,
			font,
			color,
		);
		if active {
			response.widget_info(|| {
				egui::WidgetInfo::selected(egui::Role::Button, active, node.selected, text)
			});
		}
	}
}

/// The surface behind the native window: the conversation pane's own.
fn window_frame(ui: &egui::Ui) -> egui::Frame {
	egui::Frame::new()
		.fill(design::section_surface(
			ui,
			design::window_palette(ui).chat,
			design::ImageSection::MessageList,
		))
		.inner_margin(0)
}

/// The loaded, viewable voice channel a row's native join names, if any.
fn native_join<'a>(
	state: &'a State,
	node: &extensions::InterfaceNode,
) -> Option<&'a model::Channel> {
	let Some(extensions::InterfaceNative::JoinVoice { channel_id }) = &node.native else {
		return None;
	};
	let channel = Id(channel_id.parse().ok()?);
	state
		.channel(channel)
		.filter(|known| known.is_guild_voice() && state.can_view(channel))
}

/// A tree row's egui id. Actionable rows are keyed by plugin and row id, so focus stays on
/// the same row when others are inserted before it; an id-less native join row is keyed by
/// its channel for the same reason, and inert rows never focus and keep their position.
fn row_id(plugin: &str, node: &extensions::InterfaceNode, index: usize) -> egui::Id {
	if node.id.is_empty() {
		match &node.native {
			Some(extensions::InterfaceNative::JoinVoice { channel_id }) => {
				egui::Id::unique(("plugin-interface-join-row", plugin, channel_id.as_str()))
			}
			_ => egui::Id::unique(("plugin-interface-inert-row", plugin, index)),
		}
	} else {
		egui::Id::unique(("plugin-interface-row", plugin, node.id.as_str()))
	}
}

/// Whether a row or dock click is the primary open action: a double click, or Enter on the
/// focused item (egui reports that, like Space, as a click).
fn opened(ui: &egui::Ui, response: &egui::Response) -> bool {
	response.double_clicked()
		|| (response.has_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)))
}

/// Allocates a full-width tree row. Rows scrolled out of view only take their space, so a long
/// tree lays out and registers just the visible ones. Inert rows never take clicks or focus.
fn tree_row(
	ui: &mut egui::Ui,
	height: f32,
	id: egui::Id,
	active: bool,
) -> Option<(egui::Rect, egui::Response)> {
	let (_, rect) = ui.allocate_space(egui::vec2(ui.available_width(), height));
	let sense = if active {
		egui::Sense::click()
	} else {
		egui::Sense::hover()
	};
	ui.is_rect_visible(rect)
		.then(|| (rect, ui.interact(rect, id, sense)))
}

/// Hover fill of a tree row; translucent over a window image, like the channel list's rows.
fn paint_hover(ui: &egui::Ui, rect: egui::Rect) {
	let fill = design::row_highlight(ui, design::palette(ui).hover, 1.0);
	ui.painter().rect_filled(rect, 4, fill);
}

/// The glyph cell starting at `left`, centred on `row`.
fn glyph_rect(row: egui::Rect, left: f32) -> egui::Rect {
	let center = egui::pos2(left + GLYPH * 0.5, row.center().y);
	egui::Rect::from_center_size(center, egui::Vec2::splat(GLYPH))
}

/// One line of `text` centred in `area`, elided when it does not fit.
fn paint_text(
	ui: &egui::Ui,
	area: egui::Rect,
	text: &str,
	font: egui::FontId,
	color: egui::Color32,
) {
	let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
	job.wrap = egui::text::TextWrapping::truncate_at_width(area.width().max(1.0));
	let galley = ui.painter().layout_job(job);
	let pos = egui::pos2(area.left(), area.center().y - galley.size().y * 0.5);
	ui.painter().galley(pos, galley, color);
}

/// A row's badge chip, ending at `right`; returns where it starts.
fn paint_badge(ui: &egui::Ui, row: egui::Rect, right: f32, badge: &str) -> f32 {
	let colors = design::palette(ui);
	let font = egui::FontId::new(
		10.0,
		design::ink_family(
			ui,
			design::Weight::Semibold,
			colors.accent_text,
			colors.accent,
		),
	);
	let galley = ui
		.painter()
		.layout_no_wrap(badge.to_owned(), font, colors.accent_text);
	let chip = egui::Rect::from_min_max(
		egui::pos2(right - galley.size().x - 8.0, row.center().y - 7.0),
		egui::pos2(right, row.center().y + 7.0),
	);
	ui.painter().rect_filled(chip, 3, colors.accent);
	let text = chip.center() - galley.size() * 0.5;
	ui.painter().galley(text, galley, colors.accent_text);
	chip.left()
}

#[cfg(test)]
mod tests {
	use super::PluginInterface;
	use crate::{ExtensionEntry, ExtensionRequest, MessagingUi};
	use client_core::{Command, Envelope, Event, State};
	use extensions::{Capability, Invocation, Surface};
	use model::{Channel, Guild, Id, User};

	fn user(id: u64, name: &str) -> User {
		User {
			kind: Default::default(),
			webhook: false,
			id: Id(id),
			name: name.into(),
			avatar: None,
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		}
	}

	fn channel(id: u64, kind: u8, name: &str) -> Channel {
		Channel {
			icon: None,
			last_message: None,
			id: Id(id),
			guild: Some(Id(10)),
			parent_id: None,
			position: 0,
			name: name.into(),
			kind,
			recipients: vec![],
			member_list_id: None,
			message_count: None,
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			tags: None,
			owner: None,
		}
	}

	/// One server with an open text channel and a voice channel.
	fn one_server() -> State {
		let mut state = State {
			demo: true,
			..State::default()
		};
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Ready {
				permissions: Default::default(),
				user: user(1, "Interface tester"),
				guilds: vec![Guild {
					default_message_notifications: None,
					stickers: None,
					emojis: None,
					id: Id(10),
					name: "Voice club".into(),
					icon: None,
					banner: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
				}],
				channels: vec![channel(20, 0, "plans-and-notes"), channel(30, 2, "Lobby")],
			},
		});
		let permissions = test_support::permission_snapshot(&state);
		state.permissions.replace(permissions).unwrap();
		let _ = state.select(Id(20));
		state
	}

	/// The enabled plugin the tree belongs to, declaring the `interface_click` panel action.
	fn plugin_entry() -> ExtensionEntry {
		ExtensionEntry {
			description: "Synthetic interface tree".into(),
			preview: None,
			theme_preview: None,
			cover_image: None,
			local_theme: false,
			manifest: extensions::Manifest {
				api_version: extensions::API_VERSION,
				id: "tree-plugin".into(),
				name: "Tree plugin".into(),
				version: "1.0.0".into(),
				author: "Serein contributors".into(),
				license: "MIT".into(),
				source: "https://example.org/source".into(),
				kind: extensions::ExtensionKind::Plugin,
				capabilities: vec![Capability::InterfaceUi],
				actions: vec![
					extensions::Action {
						id: "activate".into(),
						label: "Activate".into(),
						surface: Surface::Activation,
						icon: None,
						placement: None,
						menu: None,
						toggle: false,
						icon_on: None,
						needs_draft: false,
					},
					extensions::Action {
						id: extensions::INTERFACE_CLICK_ACTION.into(),
						label: "Interface row".into(),
						surface: Surface::Panel,
						icon: None,
						placement: None,
						menu: None,
						toggle: false,
						icon_on: None,
						needs_draft: false,
					},
				],
				network_hosts: Vec::new(),
			},
			reviewed: true,
			sha256: "a".repeat(64),
			download_bytes: 1,
			enabled: true,
			cleanup_pending: false,
			update_available: false,
			update_manifest: None,
		}
	}

	fn node(id: &str, text: &str) -> extensions::InterfaceNode {
		extensions::InterfaceNode {
			id: id.into(),
			indent: 0,
			icon: None,
			text: text.into(),
			badge: None,
			emphasis: false,
			selected: false,
			tint: None,
			native: None,
		}
	}

	fn interface(
		nodes: Vec<extensions::InterfaceNode>,
		window: Option<extensions::InterfaceWindow>,
	) -> PluginInterface {
		PluginInterface {
			plugin: "tree-plugin".into(),
			tree: extensions::InterfaceUi {
				nodes,
				window,
				..Default::default()
			},
		}
	}

	/// Painted texts with a point inside each, and accessible names with their rects.
	type Frame = (Vec<(String, egui::Pos2)>, Vec<(String, egui::Rect)>);

	/// The `known` accessible names in the bottom control row (centred on the settings
	/// control's line), left to right.
	fn control_row(names: &[(String, egui::Rect)], settings: &str, known: &[&str]) -> Vec<String> {
		let line = names
			.iter()
			.find(|(name, _)| name == settings)
			.map(|(_, bounds)| bounds.center().y)
			.expect("settings control");
		let mut row: Vec<_> = names
			.iter()
			.filter(|(name, bounds)| {
				known.contains(&name.as_str()) && (bounds.center().y - line).abs() < 1.0
			})
			.collect();
		row.sort_by(|a, b| a.1.min.x.total_cmp(&b.1.min.x));
		row.into_iter().map(|(name, _)| name.clone()).collect()
	}

	/// The client in its own context, drawn frame by frame on a steady clock.
	struct Client {
		ctx: egui::Context,
		view: MessagingUi,
		time: f64,
		/// Every command the client issued so far.
		commands: Vec<Command>,
	}

	impl Client {
		fn new(interface: Option<PluginInterface>) -> Self {
			let ctx = egui::Context::default();
			ctx.enable_accesskit();
			let mut view = MessagingUi::default();
			view.extensions.set_entries(vec![plugin_entry()]);
			view.set_plugin_interface(interface);
			Self {
				ctx,
				view,
				time: 0.0,
				commands: Vec::new(),
			}
		}

		/// One frame with `events`: each painted text with a point inside it, and the
		/// accessible names with their rects.
		fn frame(&mut self, state: &mut State, events: Vec<egui::Event>) -> Frame {
			self.time += 0.05;
			let view = &mut self.view;
			let commands = &mut self.commands;
			let output = self.ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(1200.0, 800.0),
					)),
					time: Some(self.time),
					events,
					..Default::default()
				},
				|ui| {
					commands.extend(view.show(ui, state));
				},
			);
			let mut texts = Vec::new();
			let mut stack: Vec<_> = output.shapes.iter().map(|clipped| &clipped.shape).collect();
			while let Some(shape) = stack.pop() {
				match shape {
					egui::Shape::Text(text) => {
						let point = text.pos + egui::vec2(4.0, 4.0);
						texts.push((text.galley.text().to_owned(), point));
					}
					egui::Shape::Vec(shapes) => stack.extend(shapes),
					_ => {}
				}
			}
			let names = output
				.platform_output
				.accesskit_update
				.iter()
				.flat_map(|update| update.nodes.iter())
				.filter_map(|(_, node)| {
					let bounds = node.bounds()?;
					node.label().map(|label| {
						(
							label.to_owned(),
							egui::Rect::from_min_max(
								egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
								egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
							),
						)
					})
				})
				.collect();
			output.drop_without_applying_deltas();
			(texts, names)
		}

		/// The invocations queued for the plugin so far.
		fn routed(&self) -> Vec<&Invocation> {
			self.view
				.extensions
				.requests
				.iter()
				.filter_map(|request| match request {
					ExtensionRequest::Invoke { invocation, .. } => Some(invocation),
					_ => None,
				})
				.collect()
		}
	}

	/// Checks that a granted tree stands in for the main panes: its rows, icons' tinted
	/// labels and badges render, the usual channel list and composer are gone, and the
	/// settings control stays reachable. The control row draws exactly the listed controls
	/// in order, appends settings when missing, shows disconnect only during a call, and
	/// keeps its height. An empty tree shows the generic placeholder instead.
	#[test]
	fn granted_tree_replaces_the_panes_and_renders_rows() {
		let mut state = one_server();
		let tree = interface(
			vec![
				extensions::InterfaceNode {
					id: "server:10".into(),
					icon: Some(extensions::InterfaceIcon::Server),
					text: "Voice club".into(),
					badge: Some("3".into()),
					emphasis: true,
					..node("server:10", "Voice club")
				},
				extensions::InterfaceNode {
					indent: 1,
					icon: Some(extensions::InterfaceIcon::MicrophoneSlash),
					tint: Some(extensions::InterfaceTint::Danger),
					..node("channel:30", "Lobby")
				},
			],
			None,
		);
		let mut client = Client::new(Some(tree));
		client.frame(&mut state, vec![]);
		let (texts, names) = client.frame(&mut state, vec![]);
		let shown = |needle: &str| texts.iter().any(|(text, _)| text.contains(needle));
		assert!(shown("Voice club"), "server row listed: {texts:?}");
		assert!(shown("Lobby"), "channel row listed: {texts:?}");
		assert!(shown("3"), "badge listed: {texts:?}");
		assert!(!shown("plans-and-notes"), "channel list hidden: {texts:?}");
		let placeholder = crate::i18n::translate_args(
			"composer-placeholder-channel",
			&[("channel", "plans-and-notes")],
		);
		assert!(!shown(&placeholder), "composer hidden: {texts:?}");
		let settings = crate::i18n::translate("user-settings");
		assert!(
			names.iter().any(|(name, _)| *name == settings),
			"settings reachable: {names:?}"
		);
		let control = |names: &[(String, egui::Rect)]| {
			names
				.iter()
				.find(|(name, _)| *name == settings)
				.map(|(_, bounds)| *bounds)
		};
		let plain = control(&names).expect("settings control");
		// The plugin picks the native controls. None listed shows only settings; mute and
		// settings show just those two, in order, with no deafen or hang-up; every list keeps
		// the row's height.
		let mute = crate::i18n::translate_if_key("voice-mute-toggle-mute");
		let deafen = crate::i18n::translate_if_key("voice-mute-toggle-deafen");
		let hang_up = crate::i18n::translate("voice-voice-card-section-disconnect");
		let known = [
			mute.as_str(),
			deafen.as_str(),
			hang_up.as_str(),
			settings.as_str(),
		];
		assert_eq!(
			control_row(&names, &settings, &known),
			std::slice::from_ref(&settings),
			"an empty list still shows settings"
		);
		let chosen = |controls| {
			Some(PluginInterface {
				plugin: "tree-plugin".into(),
				tree: extensions::InterfaceUi {
					controls,
					..interface(vec![node("channel:30", "Lobby")], None).tree
				},
			})
		};
		use extensions::InterfaceControl as Control;
		client
			.view
			.set_plugin_interface(chosen(vec![Control::Mute, Control::Settings]));
		client.frame(&mut state, vec![]);
		let (_, names) = client.frame(&mut state, vec![]);
		assert_eq!(
			control_row(&names, &settings, &known),
			[mute.clone(), settings.clone()],
			"only the listed controls, in order: {names:?}"
		);
		let listed = control(&names).expect("settings control");
		assert_eq!(
			(listed.min.y, listed.height()),
			(plain.min.y, plain.height()),
			"settings alone keeps the row's height"
		);
		// Listed out of order and without settings: drawn in the plugin's order, settings
		// appended, and disconnect skipped outside a call.
		client.view.set_plugin_interface(chosen(vec![
			Control::Deafen,
			Control::Disconnect,
			Control::Mute,
		]));
		client.frame(&mut state, vec![]);
		let (_, names) = client.frame(&mut state, vec![]);
		assert_eq!(
			control_row(&names, &settings, &known),
			[deafen.clone(), mute.clone(), settings.clone()],
			"settings appended, no disconnect outside a call: {names:?}"
		);
		let full = control(&names).expect("settings control");
		assert_eq!(
			(full.min.y, full.height()),
			(plain.min.y, plain.height()),
			"more controls never grow the row"
		);
		// During a call the listed disconnect shows; unlisted it stays away.
		let mut call = test_support::voice_demo_state();
		let mut in_call = Client::new(chosen(vec![Control::Disconnect, Control::Settings]));
		in_call.frame(&mut call, vec![]);
		let (_, names) = in_call.frame(&mut call, vec![]);
		assert_eq!(
			control_row(&names, &settings, &known),
			[hang_up.clone(), settings.clone()],
			"disconnect during a call: {names:?}"
		);
		in_call.view.set_plugin_interface(chosen(Vec::new()));
		in_call.frame(&mut call, vec![]);
		let (_, names) = in_call.frame(&mut call, vec![]);
		assert_eq!(
			control_row(&names, &settings, &known),
			std::slice::from_ref(&settings),
			"no hang-up unless listed: {names:?}"
		);
		// The dock renders at the left of the control row: a loaded server paints its
		// initials through the rail's own painting, an unknown one falls back to the
		// label's, add-server shows only when asked, and the row's height never grows.
		let add_server = crate::i18n::translate("notifications-notification-rail-add-a-server");
		let docked = extensions::InterfaceUi {
			dock: vec![
				extensions::InterfaceDockItem {
					id: "dock:voice".into(),
					label: "Voice club".into(),
					guild_id: Some("10".into()),
					selected: true,
				},
				extensions::InterfaceDockItem {
					id: "dock:island".into(),
					label: "Island hub".into(),
					guild_id: Some("424242".into()),
					selected: false,
				},
			],
			add_server: true,
			..interface(vec![node("channel:30", "Lobby")], None).tree
		};
		client.view.set_plugin_interface(Some(PluginInterface {
			plugin: "tree-plugin".into(),
			tree: docked.clone(),
		}));
		client.frame(&mut state, vec![]);
		let (texts, names) = client.frame(&mut state, vec![]);
		assert!(
			texts.iter().any(|(text, _)| text == "Vc"),
			"loaded guild initials in the dock: {texts:?}"
		);
		let island = texts
			.iter()
			.find(|(text, _)| text == "Ih")
			.map(|(_, point)| *point)
			.expect("unknown guild falls back to the label's initials");
		assert!(
			names.iter().any(|(name, _)| *name == add_server),
			"add-server offered when asked: {names:?}"
		);
		let grown = control(&names).expect("settings control");
		assert_eq!(
			(grown.min.y, grown.height()),
			(plain.min.y, plain.height()),
			"the dock never grows the control row"
		);
		// A dock click routes the item's id through the same action as a row click.
		client.frame(&mut state, vec![egui::Event::PointerMoved(island)]);
		for pressed in [true, false] {
			client.frame(
				&mut state,
				vec![egui::Event::PointerButton {
					pos: island,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				}],
			);
		}
		let routed = client.routed();
		assert_eq!(
			routed.len(),
			1,
			"one dock click, one invocation: {routed:?}"
		);
		assert_eq!(routed[0].action, extensions::INTERFACE_CLICK_ACTION);
		assert_eq!(
			routed[0].values.get("id").map(String::as_str),
			Some("dock:island")
		);
		assert!(!routed[0].double_clicked, "first dock click is single");
		// Without the flag the dock stays but the client's add-server tile goes away.
		client.view.set_plugin_interface(Some(PluginInterface {
			plugin: "tree-plugin".into(),
			tree: extensions::InterfaceUi {
				add_server: false,
				..docked
			},
		}));
		client.frame(&mut state, vec![]);
		let (texts, names) = client.frame(&mut state, vec![]);
		assert!(
			texts.iter().any(|(text, _)| text == "Vc"),
			"dock stays without the flag: {texts:?}"
		);
		assert!(
			!names.iter().any(|(name, _)| *name == add_server),
			"add-server only on request: {names:?}"
		);
		// An empty tree keeps the panes replaced and says so generically.
		client
			.view
			.set_plugin_interface(Some(interface(vec![], None)));
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			texts
				.iter()
				.any(|(text, _)| *text == crate::i18n::translate("interface-ui-empty")),
			"empty placeholder: {texts:?}"
		);
		assert!(
			!texts
				.iter()
				.any(|(text, _)| text.contains("plans-and-notes")),
			"channel list still hidden: {texts:?}"
		);
	}

	/// Checks that the layout keeps its obligations when it replaces the panes: a channel
	/// settings dialog left open by them closes instead of lingering invisibly with the
	/// settings-open gate shut, and a capped mark-all-read continuation still issues its
	/// next batch, like the layout it stands in for.
	#[test]
	fn plugin_layout_closes_a_left_open_channel_dialog_and_continues_mark_all_read() {
		let mut state = one_server();
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		let mut client = Client::new(None);
		client
			.view
			.preview_channel_settings(Id(20), state.generation);
		client.frame(&mut state, vec![]);
		assert!(
			client.view.channel_menu.is_open(),
			"the normal layout opened the settings dialog"
		);
		// One more unread channel than a bulk acknowledgement covers: the acknowledged first
		// batch leaves a continuation due on the next frame.
		let extra = client_core::MAX_BULK_ACK as u64 + 1;
		state.channels.extend((0..extra).map(|index| {
			let mut unread = channel(1000 + index, 0, "more to read");
			unread.last_message = Some(Id(500));
			unread
		}));
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		state
			.apply_read_state(client_core::read_state::Event::Snapshot {
				entries: Some(
					(0..extra)
						.map(|index| (Id(1000 + index), Some(Id(100)), 0))
						.collect(),
				),
				version: None,
				partial: false,
			})
			.unwrap();
		let Some(Command::MarkAllRead { request, channels }) = state.prepare_mark_all_read() else {
			panic!("first bulk acknowledgement");
		};
		assert_eq!(channels.len(), client_core::MAX_BULK_ACK);
		state
			.apply_read_state(client_core::read_state::Event::AllAck {
				request,
				acked: channels.len(),
				result: Ok(()),
			})
			.unwrap();

		client
			.view
			.set_plugin_interface(Some(interface(vec![node("server:10", "Voice club")], None)));
		let issued = client.commands.len();
		client.frame(&mut state, vec![]);
		assert!(
			!client.view.channel_menu.is_open(),
			"the replaced panes' dialog closed"
		);
		assert!(
			client.commands[issued..].iter().any(
				|command| matches!(command, Command::MarkAllRead { channels, .. } if channels.len() == 1)
			),
			"the remaining batch was issued"
		);
	}

	/// Checks that a click routes the row's id to the owning plugin through its
	/// `interface_click` panel action, a double click flags `double_clicked`, rows without ids
	/// stay inert, and keyboard activation follows the focused row by its id even after a
	/// row is inserted before it: Enter opens it (`double_clicked`), Space is a single click.
	/// A native join row shows the host's channel name and, with `voice_connect`, its double
	/// click joins through the client's own path and still routes; without the grant only the
	/// click routes, and a native row naming an unknown channel keeps its text and stays inert.
	#[test]
	fn row_clicks_route_the_node_id_and_flag_double_clicks() {
		let mut state = one_server();
		let mut client = Client::new(Some(interface(
			vec![
				node("server:10", "Voice club"),
				node("channel:30", "Lobby"),
				node("", "Just a label"),
			],
			None,
		)));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		let lobby = texts
			.iter()
			.find(|(text, _)| text == "Lobby")
			.map(|(_, point)| *point)
			.expect("channel row");
		let label = texts
			.iter()
			.find(|(text, _)| text == "Just a label")
			.map(|(_, point)| *point)
			.expect("inert row");
		let click = |client: &mut Client, state: &mut State, pos: egui::Pos2| {
			for pressed in [true, false] {
				client.frame(
					state,
					vec![egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					}],
				);
			}
		};
		client.frame(&mut state, vec![egui::Event::PointerMoved(lobby)]);
		click(&mut client, &mut state, lobby);
		let routed = client.routed();
		assert_eq!(routed.len(), 1, "one click, one invocation: {routed:?}");
		assert_eq!(routed[0].action, extensions::INTERFACE_CLICK_ACTION);
		assert_eq!(
			routed[0].values.get("id").map(String::as_str),
			Some("channel:30")
		);
		assert!(!routed[0].double_clicked, "first click is single");
		// The second click of the pair routes the same row flagged as a double click.
		click(&mut client, &mut state, lobby);
		let routed = client.routed();
		assert_eq!(routed.len(), 2, "double click routes once more: {routed:?}");
		assert_eq!(
			routed[1].values.get("id").map(String::as_str),
			Some("channel:30")
		);
		assert!(routed[1].double_clicked, "second click is double");
		// An inert row never routes.
		client.frame(&mut state, vec![egui::Event::PointerMoved(label)]);
		click(&mut client, &mut state, label);
		assert_eq!(client.routed().len(), 2, "inert row stays inert");
		// Without the declared `interface_click` action even an id row stays inert.
		client.view.extensions.entries[0]
			.manifest
			.actions
			.retain(|action| action.id != extensions::INTERFACE_CLICK_ACTION);
		client.frame(&mut state, vec![egui::Event::PointerMoved(lobby)]);
		click(&mut client, &mut state, lobby);
		click(&mut client, &mut state, lobby);
		assert_eq!(
			client.routed().len(),
			2,
			"an undeclared click action leaves rows inert"
		);
		client.view.extensions.set_entries(vec![plugin_entry()]);
		// Focus stays with the row's id when a row is inserted before it.
		let row = super::row_id("tree-plugin", &node("channel:30", "Lobby"), 1);
		client.ctx.memory_mut(|memory| memory.request_focus(row));
		client.frame(&mut state, vec![]);
		client.view.set_plugin_interface(Some(interface(
			vec![
				node("server:10", "Voice club"),
				node("participant:7", "Robin"),
				node("channel:30", "Lobby"),
				node("", "Just a label"),
			],
			None,
		)));
		client.frame(&mut state, vec![]);
		let key = |key| {
			vec![egui::Event::Key {
				key,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}]
		};
		// Enter is the row's primary open action, flagged like a double click.
		client.frame(&mut state, key(egui::Key::Enter));
		let routed = client.routed();
		assert_eq!(routed.len(), 3, "Enter routes the focused row: {routed:?}");
		assert_eq!(
			routed[2].values.get("id").map(String::as_str),
			Some("channel:30"),
			"focus followed the row, not its index"
		);
		assert!(routed[2].double_clicked, "Enter opens like a double click");
		// Space stays a single click.
		client.frame(&mut state, key(egui::Key::Space));
		let routed = client.routed();
		assert_eq!(routed.len(), 4, "Space routes the focused row: {routed:?}");
		assert_eq!(
			routed[3].values.get("id").map(String::as_str),
			Some("channel:30")
		);
		assert!(!routed[3].double_clicked, "Space is a single click");
		// Native join rows, outside any call, in a room with space.
		let mut call = test_support::voice_demo_state();
		call.demo = false;
		call.gateway_connected = true;
		let room = call.channels.iter_mut().find(|c| c.id == Id(37)).unwrap();
		room.user_limit = None;
		let joins = || {
			interface(
				vec![
					extensions::InterfaceNode {
						native: Some(extensions::InterfaceNative::JoinVoice {
							channel_id: "37".into(),
						}),
						..node("join:37", "Plugin label")
					},
					extensions::InterfaceNode {
						native: Some(extensions::InterfaceNative::JoinVoice {
							channel_id: "424242".into(),
						}),
						..node("join:gone", "Missing room")
					},
				],
				None,
			)
		};
		let joined = |client: &Client| {
			client.commands.iter().any(|command| {
				matches!(
					command,
					Command::Voice(client_core::voice::Command::Join {
						channel: Id(37),
						ring: false,
						..
					})
				)
			})
		};
		for granted in [true, false] {
			call.voice.active = None;
			let mut client = Client::new(Some(joins()));
			client.view.voice_available = true;
			if granted {
				client.view.extensions.entries[0]
					.manifest
					.capabilities
					.push(Capability::VoiceConnect);
			}
			client.frame(&mut call, vec![]);
			let (texts, _) = client.frame(&mut call, vec![]);
			let point = |label: &str| {
				texts
					.iter()
					.find(|(text, _)| text == label)
					.map(|(_, point)| *point)
			};
			let quiet = point("Quiet room").expect("the host's channel name labels the row");
			assert!(
				point("Plugin label").is_none(),
				"plugin text ignored: {texts:?}"
			);
			let missing = point("Missing room").expect("unknown channel keeps the plugin text");
			client.frame(&mut call, vec![egui::Event::PointerMoved(quiet)]);
			click(&mut client, &mut call, quiet);
			assert!(
				!joined(&client),
				"a single click never joins, whatever the grant"
			);
			click(&mut client, &mut call, quiet);
			assert_eq!(
				joined(&client),
				granted,
				"the double click joins only with the grant"
			);
			let routed = client.routed();
			assert_eq!(routed.len(), 2, "both clicks still route: {routed:?}");
			assert_eq!(
				routed[1].values.get("id").map(String::as_str),
				Some("join:37")
			);
			assert!(routed[1].double_clicked, "second click is double");
			client.frame(&mut call, vec![egui::Event::PointerMoved(missing)]);
			click(&mut client, &mut call, missing);
			click(&mut client, &mut call, missing);
			assert_eq!(client.routed().len(), 2, "unknown native row stays inert");
		}
	}

	/// Checks that clearing the interface restores the normal layout, and that without one
	/// the usual channel list shows.
	#[test]
	fn clearing_the_interface_restores_the_normal_layout() {
		let mut state = one_server();
		let mut client = Client::new(Some(interface(vec![node("channel:30", "Lobby")], None)));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			!texts
				.iter()
				.any(|(text, _)| text.contains("plans-and-notes")),
			"channel list hidden: {texts:?}"
		);
		client.view.set_plugin_interface(None);
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			texts
				.iter()
				.any(|(text, _)| text.contains("plans-and-notes")),
			"normal layout restored: {texts:?}"
		);
	}

	/// Checks the window beside the tree: a call window shows the host's native call stage,
	/// a chat window selects its channel and shows that conversation with its composer, an
	/// unknown channel leaves the window empty until it loads and is then selected, native
	/// navigation moves the window to the newly selected conversation without reselecting
	/// the requested one, and no window shows the tree alone.
	#[test]
	fn window_shows_the_native_stage_or_conversation_beside_the_tree() {
		use extensions::InterfaceWindow;
		let mut state = test_support::voice_demo_state();
		// The fixture's streaming participant puts a watch control on the native stage.
		let stage = "Watch Stream";
		let composer = crate::i18n::translate_args(
			"composer-placeholder-channel",
			&[("channel", "getting-started")],
		);
		let tree = |window| Some(interface(vec![node("channel:25", "Room")], window));
		let mut client = Client::new(tree(Some(InterfaceWindow::Call)));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		let shown = |texts: &[(String, egui::Pos2)], needle: &str| {
			texts.iter().any(|(text, _)| text.contains(needle))
		};
		assert!(shown(&texts, stage), "stage beside the tree: {texts:?}");
		assert!(shown(&texts, "Room"), "tree still listed: {texts:?}");
		// A chat window opens its channel through selection and renders that conversation.
		client
			.view
			.set_plugin_interface(tree(Some(InterfaceWindow::Chat {
				channel_id: "20".into(),
			})));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert_eq!(
			state.selected,
			Some(Id(20)),
			"chat window selects its channel"
		);
		assert!(shown(&texts, &composer), "conversation composer: {texts:?}");
		assert!(
			!shown(&texts, stage),
			"the stage gives way to the chat: {texts:?}"
		);
		assert!(shown(&texts, "Room"), "tree still listed: {texts:?}");
		// Escape works in the plugin's chat window as in the usual layout.
		client.frame(
			&mut state,
			vec![egui::Event::Key {
				key: egui::Key::Escape,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}],
		);
		assert_eq!(client.view.timeline.present_requested, Some(Id(20)));
		// An unknown channel shows nothing in the window and raises no error.
		client
			.view
			.set_plugin_interface(tree(Some(InterfaceWindow::Chat {
				channel_id: "424242".into(),
			})));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			!shown(&texts, &composer),
			"unknown channel shows nothing: {texts:?}"
		);
		assert!(shown(&texts, "Room"), "tree still listed: {texts:?}");
		// Once the channel loads, the pending request selects it on the next frame.
		let mut late = state.channel(Id(20)).unwrap().clone();
		late.id = Id(424242);
		late.name = "late-arrival".into();
		state.channels.push(late);
		state.revision += 1;
		state.invalidate_navigation();
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert_eq!(
			state.selected,
			Some(Id(424242)),
			"a loaded channel is retried"
		);
		let late_composer = crate::i18n::translate_args(
			"composer-placeholder-channel",
			&[("channel", "late-arrival")],
		);
		assert!(
			shown(&texts, &late_composer),
			"loaded channel's conversation: {texts:?}"
		);
		// Native navigation (a link, an invite, the switcher) keeps a conversation visible:
		// the window follows the new selection and the old request is not reselected.
		let _ = state.select(Id(21));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert_eq!(state.selected, Some(Id(21)), "native selection stays");
		let native_composer = crate::i18n::translate_args(
			"composer-placeholder-channel",
			&[("channel", "long-form")],
		);
		assert!(
			shown(&texts, &native_composer),
			"newly selected conversation shown: {texts:?}"
		);
		assert!(shown(&texts, "Room"), "tree still listed: {texts:?}");
		// Without a window only the tree shows.
		client.view.set_plugin_interface(tree(None));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			!shown(&texts, stage),
			"no stage without a window: {texts:?}"
		);
		assert!(
			!shown(&texts, &composer),
			"no chat without a window: {texts:?}"
		);
		assert!(shown(&texts, "Room"), "tree listed: {texts:?}");
	}

	/// The Friends control swaps the plugin's tree and window for the client's own Friends
	/// page and back, keeping the native call bar: an incoming call answered there opens its
	/// conversation, whose stage carries the call's controls, and a server voice channel joined
	/// from a friend's profile shows its stage, while one a chat link opens outside its call
	/// keeps its text. A direct message opened there stays while the plugin restates the same
	/// window, and closing the page reopens the plugin's chat. A switched window or a dropped
	/// control closes the page, and the chat reopens even when the control goes away before
	/// the page has drawn once.
	#[test]
	fn friends_control_swaps_the_layout_for_the_friends_page() {
		use extensions::{InterfaceControl, InterfaceWindow};
		let mut state = one_server();
		let mut dm = channel(40, 1, "Robin");
		dm.guild = None;
		dm.recipients = vec![user(2, "Robin")];
		state.channels.push(dm);
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		state.invalidate_navigation();
		let chat = || {
			Some(InterfaceWindow::Chat {
				channel_id: "20".into(),
			})
		};
		let layout = |window, controls| {
			let mut layout = interface(vec![node("channel:30", "Lobby")], window);
			layout.tree.controls = controls;
			Some(layout)
		};
		let friends = crate::i18n::translate("friends");
		let page = crate::i18n::translate("friends-add");
		let plugin_chat = crate::i18n::translate_args(
			"composer-placeholder-channel",
			&[("channel", "plans-and-notes")],
		);
		let direct =
			crate::i18n::translate_args("composer-placeholder-direct", &[("name", "Robin")]);
		let shown = |texts: &[(String, egui::Pos2)], needle: &str| {
			texts.iter().any(|(text, _)| text.contains(needle))
		};
		// Clicks the control with that accessible name; the click frame is the last one drawn.
		let click = |client: &mut Client, state: &mut State, label: &str| {
			let (_, names) = client.frame(state, vec![]);
			let pos = names
				.iter()
				.find(|(name, _)| name == label)
				.map(|(_, bounds)| bounds.center())
				.unwrap_or_else(|| panic!("{label} control: {names:?}"));
			client.frame(state, vec![egui::Event::PointerMoved(pos)]);
			for pressed in [true, false] {
				client.frame(
					state,
					vec![egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					}],
				);
			}
		};
		let toggle = |client: &mut Client, state: &mut State| click(client, state, &friends);
		let mut client = Client::new(layout(chat(), vec![InterfaceControl::Friends]));
		client.frame(&mut state, vec![]);
		toggle(&mut client, &mut state);
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(shown(&texts, &page), "the Friends page shows: {texts:?}");
		assert!(!shown(&texts, "Lobby"), "the tree gives way: {texts:?}");
		assert!(
			!shown(&texts, &plugin_chat),
			"and so does the plugin's chat: {texts:?}"
		);
		// An incoming call shows on the page; answering it opens the call's conversation.
		state.demo = false;
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		client.view.voice_available = true;
		state.voice.incoming = Some(Id(40));
		click(&mut client, &mut state, "Answer");
		assert_eq!(
			state.voice.active.as_ref().map(|call| call.channel),
			Some(Id(40)),
			"the call is answered"
		);
		assert_eq!(state.selected, Some(Id(40)), "its conversation opens");
		let hang_up = crate::i18n::translate("voice-call-controls-disconnect");
		let (_, names) = client.frame(&mut state, vec![]);
		assert!(
			names.iter().any(|(name, _)| *name == hang_up),
			"its stage offers the call's controls: {names:?}"
		);
		state.voice.active = None;
		// A friend's profile Join of a server voice channel shows that channel's stage.
		let mut joined = Vec::new();
		client
			.view
			.join_from_profile(&mut state, Id(10), Id(30), &mut joined)
			.unwrap();
		assert_eq!(state.selected, Some(Id(30)), "the joined channel opens");
		let (_, names) = client.frame(&mut state, vec![]);
		assert!(
			names.iter().any(|(name, _)| *name == hang_up),
			"its stage offers the call's controls: {names:?}"
		);
		// Outside its call, the voice channel a chat link in a DM opens keeps its text.
		state.voice.active = None;
		let _ = state.select(Id(40));
		let _ = state.open_chat_link(Some(Id(10)), Id(30), None).unwrap();
		assert_eq!(state.selected, Some(Id(30)), "the link opens the channel");
		let (texts, _) = client.frame(&mut state, vec![]);
		let voice_chat =
			crate::i18n::translate_args("composer-placeholder-voice", &[("channel", "Lobby")]);
		assert!(shown(&texts, &voice_chat), "its text shows: {texts:?}");
		state.demo = true;
		// A direct message opened there stays while the plugin restates the same window.
		let _ = state.select(Id(40));
		let mut restated = layout(chat(), vec![InterfaceControl::Friends]).unwrap();
		restated.tree.nodes.push(node("channel:31", "Stage"));
		client.view.set_plugin_interface(Some(restated));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert_eq!(state.selected, Some(Id(40)), "the direct message stays");
		assert!(
			shown(&texts, &direct),
			"the direct message shows: {texts:?}"
		);
		// Closing the page brings the tree back and reopens the plugin's chat.
		toggle(&mut client, &mut state);
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert_eq!(state.selected, Some(Id(20)), "the plugin's chat reopens");
		assert!(
			shown(&texts, &plugin_chat),
			"the plugin's chat shows: {texts:?}"
		);
		assert!(shown(&texts, "Stage"), "the tree is back: {texts:?}");
		// A plugin that switches its window takes the pane back.
		toggle(&mut client, &mut state);
		client
			.view
			.set_plugin_interface(layout(None, vec![InterfaceControl::Friends]));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			!shown(&texts, &page),
			"the window closed the page: {texts:?}"
		);
		assert!(shown(&texts, "Lobby"), "the tree returns: {texts:?}");
		// An interface that drops the control closes the page too, even before it has drawn,
		// and the chat window reopens the plugin's chat.
		client
			.view
			.set_plugin_interface(layout(chat(), vec![InterfaceControl::Friends]));
		toggle(&mut client, &mut state);
		client.view.set_plugin_interface(layout(chat(), Vec::new()));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			!shown(&texts, &page),
			"the dropped control closed the page: {texts:?}"
		);
		assert_eq!(state.selected, Some(Id(20)), "the plugin's chat reopens");
		assert!(
			shown(&texts, &plugin_chat),
			"the plugin's chat shows: {texts:?}"
		);
	}

	/// The Messages control swaps the plugin's tree and window for the client's own
	/// direct-message list and back: every direct and group conversation lists, picking one
	/// opens it in the pane, and the toggle then returns to the list and, from there, to the
	/// tree with the plugin's chat reopened. The Friends and Messages pages exclude each
	/// other, and a switched window or a dropped control closes the list.
	#[test]
	fn messages_control_swaps_the_layout_for_the_dm_list() {
		use extensions::{InterfaceControl, InterfaceWindow};
		let mut state = one_server();
		let mut dm = channel(40, 1, "Robin");
		dm.guild = None;
		dm.recipients = vec![user(2, "Robin")];
		state.channels.push(dm);
		let mut group = channel(41, 3, "Study group");
		group.guild = None;
		group.recipients = vec![user(2, "Robin"), user(3, "Sam")];
		state.channels.push(group);
		state
			.permissions
			.replace(test_support::permission_snapshot(&state))
			.unwrap();
		state.invalidate_navigation();
		let chat = || {
			Some(InterfaceWindow::Chat {
				channel_id: "20".into(),
			})
		};
		let layout = |window, controls| {
			let mut layout = interface(vec![node("channel:30", "Lobby")], window);
			layout.tree.controls = controls;
			Some(layout)
		};
		let friends = crate::i18n::translate("friends");
		let messages = crate::i18n::translate("direct-messages");
		let page = crate::i18n::translate("friends-add");
		let plugin_chat = crate::i18n::translate_args(
			"composer-placeholder-channel",
			&[("channel", "plans-and-notes")],
		);
		let direct =
			crate::i18n::translate_args("composer-placeholder-direct", &[("name", "Robin")]);
		let shown = |texts: &[(String, egui::Pos2)], needle: &str| {
			texts.iter().any(|(text, _)| text.contains(needle))
		};
		// Clicks the control with that accessible name, the lowest one carrying it (the
		// title bar and the pages repeat the same words); the click frame is the last drawn.
		let click = |client: &mut Client, state: &mut State, label: &str| {
			let (_, names) = client.frame(state, vec![]);
			let pos = names
				.iter()
				.filter(|(name, _)| name == label)
				.map(|(_, bounds)| bounds.center())
				.max_by(|a, b| a.y.total_cmp(&b.y))
				.unwrap_or_else(|| panic!("{label} control: {names:?}"));
			client.frame(state, vec![egui::Event::PointerMoved(pos)]);
			for pressed in [true, false] {
				client.frame(
					state,
					vec![egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					}],
				);
			}
		};
		// Clicks the painted text containing `needle`, like a channel-list row click.
		let click_text = |client: &mut Client, state: &mut State, needle: &str| {
			let (texts, _) = client.frame(state, vec![]);
			let pos = texts
				.iter()
				.find(|(text, _)| text.contains(needle))
				.map(|(_, point)| *point)
				.unwrap_or_else(|| panic!("{needle} text: {texts:?}"));
			client.frame(state, vec![egui::Event::PointerMoved(pos)]);
			for pressed in [true, false] {
				client.frame(
					state,
					vec![egui::Event::PointerButton {
						pos,
						button: egui::PointerButton::Primary,
						pressed,
						modifiers: egui::Modifiers::NONE,
					}],
				);
			}
		};
		let mut client = Client::new(layout(
			chat(),
			vec![InterfaceControl::Friends, InterfaceControl::Messages],
		));
		client.frame(&mut state, vec![]);
		click(&mut client, &mut state, &messages);
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			shown(&texts, "Robin"),
			"the direct message lists: {texts:?}"
		);
		assert!(
			shown(&texts, "Study group"),
			"the group conversation lists: {texts:?}"
		);
		assert!(!shown(&texts, "Lobby"), "the tree gives way: {texts:?}");
		assert!(
			!shown(&texts, &plugin_chat),
			"and so does the plugin's chat: {texts:?}"
		);
		// Picking a row opens its conversation in the pane.
		click_text(&mut client, &mut state, "Robin");
		client.frame(&mut state, vec![]);
		assert_eq!(state.selected, Some(Id(40)), "the conversation opens");
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			shown(&texts, &direct),
			"the direct message shows: {texts:?}"
		);
		// With a conversation open the toggle returns to the list.
		click(&mut client, &mut state, &messages);
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert_eq!(state.selected, None, "the conversation closes");
		assert!(shown(&texts, "Study group"), "the list is back: {texts:?}");
		// With nothing open it closes back to the tree, reopening the plugin's chat.
		click(&mut client, &mut state, &messages);
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(shown(&texts, "Lobby"), "the tree returns: {texts:?}");
		assert_eq!(state.selected, Some(Id(20)), "the plugin's chat reopens");
		// The two pages exclude each other.
		click(&mut client, &mut state, &messages);
		client.frame(&mut state, vec![]);
		click(&mut client, &mut state, &friends);
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(shown(&texts, &page), "the Friends page shows: {texts:?}");
		assert!(
			!shown(&texts, "Study group"),
			"the list gives way: {texts:?}"
		);
		// A switched window closes the list and the tree comes back.
		click(&mut client, &mut state, &friends);
		client.frame(&mut state, vec![]);
		click(&mut client, &mut state, &messages);
		client.frame(&mut state, vec![]);
		client.view.set_plugin_interface(layout(
			None,
			vec![InterfaceControl::Friends, InterfaceControl::Messages],
		));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			!shown(&texts, "Study group"),
			"the window closed the list: {texts:?}"
		);
		assert!(shown(&texts, "Lobby"), "the tree returns: {texts:?}");
		// An interface that drops the control closes the list too, and the chat reopens.
		click(&mut client, &mut state, &messages);
		client.frame(&mut state, vec![]);
		client
			.view
			.set_plugin_interface(layout(chat(), vec![InterfaceControl::Friends]));
		client.frame(&mut state, vec![]);
		let (texts, _) = client.frame(&mut state, vec![]);
		assert!(
			!shown(&texts, "Study group"),
			"the dropped control closed the list: {texts:?}"
		);
		assert_eq!(state.selected, Some(Id(20)), "the plugin's chat reopens");
	}
}
