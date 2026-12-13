//! Embedded KingMaps MCP server lifecycle, live Discord state snapshot sync, and UI action bridge.
use crate::account_manager::{AccountDraft, AccountManager, AccountStatus};
use client_core::State;
use eframe::egui;
use kingmaps_mcp::bridge::{AccountControl, AccountWorker, LoadedRole, RoleDirectory};
use kingmaps_mcp::{
	DEFAULT_MCP_PORT, DiscordSnapshot, InviteJoinSnapshot, KingMapsCatalog, KingMapsCrmStore,
	McpBridge, McpServerInfo, OwnProfileSnapshot, RunningMcpServer, SnapshotChannel, SnapshotGuild,
	SnapshotMessage, SnapshotUser, UiAction, discord_channel_kind_label, generate_token,
	start_server,
};
use model::Id;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

pub struct DesktopAccountControl {
	inner: Mutex<AccountManager>,
}

impl AccountControl for DesktopAccountControl {
	fn workers(&self) -> Vec<AccountWorker> {
		let mut manager = self
			.inner
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner);
		let statuses: std::collections::BTreeMap<String, AccountStatus> = manager
			.status()
			.into_iter()
			.map(|entry| (entry.slot_id.to_owned(), entry.status))
			.collect();
		manager
			.list()
			.iter()
			.filter_map(|account| {
				let discovery_path = manager.discovery_path(account.id()).ok()?;
				let running = matches!(
					statuses.get(account.id()),
					Some(AccountStatus::Running { .. })
				);
				Some(AccountWorker {
					slot_id: account.id().to_owned(),
					discord_id: account.account_id().map(str::to_owned),
					label: account.label().map(str::to_owned),
					running,
					proxy_mode: format!("{:?}", account.network_bypass().mode).to_lowercase(),
					discovery_path,
				})
			})
			.collect()
	}

	fn add(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
		let label = args
			.get("label")
			.and_then(serde_json::Value::as_str)
			.unwrap_or("Marketing account")
			.trim();
		if label.is_empty() || label.chars().count() > 80 {
			return Err("label must contain 1 to 80 characters".into());
		}
		let mode = match args
			.get("mode")
			.and_then(serde_json::Value::as_str)
			.unwrap_or("direct")
		{
			"direct" => model::NetworkBypassMode::Direct,
			"system" => model::NetworkBypassMode::System,
			"custom_proxy" => model::NetworkBypassMode::CustomProxy,
			_ => return Err("mode must be direct, system or custom_proxy".into()),
		};
		let network_bypass = model::NetworkBypass {
			mode,
			proxy_url: args
				.get("proxy_url")
				.and_then(serde_json::Value::as_str)
				.unwrap_or("")
				.to_owned(),
			..model::NetworkBypass::default()
		};
		self.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.upsert(AccountDraft {
				slot_id: None,
				account_id: None,
				label: Some(label.to_owned()),
				network_bypass,
			})
			.map(|slot_id| serde_json::json!({"account_id":slot_id,"label":label,"running":false}))
			.map_err(|error| error.to_string())
	}

	fn start(&self, slot_id: &str) -> Result<serde_json::Value, String> {
		self.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.start(slot_id)
			.map(|pid| serde_json::json!({"account_id":slot_id,"running":true,"pid":pid}))
			.map_err(|error| error.to_string())
	}

	fn stop(&self, slot_id: &str) -> Result<serde_json::Value, String> {
		self.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.stop(slot_id)
			.map(|_| serde_json::json!({"account_id":slot_id,"running":false}))
			.map_err(|error| error.to_string())
	}

	fn show(&self, slot_id: &str) -> Result<serde_json::Value, String> {
		self.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.show(slot_id)
			.map(|_| serde_json::json!({"account_id":slot_id,"shown":true}))
			.map_err(|error| error.to_string())
	}

	fn remove(&self, slot_id: &str) -> Result<serde_json::Value, String> {
		self.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.remove(slot_id)
			.map(|_| serde_json::json!({"account_id":slot_id,"removed":true,"data_deleted":false}))
			.map_err(|error| error.to_string())
	}

	fn set_proxy(&self, args: &serde_json::Value) -> Result<serde_json::Value, String> {
		let slot_id = args
			.get("account_id")
			.and_then(serde_json::Value::as_str)
			.ok_or_else(|| "account_id is required".to_owned())?;
		let mode = match args.get("mode").and_then(serde_json::Value::as_str) {
			Some("direct") => model::NetworkBypassMode::Direct,
			Some("system") => model::NetworkBypassMode::System,
			Some("custom_proxy") => model::NetworkBypassMode::CustomProxy,
			_ => return Err("mode must be direct, system or custom_proxy".into()),
		};
		let network_bypass = model::NetworkBypass {
			mode,
			proxy_url: args
				.get("proxy_url")
				.and_then(serde_json::Value::as_str)
				.unwrap_or("")
				.to_owned(),
			..model::NetworkBypass::default()
		};
		let mut manager = self
			.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?;
		let existing = manager
			.list()
			.iter()
			.find(|account| account.id() == slot_id)
			.map(|account| {
				(
					account.account_id().map(str::to_owned),
					account.label().map(str::to_owned),
				)
			})
			.ok_or_else(|| "account slot not found".to_owned())?;
		manager
			.upsert(AccountDraft {
				slot_id: Some(slot_id.to_owned()),
				account_id: existing.0,
				label: existing.1,
				network_bypass,
			})
			.map_err(|error| error.to_string())?;
		Ok(
			serde_json::json!({"account_id":slot_id,"proxy_mode":format!("{mode:?}").to_lowercase(),"applies_on":"next_start"}),
		)
	}
}

pub struct McpRuntime {
	pub bridge: Arc<McpBridge>,
	pub accounts: Arc<DesktopAccountControl>,
	server: Option<RunningMcpServer>,
	pub startup_error: Option<String>,
	ui_rx: mpsc::UnboundedReceiver<UiAction>,
	last_revision: u64,
	last_selected: Option<Id>,
	last_draft_len: usize,
	last_gateway: bool,
	last_profile_sig: (u64, bool, bool, bool),
	last_invite_sig: (String, bool, bool, usize, bool),
	snapshot_seeded: bool,
}

impl McpRuntime {
	pub fn start(handle: &tokio::runtime::Handle, ctx: egui::Context, demo: bool) -> Self {
		let (db_path, discovery_path, catalog_override) = resolve_paths(demo);
		let crm = KingMapsCrmStore::new(db_path.clone()).unwrap_or_else(|_| {
			let fallback = std::env::temp_dir().join("serein_kingmaps_fallback.sqlite3");
			KingMapsCrmStore::new(fallback).expect("fallback CRM sqlite")
		});
		let catalog = KingMapsCatalog::load_or_builtin(catalog_override.as_deref());
		let account_root = if demo {
			std::env::temp_dir().join("serein-kingmaps-demo")
		} else {
			local_store::data_dir().unwrap_or_else(|_| std::env::temp_dir().join("serein-kingmaps"))
		};
		let accounts = match AccountManager::load_from(account_root) {
			Ok(manager) => Arc::new(DesktopAccountControl {
				inner: Mutex::new(manager),
			}),
			Err(_) => Arc::new(DesktopAccountControl {
				inner: Mutex::new(
					AccountManager::load_from(
						std::env::temp_dir().join("serein-kingmaps-accounts"),
					)
					.expect("account fallback"),
				),
			}),
		};

		let (ui_tx, ui_rx) = mpsc::unbounded_channel();
		let wake_ctx = ctx.clone();
		let wake = Arc::new(move || wake_ctx.request_repaint());

		let bridge = Arc::new(McpBridge::new(
			crm,
			Some(db_path),
			catalog,
			ui_tx,
			Some(wake),
		));
		bridge.set_account_control(accounts.clone());

		let port = std::env::var("SEREIN_MCP_PORT")
			.ok()
			.and_then(|v| v.parse::<u16>().ok())
			.unwrap_or(DEFAULT_MCP_PORT);
		let token = std::env::var("SEREIN_MCP_TOKEN")
			.ok()
			.filter(|t| !t.trim().is_empty())
			.unwrap_or_else(generate_token);

		let (server, startup_error) = match handle.block_on(start_server(
			Arc::clone(&bridge),
			port,
			token,
			discovery_path,
		)) {
			Ok(running) => (Some(running), None),
			Err(err) => (None, Some(err.to_string())),
		};

		Self {
			bridge,
			accounts,
			server,
			startup_error,
			ui_rx,
			last_revision: 0,
			last_selected: None,
			last_draft_len: 0,
			last_gateway: false,
			last_profile_sig: (0, false, false, false),
			last_invite_sig: (String::new(), false, false, 0, false),
			snapshot_seeded: false,
		}
	}

	pub fn account_workers(&self) -> Vec<AccountWorker> {
		self.accounts.workers()
	}

	pub fn add_account(
		&self,
		label: String,
		network_bypass: model::NetworkBypass,
	) -> Result<String, String> {
		self.accounts
			.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.upsert(AccountDraft {
				slot_id: None,
				account_id: None,
				label: Some(label),
				network_bypass,
			})
			.map_err(|error| error.to_string())
	}

	pub fn show_account(&self, slot_id: &str) -> Result<(), String> {
		self.accounts
			.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.show(slot_id)
			.map_err(|error| error.to_string())
	}

	pub fn remove_account(&self, slot_id: &str) -> Result<(), String> {
		self.accounts
			.inner
			.lock()
			.map_err(|_| "account supervisor is busy".to_owned())?
			.remove(slot_id)
			.map_err(|error| error.to_string())
	}

	pub fn server_info(&self) -> Option<&McpServerInfo> {
		self.server.as_ref().map(|s| &s.info)
	}

	pub fn sync_snapshot(&mut self, state: &State) {
		if let (Ok(slot_id), Some(user)) = (std::env::var("SEREIN_ACCOUNT_SLOT"), &state.user) {
			let mut manager = self
				.accounts
				.inner
				.lock()
				.unwrap_or_else(std::sync::PoisonError::into_inner);
			let update = manager
				.list()
				.iter()
				.find(|account| account.id() == slot_id)
				.filter(|account| account.account_id() != Some(user.id.to_string().as_str()))
				.map(|account| AccountDraft {
					slot_id: Some(slot_id.clone()),
					account_id: Some(user.id.to_string()),
					label: account.label().map(str::to_owned),
					network_bypass: account.network_bypass().clone(),
				});
			if let Some(update) = update {
				let _ = manager.upsert(update);
			}
		}
		let draft_len = state
			.selected
			.and_then(|id| state.drafts.get(&id))
			.map_or(0, String::len);
		let profile_sig = (
			state.own_profile.request,
			state.own_profile.loading,
			state.own_profile.saving,
			state.own_profile.data.is_some(),
		);
		let invite_sig = (
			state.invite_join.code.clone(),
			state.invite_join.pending,
			state.invite_challenge().is_some(),
			state.guilds.len()
				+ state.invites.len() * 1000
				+ state.invites.values().filter(|(_, v)| v.is_some()).count() * 100_000,
			state.invite_join.result.is_some(),
		);
		if self.snapshot_seeded
			&& state.revision == self.last_revision
			&& state.selected == self.last_selected
			&& draft_len == self.last_draft_len
			&& state.gateway_connected == self.last_gateway
			&& profile_sig == self.last_profile_sig
			&& invite_sig == self.last_invite_sig
		{
			return;
		}
		self.snapshot_seeded = true;
		self.last_revision = state.revision;
		self.last_selected = state.selected;
		self.last_draft_len = draft_len;
		self.last_gateway = state.gateway_connected;
		self.last_profile_sig = profile_sig;
		self.last_invite_sig = invite_sig;

		let selected_channel = state.selected.and_then(|id| state.channel(id));
		let selected_guild_id = selected_channel.and_then(|c| c.guild);
		let selected_guild_name = selected_guild_id
			.and_then(|gid| state.guild(gid))
			.map(|g| g.name.clone());

		let guilds: Vec<SnapshotGuild> = state
			.guilds
			.iter()
			.map(|g| SnapshotGuild {
				id: g.id.to_string(),
				name: g.name.clone(),
				channel_count: state
					.channels
					.iter()
					.filter(|c| c.guild == Some(g.id))
					.count(),
			})
			.collect();

		let channels: Vec<SnapshotChannel> = state
			.channels
			.iter()
			.map(|c| SnapshotChannel {
				id: c.id.to_string(),
				guild_id: c.guild.map(|g| g.to_string()),
				parent_id: c.parent_id.map(|p| p.to_string()),
				name: if c.name.is_empty() && !c.recipients.is_empty() {
					c.recipients
						.iter()
						.map(|u| u.name.as_str())
						.collect::<Vec<_>>()
						.join(", ")
				} else {
					c.name.clone()
				},
				kind: c.kind,
				kind_label: discord_channel_kind_label(c.kind).to_owned(),
				position: c.position,
				last_message_id: c.last_message.map(|m| m.to_string()),
				message_count: c.message_count,
				slowmode_seconds: c.slowmode,
				recipients: c
					.recipients
					.iter()
					.map(|u| SnapshotUser {
						id: u.id.to_string(),
						name: u.name.clone(),
						is_bot: u.webhook || u.kind != model::AccountKind::Human,
					})
					.collect(),
			})
			.collect();

		let mut ram_messages: BTreeMap<String, Vec<SnapshotMessage>> = BTreeMap::new();
		if let Some(ch_id) = state.selected {
			let guild_id = selected_guild_id.map(|g| g.to_string());
			let list: Vec<SnapshotMessage> = state
				.timeline
				.iter()
				.map(|m| SnapshotMessage {
					id: m.id.to_string(),
					channel_id: m.channel.to_string(),
					guild_id: guild_id.clone(),
					author_id: m.author.id.to_string(),
					author_name: m
						.author_nick
						.clone()
						.unwrap_or_else(|| m.author.name.clone()),
					is_bot: m.author.webhook || m.author.kind != model::AccountKind::Human,
					content: m.content.clone(),
					edited: m.edited,
					reply_to: m.reply_to.map(|r| r.to_string()),
				})
				.collect();
			if !list.is_empty() {
				ram_messages.insert(ch_id.to_string(), list);
			}
		}

		let own_profile = OwnProfileSnapshot {
			loaded: state.own_profile.data.is_some(),
			loading: state.own_profile.loading,
			saving: state.own_profile.saving,
			global_name: state
				.own_profile
				.data
				.as_ref()
				.and_then(|d| d.global_name.clone()),
			bio: state.own_profile.data.as_ref().map(|d| d.bio.clone()),
			pronouns: state.own_profile.data.as_ref().map(|d| d.pronouns.clone()),
			accent_color: state
				.own_profile
				.data
				.as_ref()
				.and_then(|d| d.accent_color)
				.map(|c| format!("#{c:06X}")),
			has_avatar: state
				.own_profile
				.data
				.as_ref()
				.map(|d| d.user.avatar.is_some())
				.unwrap_or_else(|| state.user.as_ref().is_some_and(|u| u.avatar.is_some())),
			error: state.own_profile.error.map(str::to_owned),
		};

		let invite_debug = if !state.invite_join.code.is_empty() {
			match &state.invite_join.result {
				Some(Ok(_)) => format!("joined:{}", state.invite_join.code),
				Some(Err(f)) => format!("join_err:{}:{}", state.invite_join.code, f.label()),
				None if state.invite_challenge().is_some() => {
					format!("captcha_required:{}", state.invite_join.code)
				}
				None if state.invite_join.pending => {
					format!("joining:{}", state.invite_join.code)
				}
				None => state.status.to_owned(),
			}
		} else if let Some((code, (_, val))) = state.invites.iter().next_back() {
			match val {
				None => format!("preview_loading:{code}"),
				Some(Ok(_)) => format!("preview_ok:{code}"),
				Some(Err(f)) => format!("preview_err:{code}:{}", f.label()),
			}
		} else {
			state.status.to_owned()
		};
		let invite_join = InviteJoinSnapshot {
			code: (!state.invite_join.code.is_empty()).then(|| state.invite_join.code.clone()),
			pending: state.invite_join.pending,
			captcha_required: state.invite_challenge().is_some(),
			status: invite_debug,
		};

		let directory = selected_guild_id.and_then(|guild| {
			let roles = state
				.guild_roles(guild)?
				.iter()
				.take(model::permissions::MAX_ROLES)
				.map(|role| LoadedRole {
					id: role.id.to_string(),
					name: role.name.chars().take(128).collect(),
					position: role.position,
				})
				.collect();
			let members = state
				.members
				.as_ref()
				.filter(|list| list.guild == Some(guild) && Some(list.channel) == state.selected)
				.map(|list| {
					list.slots
						.iter()
						.take(200)
						.flatten()
						.filter_map(|slot| {
							let model::MemberSlot::Person(member) = slot else {
								return None;
							};
							let user = SnapshotUser {
								id: member.user.id.to_string(),
								name: member.user.name.chars().take(128).collect(),
								is_bot: member.user.webhook
									|| member.user.kind != model::AccountKind::Human,
							};
							let ids = member
								.roles
								.iter()
								.take(model::permissions::MAX_MEMBER_ROLES)
								.map(|role| role.0)
								.collect();
							Some((user, ids))
						})
						.collect()
				});
			Some(Arc::new(RoleDirectory { roles, members }))
		});
		let snapshot = DiscordSnapshot {
			directory,
			account_slot: std::env::var("SEREIN_ACCOUNT_SLOT").ok(),
			account_id: state.user.as_ref().map(|u| u.id.to_string()),
			account_name: state.user.as_ref().map(|u| u.name.clone()),
			gateway_connected: state.gateway_connected,
			demo_mode: state.demo,
			selected_guild_id: selected_guild_id.map(|g| g.to_string()),
			selected_guild_name,
			selected_channel_id: state.selected.map(|c| c.to_string()),
			selected_channel_name: selected_channel.map(|c| c.name.clone()),
			active_composer_draft: state.selected.and_then(|id| state.drafts.get(&id).cloned()),
			own_profile,
			invite_join,
			guilds,
			channels,
			ram_messages,
		};

		self.bridge.update_snapshot(snapshot);
	}

	pub fn drain_actions(&mut self) -> Vec<UiAction> {
		let mut actions = Vec::new();
		while let Ok(action) = self.ui_rx.try_recv() {
			actions.push(action);
		}
		actions
	}
}

fn resolve_paths(demo: bool) -> (PathBuf, Option<PathBuf>, Option<PathBuf>) {
	if demo {
		let base = std::env::temp_dir().join("serein-kingmaps-demo");
		let _ = std::fs::create_dir_all(&base);
		return (
			base.join("demo_kingmaps.sqlite3"),
			Some(base.join("mcp-runtime.json")),
			None,
		);
	}

	let db_path = std::env::var_os("SEREIN_KINGMAPS_DB")
		.filter(|path| !path.is_empty())
		.map(PathBuf::from)
		.unwrap_or_else(|| {
			local_store::LocalStore::default_db_path()
				.unwrap_or_else(|_| std::env::temp_dir().join("serein_kingmaps.sqlite3"))
		});
	let data_root = local_store::data_dir().ok();
	let discovery = std::env::var("SEREIN_MCP_DISCOVERY")
		.ok()
		.filter(|s| !s.trim().is_empty())
		.map(PathBuf::from)
		.or_else(|| data_root.as_ref().map(|d| d.join("mcp-runtime.json")));
	let catalog_override = data_root.map(|d| d.join("kingmaps_catalog.json"));
	(db_path, discovery, catalog_override)
}
