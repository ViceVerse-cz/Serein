//! Native Serein egui side panel for KingMaps.net Sales CRM, Pending Agent Drafts, and MCP Server status.
use crate::mcp_runtime::McpRuntime;
use client_core::{Command, State};
use eframe::egui;
use kingmaps_mcp::{
	DraftReply, DraftStatus, KingMapsProduct, Lead, LeadStatus, ProductKind, ScanOptions,
	ScannableMessage, StageDraftInput, UpsertLeadInput, scan_messages,
};
use model::Id;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
	Accounts,
	Leads,
	Drafts,
	Catalog,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CatalogFilter {
	All,
	Mlo,
	Subscription,
}

pub enum PanelOutcome {
	FocusChannel {
		channel_id: Id,
		message_id: Option<Id>,
	},
	OpenDm {
		user_id: Id,
	},
	LoadComposer {
		channel_id: Id,
		content: String,
		focus_channel: bool,
	},
	ApproveAndSend {
		draft_id: i64,
		channel_id: Id,
		content: String,
	},
}

#[derive(Clone)]
struct UnifiedConversation {
	account_id: String,
	channel_id: String,
	name: String,
}

pub struct KingMapsPanel {
	pub open: bool,
	tab: Tab,
	account_label: String,
	account_proxy_url: String,
	account_custom_proxy: bool,
	unified_conversations: Vec<UnifiedConversation>,
	unified_servers: Vec<(String, String)>,
	accounts_loaded: bool,
	lead_filter: Option<LeadStatus>,
	lead_search: String,
	show_all_drafts: bool,
	catalog_filter: CatalogFilter,
	catalog_search: String,
	leads: Vec<Lead>,
	drafts: Vec<DraftReply>,
	draft_edits: BTreeMap<i64, String>,
	confirm_send_draft_id: Option<i64>,
	dirty: bool,
	last_refresh: Instant,
	copied_notice_until: Option<Instant>,
	status_banner: Option<(String, bool)>,
}

impl Default for KingMapsPanel {
	fn default() -> Self {
		Self {
			open: true,
			tab: Tab::Accounts,
			account_label: String::new(),
			account_proxy_url: String::new(),
			account_custom_proxy: false,
			unified_conversations: Vec::new(),
			unified_servers: Vec::new(),
			accounts_loaded: false,
			lead_filter: None,
			lead_search: String::new(),
			show_all_drafts: false,
			catalog_filter: CatalogFilter::All,
			catalog_search: String::new(),
			leads: Vec::new(),
			drafts: Vec::new(),
			draft_edits: BTreeMap::new(),
			confirm_send_draft_id: None,
			dirty: true,
			last_refresh: Instant::now() - Duration::from_secs(10),
			copied_notice_until: None,
			status_banner: None,
		}
	}
}

impl KingMapsPanel {
	pub fn mark_dirty(&mut self) {
		self.dirty = true;
	}

	fn refresh_if_needed(&mut self, runtime: &McpRuntime) {
		if !self.dirty && self.last_refresh.elapsed() < Duration::from_secs(3) {
			return;
		}
		self.dirty = false;
		self.last_refresh = Instant::now();
		if let Ok(leads) = runtime.bridge.crm().list_leads(
			self.lead_filter,
			None,
			Some(self.lead_search.as_str()),
			100,
		) {
			self.leads = leads;
		}
		let draft_status = (!self.show_all_drafts).then_some(DraftStatus::Pending);
		if let Ok(drafts) = runtime.bridge.crm().list_drafts(draft_status, 100) {
			for d in &drafts {
				self.draft_edits
					.entry(d.id)
					.or_insert_with(|| d.content.clone());
			}
			self.drafts = drafts;
		}
	}

	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		runtime: &McpRuntime,
	) -> Vec<PanelOutcome> {
		let mut outcomes = Vec::new();

		// Global shortcut Ctrl+Shift+K toggles the KingMaps Sales & MCP panel.
		if ui.input(|i| i.modifiers.command && i.modifiers.shift && i.key_pressed(egui::Key::K)) {
			self.open = !self.open;
			self.dirty = true;
		}

		self.refresh_if_needed(runtime);
		let palette = ui::design::palette(ui);

		let pending_draft_count = self
			.drafts
			.iter()
			.filter(|d| d.status == DraftStatus::Pending)
			.count();
		let new_lead_count = self
			.leads
			.iter()
			.filter(|l| l.status == LeadStatus::New)
			.count();

		if !self.open {
			egui::Panel::right("kingmaps-sales-rail")
				.exact_size(38.0)
				.resizable(false)
				.show_separator_line(true)
				.frame(
					egui::Frame::new()
						.fill(palette.sidebar)
						.inner_margin(egui::Margin::symmetric(4, 10)),
				)
				.show(ui, |ui| {
					ui.vertical_centered(|ui| {
						let mcp_up = runtime.server_info().is_some();
						let dot_color = if mcp_up {
							palette.positive
						} else {
							palette.danger
						};
						let (dot_rect, _) =
							ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
						ui.painter()
							.circle_filled(dot_rect.center(), 4.0, dot_color);
						ui.add_space(6.0);

						let btn = egui::Button::new(
							egui::RichText::new("KM")
								.strong()
								.size(11.0)
								.color(palette.accent_text),
						)
						.fill(palette.accent)
						.corner_radius(6)
						.min_size(egui::vec2(28.0, 28.0));
						if ui
							.add(btn)
							.on_hover_text("Open KingMaps Sales & MCP Panel (Ctrl+Shift+K)")
							.clicked()
						{
							self.open = true;
							self.dirty = true;
						}

						if pending_draft_count > 0 {
							ui.add_space(6.0);
							egui::Frame::new()
								.fill(palette.warning)
								.corner_radius(8)
								.inner_margin(egui::Margin::symmetric(5, 1))
								.show(ui, |ui| {
									ui.label(
										egui::RichText::new(format!("{pending_draft_count}"))
											.size(10.0)
											.strong()
											.color(egui::Color32::BLACK),
									);
								});
						}
						if new_lead_count > 0 {
							ui.add_space(4.0);
							egui::Frame::new()
								.fill(palette.raised)
								.stroke(egui::Stroke::new(1.0, palette.border))
								.corner_radius(8)
								.inner_margin(egui::Margin::symmetric(5, 1))
								.show(ui, |ui| {
									ui.label(
										egui::RichText::new(format!("{new_lead_count}"))
											.size(10.0)
											.color(palette.text_strong),
									);
								});
						}
					});
				});
			return outcomes;
		}

		egui::Panel::right("kingmaps-sales-panel")
			.default_size(356.0)
			.size_range(300.0..=500.0)
			.resizable(true)
			.show_separator_line(true)
			.frame(
				egui::Frame::new()
					.fill(palette.sidebar)
					.inner_margin(egui::Margin::same(12)),
			)
			.show(ui, |ui| {
				self.show_header(ui, runtime, &palette);
				ui.add_space(8.0);
				self.show_mcp_status_card(ui, runtime, &palette);
				ui.add_space(8.0);

				if let Some((msg, is_error)) = self.status_banner.clone() {
					let fill = if is_error {
						palette.danger.gamma_multiply(0.20)
					} else {
						palette.positive.gamma_multiply(0.18)
					};
					let stroke = if is_error {
						palette.danger
					} else {
						palette.positive
					};
					egui::Frame::new()
						.fill(fill)
						.stroke(egui::Stroke::new(1.0, stroke))
						.corner_radius(6)
						.inner_margin(egui::Margin::symmetric(8, 6))
						.show(ui, |ui| {
							ui.horizontal(|ui| {
								ui.label(
									egui::RichText::new(msg)
										.size(11.5)
										.color(palette.text_strong),
								);
								ui.with_layout(
									egui::Layout::right_to_left(egui::Align::Center),
									|ui| {
										if ui.small_button("×").clicked() {
											self.status_banner = None;
										}
									},
								);
							});
						});
					ui.add_space(6.0);
				}

				self.show_tabs(ui, &palette, new_lead_count, pending_draft_count);
				ui.separator();
				ui.add_space(4.0);

				egui::ScrollArea::vertical()
					.auto_shrink([false, false])
					.show(ui, |ui| match self.tab {
						Tab::Accounts => self.show_accounts_tab(ui, runtime, &palette),
						Tab::Leads => self.show_leads_tab(ui, runtime, &palette, &mut outcomes),
						Tab::Drafts => {
							self.show_drafts_tab(ui, state, runtime, &palette, &mut outcomes)
						}
						Tab::Catalog => {
							self.show_catalog_tab(ui, state, runtime, &palette, &mut outcomes)
						}
					});
			});

		outcomes
	}

	fn show_header(
		&mut self,
		ui: &mut egui::Ui,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
	) {
		ui.horizontal(|ui| {
			ui.label(
				egui::RichText::new("KingMaps Sales & MCP")
					.strong()
					.size(15.0)
					.color(palette.text_strong),
			);
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				if ui
					.add(
						egui::Button::new(egui::RichText::new("×").size(14.0))
							.fill(palette.raised)
							.corner_radius(6),
					)
					.on_hover_text("Collapse panel (Ctrl+Shift+K)")
					.clicked()
				{
					self.open = false;
				}
				if ui
					.add(
						egui::Button::new(egui::RichText::new("Scan").size(11.5))
							.fill(palette.accent)
							.corner_radius(6),
					)
					.on_hover_text("Scan cached & live messages for FiveM server-owner leads")
					.clicked()
				{
					self.run_quick_scan(runtime);
				}
			});
		});
	}

	fn show_mcp_status_card(
		&mut self,
		ui: &mut egui::Ui,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
	) {
		egui::Frame::new()
			.fill(palette.raised)
			.stroke(egui::Stroke::new(1.0, palette.border))
			.corner_radius(8)
			.inner_margin(egui::Margin::same(8))
			.show(ui, |ui| {
				if let Some(info) = runtime.server_info() {
					ui.horizontal(|ui| {
						let (dot, _) =
							ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
						ui.painter()
							.circle_filled(dot.center(), 4.0, palette.positive);
						ui.label(
							egui::RichText::new(format!("MCP {}", info.addr))
								.strong()
								.size(12.0)
								.color(palette.text_strong),
						);
						ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
							let copied = self
								.copied_notice_until
								.is_some_and(|until| Instant::now() < until);
							let label = if copied { "Copied!" } else { "Copy MCP Config" };
							if ui
								.add(
									egui::Button::new(egui::RichText::new(label).size(11.0))
										.fill(palette.selected)
										.corner_radius(5),
								)
								.clicked()
							{
								let bridge_hint = current_bridge_binary_hint();
								ui.ctx().copy_text(info.mcp_config_json(&bridge_hint));
								self.copied_notice_until =
									Some(Instant::now() + Duration::from_secs(2));
							}
						});
					});
					ui.add_space(2.0);
					ui.label(
						egui::RichText::new(format!(
							"Token: {} · 127.0.0.1 only · Human-in-the-loop",
							info.masked_token()
						))
						.size(10.5)
						.color(palette.muted),
					);
				} else {
					ui.label(
						egui::RichText::new(format!(
							"MCP offline: {}",
							runtime.startup_error.as_deref().unwrap_or("not started")
						))
						.size(11.5)
						.color(palette.danger),
					);
				}
			});
	}

	fn show_tabs(
		&mut self,
		ui: &mut egui::Ui,
		palette: &ui::design::Palette,
		new_leads: usize,
		pending_drafts: usize,
	) {
		ui.horizontal_wrapped(|ui| {
			let tabs = [
				(Tab::Accounts, "Accounts".to_owned()),
				(Tab::Leads, format!("Leads ({new_leads})")),
				(Tab::Drafts, format!("Drafts ({pending_drafts})")),
				(Tab::Catalog, "Catalog".to_owned()),
			];
			for (tab, title) in tabs {
				let selected = self.tab == tab;
				let btn = egui::Button::new(egui::RichText::new(title).size(12.0).strong().color(
					if selected {
						palette.accent_text
					} else {
						palette.text
					},
				))
				.fill(if selected {
					palette.accent
				} else {
					palette.raised
				})
				.corner_radius(6);
				if ui.add(btn).clicked() {
					self.tab = tab;
					self.dirty = true;
				}
			}
		});
	}

	fn refresh_accounts_view(&mut self, runtime: &McpRuntime) {
		self.unified_conversations.clear();
		self.unified_servers.clear();
		let channels = runtime
			.bridge
			.call_all_accounts("list_channels", &serde_json::json!({"include_dms":true}));
		for account in channels["structuredContent"]["accounts"]
			.as_array()
			.into_iter()
			.flatten()
		{
			let account_id = account["account_id"]
				.as_str()
				.unwrap_or("unknown")
				.to_owned();
			for channel in account["result"]["structuredContent"]["channels"]
				.as_array()
				.into_iter()
				.flatten()
			{
				if !matches!(channel["kind"].as_u64(), Some(1) | Some(3)) {
					continue;
				}
				self.unified_conversations.push(UnifiedConversation {
					account_id: account_id.clone(),
					channel_id: channel["id"].as_str().unwrap_or("").to_owned(),
					name: channel["name"]
						.as_str()
						.unwrap_or("Unnamed conversation")
						.to_owned(),
				});
			}
		}
		let guilds = runtime
			.bridge
			.call_all_accounts("list_guilds", &serde_json::json!({}));
		for account in guilds["structuredContent"]["accounts"]
			.as_array()
			.into_iter()
			.flatten()
		{
			let account_id = account["account_id"]
				.as_str()
				.unwrap_or("unknown")
				.to_owned();
			for guild in account["result"]["structuredContent"]["guilds"]
				.as_array()
				.into_iter()
				.flatten()
			{
				self.unified_servers.push((
					account_id.clone(),
					guild["name"]
						.as_str()
						.unwrap_or("Unnamed server")
						.to_owned(),
				));
			}
		}
		self.unified_conversations.truncate(100);
		self.unified_servers.truncate(250);
		self.accounts_loaded = true;
	}

	fn show_accounts_tab(
		&mut self,
		ui: &mut egui::Ui,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
	) {
		if !self.accounts_loaded {
			self.refresh_accounts_view(runtime);
		}
		ui.horizontal(|ui| {
			ui.label(
				egui::RichText::new("Account workers")
					.strong()
					.color(palette.text_strong),
			);
			if ui.small_button("Refresh all").clicked() {
				self.refresh_accounts_view(runtime);
			}
		});
		ui.label(egui::RichText::new("Each worker has its own login, cache and proxy. Sign-in and verification stay in its native window.").size(11.0).color(palette.muted));
		ui.add_space(6.0);
		for worker in runtime.account_workers() {
			egui::Frame::new()
				.fill(palette.raised)
				.corner_radius(6)
				.inner_margin(egui::Margin::same(7))
				.show(ui, |ui| {
					ui.label(
						egui::RichText::new(
							worker
								.label
								.clone()
								.unwrap_or_else(|| "Marketing account".into()),
						)
						.strong(),
					);
					ui.label(
						egui::RichText::new(format!(
							"{} · {} · {}",
							worker.slot_id,
							if worker.running { "running" } else { "stopped" },
							worker.proxy_mode
						))
						.size(10.5)
						.color(palette.muted),
					);
					ui.horizontal_wrapped(|ui| {
						if worker.running {
							if ui.small_button("Stop").clicked() {
								let result = runtime.bridge.stop_account(
									&serde_json::json!({"account_id":worker.slot_id}),
								);
								self.status_banner =
									result.get("error").map(|error| (error.to_string(), true));
								self.accounts_loaded = false;
							}
							if ui.small_button("Show").clicked() {
								self.status_banner = runtime
									.show_account(&worker.slot_id)
									.err()
									.map(|error| (error, true));
							}
						} else if ui.small_button("Start").clicked() {
							let result = runtime
								.bridge
								.start_account(&serde_json::json!({"account_id":worker.slot_id}));
							self.status_banner =
								result.get("error").map(|error| (error.to_string(), true));
							self.accounts_loaded = false;
						}
						if ui.small_button("Direct").clicked() {
							let result = runtime.bridge.set_account_proxy(
								&serde_json::json!({"account_id":worker.slot_id,"mode":"direct"}),
							);
							self.status_banner =
								result.get("error").map(|error| (error.to_string(), true));
						}
						if ui.small_button("Remove").clicked() {
							self.status_banner = runtime
								.remove_account(&worker.slot_id)
								.err()
								.map(|error| (error, true));
							self.accounts_loaded = false;
						}
					});
				});
			ui.add_space(5.0);
		}
		ui.separator();
		ui.label("Add an isolated account");
		ui.add(
			egui::TextEdit::singleline(&mut self.account_label)
				.hint_text("Label (for example, EU outreach)"),
		);
		ui.checkbox(&mut self.account_custom_proxy, "Use a custom proxy");
		if self.account_custom_proxy {
			ui.add(
				egui::TextEdit::singleline(&mut self.account_proxy_url)
					.hint_text("socks5h://host:port or http://host:port"),
			);
		}
		if ui.button("Add account").clicked() {
			let network = model::NetworkBypass {
				mode: if self.account_custom_proxy {
					model::NetworkBypassMode::CustomProxy
				} else {
					model::NetworkBypassMode::Direct
				},
				proxy_url: self.account_proxy_url.clone(),
				..model::NetworkBypass::default()
			};
			let label = if self.account_label.trim().is_empty() {
				format!("Marketing {}", runtime.account_workers().len() + 1)
			} else {
				self.account_label.trim().to_owned()
			};
			self.status_banner = match runtime.add_account(label, network) {
				Ok(_) => {
					self.account_label.clear();
					Some(("Account added. Start it to sign in.".into(), false))
				}
				Err(error) => Some((error, true)),
			};
		}
		ui.separator();
		ui.label(
			egui::RichText::new(format!(
				"Unified DMs ({})",
				self.unified_conversations.len()
			))
			.strong(),
		);
		for conversation in self.unified_conversations.clone() {
			ui.horizontal(|ui| {
				ui.label(
					egui::RichText::new(format!(
						"{} · {}",
						conversation.account_id, conversation.name
					))
					.size(11.0),
				);
				if ui.small_button("Open").clicked() {
					let result = runtime.bridge.call_account_tool(
						&conversation.account_id,
						"focus_channel",
						&serde_json::json!({"channel_id":conversation.channel_id}),
					);
					self.status_banner = result.get("error").map(|error| (error.to_string(), true));
				}
			});
		}
		ui.separator();
		ui.label(
			egui::RichText::new(format!("All servers ({})", self.unified_servers.len())).strong(),
		);
		for (account, server) in &self.unified_servers {
			ui.label(
				egui::RichText::new(format!("{account} · {server}"))
					.size(11.0)
					.color(palette.muted),
			);
		}
	}

	fn show_leads_tab(
		&mut self,
		ui: &mut egui::Ui,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
		outcomes: &mut Vec<PanelOutcome>,
	) {
		ui.horizontal_wrapped(|ui| {
			let filters: [(Option<LeadStatus>, &str); 6] = [
				(None, "All"),
				(Some(LeadStatus::New), "New"),
				(Some(LeadStatus::Contacted), "Contacted"),
				(Some(LeadStatus::Replied), "Replied"),
				(Some(LeadStatus::Won), "Won"),
				(Some(LeadStatus::Ignored), "Ignored"),
			];
			for (f, label) in filters {
				let active = self.lead_filter == f;
				if ui
					.selectable_label(active, egui::RichText::new(label).size(11.0))
					.clicked()
				{
					self.lead_filter = f;
					self.dirty = true;
				}
			}
		});

		ui.add_space(4.0);
		let search_resp = ui.add(
			egui::TextEdit::singleline(&mut self.lead_search)
				.hint_text("Filter leads by user, server, MLO…")
				.desired_width(f32::INFINITY),
		);
		if search_resp.changed() {
			self.dirty = true;
		}
		ui.add_space(8.0);

		if self.leads.is_empty() {
			ui.label(
				egui::RichText::new(
					"No leads yet. Click 'Scan' above or let your MCP agent call scan_for_leads / upsert_lead.",
				)
				.size(12.0)
				.color(palette.muted),
			);
			return;
		}

		let leads = self.leads.clone();
		for lead in leads {
			self.show_lead_card(ui, &lead, runtime, palette, outcomes);
			ui.add_space(6.0);
		}
	}

	fn show_lead_card(
		&mut self,
		ui: &mut egui::Ui,
		lead: &Lead,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
		outcomes: &mut Vec<PanelOutcome>,
	) {
		egui::Frame::new()
			.fill(palette.raised)
			.stroke(egui::Stroke::new(1.0, palette.border))
			.corner_radius(8)
			.inner_margin(egui::Margin::same(8))
			.show(ui, |ui| {
				ui.horizontal(|ui| {
					let badge_color = if lead.intent_score >= 75 {
						palette.positive
					} else if lead.intent_score >= 50 {
						palette.warning
					} else {
						palette.muted
					};
					egui::Frame::new()
						.fill(badge_color.gamma_multiply(0.22))
						.stroke(egui::Stroke::new(1.0, badge_color))
						.corner_radius(4)
						.inner_margin(egui::Margin::symmetric(5, 1))
						.show(ui, |ui| {
							ui.label(
								egui::RichText::new(format!("{}%", lead.intent_score))
									.size(10.5)
									.strong()
									.color(badge_color),
							);
						});
					ui.label(
						egui::RichText::new(&lead.username)
							.strong()
							.size(12.5)
							.color(palette.text_strong),
					);
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						let mut next_status = lead.status;
						egui::ComboBox::from_id_salt(("lead_status", lead.id))
							.width(86.0)
							.selected_text(lead.status.as_str())
							.show_ui(ui, |ui| {
								for st in LeadStatus::ALL {
									ui.selectable_value(&mut next_status, st, st.as_str());
								}
							});
						if next_status != lead.status {
							let _ = runtime.bridge.crm().update_lead_status(lead.id, next_status);
							self.dirty = true;
						}
					});
				});

				if lead.guild_name.is_some() || lead.channel_name.is_some() {
					let loc = format!(
						"{} › #{}",
						lead.guild_name.as_deref().unwrap_or("Direct / Server"),
						lead.channel_name
							.as_deref()
							.or(lead.channel_id.as_deref())
							.unwrap_or("channel")
					);
					ui.label(egui::RichText::new(loc).size(10.5).color(palette.muted));
				}

				if !lead.snippet.is_empty() {
					ui.add_space(3.0);
					ui.label(
						egui::RichText::new(&lead.snippet)
							.size(11.5)
							.color(palette.text),
					);
				}

				if let Some(prod_name) = &lead.recommended_product_name {
					ui.add_space(4.0);
					ui.horizontal_wrapped(|ui| {
						ui.label(
							egui::RichText::new(format!("Match: {prod_name}"))
								.size(11.0)
								.strong()
								.color(palette.accent),
						);
						if let Some(url) = &lead.recommended_product_url {
							ui.hyperlink_to(egui::RichText::new("kingmaps.net ↗").size(11.0), url);
						}
					});
				}

				ui.add_space(5.0);
				ui.horizontal(|ui| {
					if let Some(ch_str) = &lead.channel_id
						&& let Ok(channel_id) = ch_str.parse::<Id>()
						&& ui.small_button("Jump").clicked()
					{
						let message_id = lead
							.message_id
							.as_deref()
							.and_then(|m| m.parse::<Id>().ok());
						outcomes.push(PanelOutcome::FocusChannel {
							channel_id,
							message_id,
						});
					}
					if let Ok(user_id) = lead.user_id.parse::<Id>()
						&& ui.small_button("Open DM").clicked()
					{
						outcomes.push(PanelOutcome::OpenDm { user_id });
					}
					if let Some(code) = extract_invite_code(&lead.notes)
						&& ui.small_button("Join Server").clicked()
					{
						runtime
							.bridge
							.send_ui_action(kingmaps_mcp::UiAction::JoinInvite { code });
					}
					if let Some(ch_str) = &lead.channel_id
						&& ui.small_button("Stage Draft").clicked()
					{
						let product_url = lead
							.recommended_product_url
							.clone()
							.unwrap_or_else(|| "https://kingmaps.net/".to_owned());
						let product_name = lead
							.recommended_product_name
							.clone()
							.unwrap_or_else(|| "KingMaps MLOs".to_owned());
						let reply = format!(
							"Hey {}! Saw you were looking for {} — KingMaps has an optimized {} over at {} (20% off Christmas Sale live right now!). Feel free to check previews in https://discord.gg/kingmaps.",
							lead.username, lead.need, product_name, product_url
						);
						match runtime.bridge.crm().stage_draft(StageDraftInput {
							lead_id: Some(lead.id),
							guild_id: lead.guild_id.clone(),
							channel_id: ch_str.clone(),
							channel_name: lead.channel_name.clone(),
							target_user_id: Some(lead.user_id.clone()),
							target_username: Some(lead.username.clone()),
							reply_to_message_id: lead.message_id.clone(),
							content: reply,
							recommended_product_url: lead.recommended_product_url.clone(),
							rationale: Some(format!("Staged from lead #{} ({})", lead.id, lead.need)),
							load_into_composer: false,
						}) {
							Ok(_) => {
								self.tab = Tab::Drafts;
								self.dirty = true;
								self.status_banner = Some((
									"Draft added to Pending Agent Drafts for your review.".into(),
									false,
								));
							}
							Err(err) => {
								self.status_banner = Some((err.to_string(), true));
							}
						}
					}
				});
			});
	}

	fn show_drafts_tab(
		&mut self,
		ui: &mut egui::Ui,
		state: &mut State,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
		outcomes: &mut Vec<PanelOutcome>,
	) {
		ui.horizontal(|ui| {
			ui.label(
				egui::RichText::new("Human approval required before sending.")
					.size(11.0)
					.color(palette.muted),
			);
			ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
				if ui.checkbox(&mut self.show_all_drafts, "History").changed() {
					self.dirty = true;
				}
			});
		});
		ui.add_space(6.0);

		if let Some(channel) = state.selected.and_then(|id| state.channel(id))
			&& let Some(guild) = channel.guild
			&& matches!(channel.kind, 0 | 5 | 10..=12)
		{
			let label = ui::i18n::translate("kingmaps-draft-promo");
			if ui.button(format!("{label} · #{}", channel.name)).clicked() {
				let promo = StageDraftInput {
					lead_id: None,
					guild_id: Some(guild.to_string()),
					channel_id: channel.id.to_string(),
					channel_name: Some(format!("#{} · {}", channel.name, channel.id)),
					target_user_id: None,
					target_username: None,
					reply_to_message_id: None,
					content: concat!(
						"Hey! I'm part of the team at https://kingmaps.net. We've spent a long time ",
						"building FiveM interiors and would love feedback from US RP communities. ",
						"Which would you like to see a walkthrough of: Pillbox Hospital or Le Miroir?"
					)
					.into(),
					recommended_product_url: Some("https://kingmaps.net".into()),
					rationale: None,
					load_into_composer: false,
				};
				match runtime.bridge.crm().stage_draft(promo) {
					Ok(_) => {
						self.confirm_send_draft_id = None;
						self.show_all_drafts = false;
						self.dirty = true;
						ui.ctx().request_repaint();
					}
					Err(error) => self.status_banner = Some((error.to_string(), true)),
				}
			}
			ui.add_space(6.0);
		}

		if self.drafts.is_empty() {
			ui.label(
				egui::RichText::new(
					"No pending agent drafts. Stage a reply from a lead or via MCP `stage_draft_reply`.",
				)
				.size(12.0)
				.color(palette.muted),
			);
			return;
		}

		let drafts = self.drafts.clone();
		for draft in drafts {
			let active = draft
				.channel_id
				.parse::<Id>()
				.is_ok_and(|id| Some(id) == state.selected);
			self.show_draft_card(ui, &draft, active, runtime, palette, outcomes);
			ui.add_space(6.0);
		}
	}

	fn show_draft_card(
		&mut self,
		ui: &mut egui::Ui,
		draft: &DraftReply,
		active: bool,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
		outcomes: &mut Vec<PanelOutcome>,
	) {
		egui::Frame::new()
			.fill(palette.raised)
			.stroke(egui::Stroke::new(1.0, palette.border))
			.corner_radius(8)
			.inner_margin(egui::Margin::same(8))
			.show(ui, |ui| {
				ui.horizontal(|ui| {
					let ch_label = draft
						.channel_name
						.as_deref()
						.map(|n| format!("#{n}"))
						.unwrap_or_else(|| format!("ch:{}", draft.channel_id));
					ui.label(
						egui::RichText::new(ch_label)
							.strong()
							.size(12.0)
							.color(palette.text_strong),
					);
					if let Some(target) = &draft.target_username {
						ui.label(
							egui::RichText::new(format!("→ @{target}"))
								.size(11.0)
								.color(palette.accent),
						);
					}
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						ui.label(
							egui::RichText::new(draft.status.as_str())
								.size(10.5)
								.color(palette.muted),
						);
					});
				});

				if !draft.rationale.is_empty() {
					ui.label(
						egui::RichText::new(&draft.rationale)
							.size(10.5)
							.color(palette.muted),
					);
				}

				ui.add_space(4.0);
				let buf = self
					.draft_edits
					.entry(draft.id)
					.or_insert_with(|| draft.content.clone());
				let edit = ui.add(
					egui::TextEdit::multiline(buf)
						.desired_rows(3)
						.desired_width(f32::INFINITY),
				);
				if edit.lost_focus() && *buf != draft.content {
					let _ = runtime.bridge.crm().update_draft_content(draft.id, buf);
				}

				if let Ok(cd) = runtime
					.bridge
					.crm()
					.check_channel_cooldown(&draft.channel_id)
					&& !cd.allowed
				{
					ui.label(
						egui::RichText::new(format!(
							"Channel cooldown active: {}s remaining",
							cd.remaining_seconds
						))
						.size(10.5)
						.color(palette.warning),
					);
				}

				ui.add_space(5.0);
				let current_text = self
					.draft_edits
					.get(&draft.id)
					.cloned()
					.unwrap_or_else(|| draft.content.clone());

				if self.confirm_send_draft_id == Some(draft.id)
					&& (!active || edit.changed() || draft.status != DraftStatus::Pending)
				{
					self.confirm_send_draft_id = None;
				}
				if self.confirm_send_draft_id == Some(draft.id) {
					ui.label(format!("#{}", draft.channel_id));
					ui.horizontal(|ui| {
						if ui
							.add(
								egui::Button::new(
									egui::RichText::new("Confirm Send Now")
										.size(11.5)
										.color(egui::Color32::WHITE),
								)
								.fill(palette.positive)
								.corner_radius(5),
							)
							.clicked()
						{
							if let Ok(channel_id) = draft.channel_id.parse::<Id>() {
								outcomes.push(PanelOutcome::ApproveAndSend {
									draft_id: draft.id,
									channel_id,
									content: current_text.clone(),
								});
							}
							self.confirm_send_draft_id = None;
							self.dirty = true;
						}
						if ui.small_button("Cancel").clicked() {
							self.confirm_send_draft_id = None;
						}
					});
				} else {
					ui.horizontal(|ui| {
						if let Ok(channel_id) = draft.channel_id.parse::<Id>()
							&& ui.small_button("Load in Composer").clicked()
						{
							let _ = runtime
								.bridge
								.crm()
								.mark_draft_status(draft.id, DraftStatus::LoadedInComposer);
							outcomes.push(PanelOutcome::LoadComposer {
								channel_id,
								content: current_text.clone(),
								focus_channel: true,
							});
							self.dirty = true;
						}
						if draft.status != DraftStatus::ApprovedSent
							&& draft.status != DraftStatus::Dismissed
						{
							if draft.status == DraftStatus::Pending
								&& ui
									.add_enabled(
										active,
										egui::Button::new("Approve & Send…").small(),
									)
									.on_disabled_hover_text(ui::i18n::translate(
										"kingmaps-focus-channel",
									))
									.clicked()
							{
								self.confirm_send_draft_id = Some(draft.id);
							}
							if ui.small_button("Dismiss").clicked() {
								let _ = runtime
									.bridge
									.crm()
									.mark_draft_status(draft.id, DraftStatus::Dismissed);
								self.dirty = true;
							}
						}
					});
				}
			});
	}

	fn show_catalog_tab(
		&mut self,
		ui: &mut egui::Ui,
		state: &State,
		runtime: &McpRuntime,
		palette: &ui::design::Palette,
		outcomes: &mut Vec<PanelOutcome>,
	) {
		let catalog = runtime.bridge.catalog();
		egui::Frame::new()
			.fill(palette.accent.gamma_multiply(0.14))
			.stroke(egui::Stroke::new(1.0, palette.accent))
			.corner_radius(6)
			.inner_margin(egui::Margin::same(8))
			.show(ui, |ui| {
				ui.label(
					egui::RichText::new(format!(
						"{} · valid through {}",
						catalog.promo.title, catalog.promo.valid_through
					))
					.strong()
					.size(11.5)
					.color(palette.text_strong),
				);
				ui.horizontal(|ui| {
					ui.hyperlink_to("kingmaps.net ↗", &catalog.storefront_url);
					ui.label("·");
					ui.hyperlink_to("Discord ↗", &catalog.discord_url);
				});
			});
		ui.add_space(6.0);

		ui.horizontal(|ui| {
			for (f, label) in [
				(CatalogFilter::All, "All"),
				(CatalogFilter::Mlo, "MLOs"),
				(CatalogFilter::Subscription, "Kingmaps Pro"),
			] {
				if ui
					.selectable_label(self.catalog_filter == f, label)
					.clicked()
				{
					self.catalog_filter = f;
				}
			}
		});
		ui.add_space(4.0);
		ui.add(
			egui::TextEdit::singleline(&mut self.catalog_search)
				.hint_text("Search Pillbox, MRPD, Le Miroir, Pro…")
				.desired_width(f32::INFINITY),
		);
		ui.add_space(6.0);

		let kind = match self.catalog_filter {
			CatalogFilter::All => None,
			CatalogFilter::Mlo => Some(ProductKind::Mlo),
			CatalogFilter::Subscription => Some(ProductKind::Subscription),
		};
		let items = catalog.filter(Some(&self.catalog_search), None, kind.as_ref());
		for product in items {
			self.show_catalog_card(ui, &product, state.selected, palette, outcomes);
			ui.add_space(5.0);
		}
	}

	fn show_catalog_card(
		&mut self,
		ui: &mut egui::Ui,
		product: &KingMapsProduct,
		selected_channel: Option<Id>,
		palette: &ui::design::Palette,
		outcomes: &mut Vec<PanelOutcome>,
	) {
		egui::Frame::new()
			.fill(palette.raised)
			.stroke(egui::Stroke::new(1.0, palette.border))
			.corner_radius(7)
			.inner_margin(egui::Margin::same(8))
			.show(ui, |ui| {
				ui.horizontal(|ui| {
					ui.label(
						egui::RichText::new(&product.name)
							.strong()
							.size(12.0)
							.color(palette.text_strong),
					);
					ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
						ui.label(
							egui::RichText::new(&product.category)
								.size(10.0)
								.color(palette.muted),
						);
					});
				});
				ui.label(
					egui::RichText::new(&product.summary)
						.size(11.0)
						.color(palette.text),
				);
				ui.add_space(4.0);
				ui.horizontal(|ui| {
					if ui.small_button("Copy URL").clicked() {
						ui.ctx().copy_text(product.url.clone());
						self.status_banner =
							Some((format!("Copied {}", product.url), false));
					}
					if let Some(ch) = selected_channel
						&& ui.small_button("Insert Pitch").clicked()
					{
						let pitch = format!(
							"Check out KingMaps {} ({}) — super optimized for FiveM RP, and the 20% Christmas Sale is live right now!",
							product.name, product.url
						);
						outcomes.push(PanelOutcome::LoadComposer {
							channel_id: ch,
							content: pitch,
							focus_channel: false,
						});
					}
					ui.hyperlink_to("Open ↗", &product.url);
				});
			});
	}

	fn run_quick_scan(&mut self, runtime: &McpRuntime) {
		let snap = runtime.bridge.snapshot();
		let cached = runtime
			.bridge
			.query_cached_messages(None, None, None, None, 200);
		let scannable: Vec<ScannableMessage> = cached
			.into_iter()
			.map(|m| ScannableMessage {
				message_id: m.message_id,
				channel_id: m.channel_id,
				channel_name: m.channel_name,
				guild_id: m.guild_id,
				guild_name: m.guild_name,
				author_id: m.author_id,
				author_name: m.author_name,
				is_bot: m.is_bot,
				content: m.content,
			})
			.collect();
		let catalog = runtime.bridge.catalog();
		let hits = scan_messages(
			&scannable,
			&catalog,
			&ScanOptions {
				min_score: 35,
				limit: 25,
				custom_keywords: vec![],
				exclude_author_id: snap.account_id,
			},
		);
		let mut saved = 0usize;
		for c in &hits {
			let top = c.recommended_products.first().map(|m| &m.product);
			if runtime
				.bridge
				.crm()
				.upsert_lead(UpsertLeadInput {
					id: None,
					user_id: c.author_id.clone(),
					username: c.author_name.clone(),
					guild_id: c.guild_id.clone(),
					guild_name: c.guild_name.clone(),
					channel_id: Some(c.channel_id.clone()),
					channel_name: c.channel_name.clone(),
					message_id: Some(c.message_id.clone()),
					snippet: Some(c.snippet.clone()),
					need: c.inferred_need.clone(),
					intent_score: c.intent_score,
					recommended_product_id: top.map(|p| p.id.clone()),
					recommended_product_name: top.map(|p| p.name.clone()),
					recommended_product_url: top.map(|p| p.url.clone()),
					status: Some(LeadStatus::New),
					notes: Some(format!("Signals: {}", c.signals.join(", "))),
				})
				.is_ok()
			{
				saved += 1;
			}
		}
		self.dirty = true;
		self.tab = Tab::Leads;
		self.status_banner = Some((
			format!(
				"Scanned {} cached/live messages → {} high-intent leads saved.",
				scannable.len(),
				saved
			),
			false,
		));
	}
}

fn extract_invite_code(text: &str) -> Option<String> {
	for prefix in [
		"https://discord.gg/",
		"discord.gg/",
		"https://discord.com/invite/",
	] {
		if let Some(idx) = text.find(prefix) {
			let rest = &text[idx + prefix.len()..];
			let code: String = rest
				.chars()
				.take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
				.collect();
			if !code.is_empty() {
				return Some(code);
			}
		}
	}
	None
}

fn current_bridge_binary_hint() -> String {
	if let Ok(exe) = std::env::current_exe()
		&& let Some(dir) = exe.parent()
	{
		let name = if cfg!(windows) {
			"serein-mcp-bridge.exe"
		} else {
			"serein-mcp-bridge"
		};
		return dir.join(name).display().to_string();
	}
	if cfg!(windows) {
		"serein-mcp-bridge.exe".to_owned()
	} else {
		"serein-mcp-bridge".to_owned()
	}
}

/// Applies a user-approved send or navigation outcome to Serein's `State`, returning any Discord `Command`s.
pub fn apply_panel_outcome(
	outcome: PanelOutcome,
	state: &mut State,
	runtime: &McpRuntime,
	panel: &mut KingMapsPanel,
) -> (Vec<Command>, Option<(Id, String)>) {
	let mut commands = Vec::new();
	let mut draft_to_save = None;

	match outcome {
		PanelOutcome::FocusChannel {
			channel_id,
			message_id,
		} => {
			state.search_target = message_id;
			if let Some(cmd) = state.select(channel_id) {
				commands.push(cmd);
			}
		}
		PanelOutcome::OpenDm { user_id } => {
			let found_user = state
				.timeline
				.iter()
				.find(|m| m.author.id == user_id)
				.map(|m| m.author.clone())
				.or_else(|| {
					state
						.channels
						.iter()
						.flat_map(|c| c.recipients.iter())
						.find(|u| u.id == user_id)
						.cloned()
				});
			if let Some(existing_id) = state
				.channels
				.iter()
				.find(|c| {
					c.guild.is_none()
						&& c.kind == 1
						&& c.recipients.len() == 1
						&& c.recipients[0].id == user_id
				})
				.map(|c| c.id)
			{
				if let Some(cmd) = state.select(existing_id) {
					commands.push(cmd);
				}
			} else if let Some(cmd) = state.open_friend_dm(user_id) {
				commands.push(cmd);
			} else if let Some(user) = found_user {
				if let Some(cmd) = state.open_user_dm(&user) {
					commands.push(cmd);
				}
			} else {
				state.status = "Open a shared server channel with this user to start a DM.";
			}
		}
		PanelOutcome::LoadComposer {
			channel_id,
			content,
			focus_channel,
		} => {
			if focus_channel && let Some(cmd) = state.select(channel_id) {
				commands.push(cmd);
			}
			state.drafts.insert(channel_id, content.clone());
			state.revision += 1;
			draft_to_save = Some((channel_id, content));
		}
		PanelOutcome::ApproveAndSend {
			draft_id,
			channel_id,
			content,
		} => {
			if let Some(cmd) = prepare_channel_send(state, channel_id, &content) {
				commands.push(cmd);
				let _ = runtime
					.bridge
					.crm()
					.mark_draft_status(draft_id, DraftStatus::ApprovedSent);
				panel.status_banner = Some((
					"Approved draft queued for delivery via Serein.".into(),
					false,
				));
			} else {
				panel.status_banner = Some((
					"Could not queue send (focus the channel and ensure Discord is connected)."
						.into(),
					true,
				));
			}
			panel.mark_dirty();
		}
	}

	(commands, draft_to_save)
}

fn prepare_channel_send(state: &mut State, channel_id: Id, content: &str) -> Option<Command> {
	if state.selected != Some(channel_id) {
		return None;
	}
	state.prepare_text_send(content)
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn approval_cannot_send_into_another_active_conversation() {
		let mut state = State {
			auth: client_core::auth::AuthState::Authenticated,
			freshness: model::Freshness::Fresh,
			gateway_connected: true,
			..State::default()
		};
		state.channels.push(model::Channel {
			id: Id(1),
			name: "Synthetic DM".into(),
			kind: 1,
			guild: None,
			parent_id: None,
			position: 0,
			recipients: vec![],
			last_message: None,
			icon: None,
			member_list_id: None,
			tags: None,
			message_count: None,
			user_limit: None,
			bitrate: None,
			slowmode: 0,
		});
		state.selected = Some(Id(1));
		assert!(prepare_channel_send(&mut state, Id(2), "wrong destination").is_none());
		assert!(matches!(
			prepare_channel_send(&mut state, Id(1), "reviewed"),
			Some(Command::Send { channel: Id(1), content, .. }) if content == "reviewed"
		));
	}
}
