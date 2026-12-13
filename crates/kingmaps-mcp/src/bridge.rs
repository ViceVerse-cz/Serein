//! Thread-safe live state bridge between Serein's egui thread and the async MCP runtime,
//! plus bounded read-only queries against Serein's local SQLite message cache.
use crate::catalog::KingMapsCatalog;
use crate::crm::KingMapsCrmStore;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SnapshotGuild {
	pub id: String,
	pub name: String,
	pub channel_count: usize,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SnapshotChannel {
	pub id: String,
	pub guild_id: Option<String>,
	pub parent_id: Option<String>,
	pub name: String,
	pub kind: u8,
	pub kind_label: String,
	pub position: i32,
	pub last_message_id: Option<String>,
	pub message_count: Option<u32>,
	pub slowmode_seconds: u16,
	pub recipients: Vec<SnapshotUser>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SnapshotUser {
	pub id: String,
	pub name: String,
	pub is_bot: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SnapshotMessage {
	pub id: String,
	pub channel_id: String,
	pub guild_id: Option<String>,
	pub author_id: String,
	pub author_name: String,
	pub is_bot: bool,
	pub content: String,
	pub edited: bool,
	pub reply_to: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OwnProfileSnapshot {
	pub loaded: bool,
	pub loading: bool,
	pub saving: bool,
	pub global_name: Option<String>,
	pub bio: Option<String>,
	pub pronouns: Option<String>,
	pub accent_color: Option<String>,
	pub has_avatar: bool,
	pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileUpdateRequest {
	pub global_name: Option<String>,
	pub bio: Option<String>,
	pub pronouns: Option<String>,
	pub accent_color: Option<u32>,
	pub avatar_data_uri: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InviteJoinSnapshot {
	pub code: Option<String>,
	pub pending: bool,
	pub captcha_required: bool,
	pub status: String,
}

#[derive(Debug, Serialize)]
pub struct LoadedRole {
	pub id: String,
	pub name: String,
	pub position: i32,
}

#[derive(Debug, Default)]
pub struct RoleDirectory {
	pub roles: Vec<LoadedRole>,
	pub members: Option<Vec<(SnapshotUser, Vec<u64>)>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DiscordSnapshot {
	#[serde(skip)]
	pub directory: Option<Arc<RoleDirectory>>,
	/// Stable local supervisor slot. Discord's user ID alone cannot address a signed-out worker.
	#[serde(default)]
	pub account_slot: Option<String>,
	pub account_id: Option<String>,
	pub account_name: Option<String>,
	pub gateway_connected: bool,
	pub demo_mode: bool,
	pub selected_guild_id: Option<String>,
	pub selected_guild_name: Option<String>,
	pub selected_channel_id: Option<String>,
	pub selected_channel_name: Option<String>,
	pub active_composer_draft: Option<String>,
	#[serde(default)]
	pub own_profile: OwnProfileSnapshot,
	#[serde(default)]
	pub invite_join: InviteJoinSnapshot,
	pub guilds: Vec<SnapshotGuild>,
	pub channels: Vec<SnapshotChannel>,
	/// Cached messages currently resident in Serein RAM keyed by channel_id.
	pub ram_messages: BTreeMap<String, Vec<SnapshotMessage>>,
}

impl DiscordSnapshot {
	pub fn channel_by_id(&self, channel_id: &str) -> Option<&SnapshotChannel> {
		self.channels.iter().find(|c| c.id == channel_id)
	}

	pub fn guild_name(&self, guild_id: &str) -> Option<&str> {
		self.guilds
			.iter()
			.find(|g| g.id == guild_id)
			.map(|g| g.name.as_str())
	}
}

/// UI commands sent from MCP tool handlers back to Serein's main egui loop.
/// `SendMessage` goes through Serein's native composer path (the same queue used
/// when the user presses Enter), so rate limits and status stay in one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UiAction {
	FocusChannel {
		channel_id: String,
		message_id: Option<String>,
	},
	OpenDmView {
		user_id: String,
	},
	LoadDraftIntoComposer {
		channel_id: String,
		content: String,
		focus_channel: bool,
	},
	SendMessage {
		channel_id: String,
		content: String,
	},
	UpdateOwnProfile(ProfileUpdateRequest),
	JoinInvite {
		code: String,
	},
	RefreshSalesPanel,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CachedMessageHit {
	pub message_id: String,
	pub channel_id: String,
	pub channel_name: Option<String>,
	pub guild_id: Option<String>,
	pub guild_name: Option<String>,
	pub author_id: String,
	pub author_name: String,
	pub is_bot: bool,
	pub content: String,
	pub edited: bool,
	pub reply_to: Option<String>,
}

#[derive(Clone, Debug)]
pub struct AccountWorker {
	pub slot_id: String,
	pub discord_id: Option<String>,
	pub label: Option<String>,
	pub running: bool,
	pub proxy_mode: String,
	pub discovery_path: PathBuf,
}

/// Desktop-owned process control, kept behind a thread-safe interface for MCP calls.
pub trait AccountControl: Send + Sync {
	fn workers(&self) -> Vec<AccountWorker>;
	fn add(&self, args: &Value) -> Result<Value, String>;
	fn start(&self, slot_id: &str) -> Result<Value, String>;
	fn stop(&self, slot_id: &str) -> Result<Value, String>;
	fn show(&self, slot_id: &str) -> Result<Value, String>;
	fn remove(&self, slot_id: &str) -> Result<Value, String>;
	fn set_proxy(&self, args: &Value) -> Result<Value, String>;
}

pub struct McpBridge {
	snapshot: RwLock<DiscordSnapshot>,
	accounts: RwLock<Option<Arc<dyn AccountControl>>>,
	catalog: RwLock<KingMapsCatalog>,
	crm: KingMapsCrmStore,
	sqlite_path: Option<PathBuf>,
	ui_tx: mpsc::UnboundedSender<UiAction>,
	wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl McpBridge {
	pub fn new(
		crm: KingMapsCrmStore,
		sqlite_path: Option<PathBuf>,
		catalog: KingMapsCatalog,
		ui_tx: mpsc::UnboundedSender<UiAction>,
		wake_ui: Option<Arc<dyn Fn() + Send + Sync>>,
	) -> Self {
		Self {
			snapshot: RwLock::new(DiscordSnapshot::default()),
			accounts: RwLock::new(None),
			catalog: RwLock::new(catalog),
			crm,
			sqlite_path,
			ui_tx,
			wake_ui,
		}
	}

	pub fn set_account_control(&self, control: Arc<dyn AccountControl>) {
		if let Ok(mut accounts) = self.accounts.write() {
			*accounts = Some(control);
		}
	}

	fn account_control(&self) -> Option<Arc<dyn AccountControl>> {
		self.accounts
			.read()
			.ok()
			.and_then(|accounts| accounts.clone())
	}

	pub fn has_account_workers(&self) -> bool {
		self.account_control()
			.is_some_and(|accounts| !accounts.workers().is_empty())
	}

	pub fn list_accounts(&self) -> Value {
		let snapshot = self.snapshot();
		let local_slot = std::env::var("SEREIN_ACCOUNT_SLOT").unwrap_or_else(|_| "local".into());
		let mut accounts = vec![json!({
			"account_id":local_slot,
			"discord_id":snapshot.account_id,
			"label":snapshot.account_name,
			"running":snapshot.gateway_connected,
			"proxy_mode":"this_window",
			"local":true
		})];
		if let Some(control) = self.account_control() {
			accounts.extend(control.workers().into_iter().map(|worker| {
				json!({
					"account_id":worker.slot_id,
					"discord_id":worker.discord_id,
					"label":worker.label,
					"running":worker.running,
					"proxy_mode":worker.proxy_mode,
					"local":false
				})
			}));
		}
		json!({"count":accounts.len(),"accounts":accounts})
	}

	pub fn add_account(&self, args: &Value) -> Value {
		match self.account_control() {
			Some(accounts) => accounts
				.add(args)
				.unwrap_or_else(|error| json!({"error":error})),
			None => json!({"error":"account supervisor is unavailable"}),
		}
	}

	pub fn start_account(&self, args: &Value) -> Value {
		let result = args
			.get("account_id")
			.and_then(Value::as_str)
			.ok_or_else(|| "account_id is required".to_owned())
			.and_then(|slot| {
				self.account_control()
					.ok_or_else(|| "account supervisor is unavailable".to_owned())?
					.start(slot)
			});
		match result {
			Ok(value) => value,
			Err(error) => json!({"error": error}),
		}
	}

	pub fn stop_account(&self, args: &Value) -> Value {
		let result = args
			.get("account_id")
			.and_then(Value::as_str)
			.ok_or_else(|| "account_id is required".to_owned())
			.and_then(|slot| {
				self.account_control()
					.ok_or_else(|| "account supervisor is unavailable".to_owned())?
					.stop(slot)
			});
		match result {
			Ok(value) => value,
			Err(error) => json!({"error": error}),
		}
	}

	pub fn show_account(&self, args: &Value) -> Value {
		let result = args
			.get("account_id")
			.and_then(Value::as_str)
			.ok_or_else(|| "account_id is required".to_owned())
			.and_then(|slot| {
				self.account_control()
					.ok_or_else(|| "account supervisor is unavailable".to_owned())?
					.show(slot)
			});
		result.unwrap_or_else(|error| json!({"error":error}))
	}

	pub fn remove_account(&self, args: &Value) -> Value {
		let result = args
			.get("account_id")
			.and_then(Value::as_str)
			.ok_or_else(|| "account_id is required".to_owned())
			.and_then(|slot| {
				self.account_control()
					.ok_or_else(|| "account supervisor is unavailable".to_owned())?
					.remove(slot)
			});
		result.unwrap_or_else(|error| json!({"error":error}))
	}

	pub fn set_account_proxy(&self, args: &Value) -> Value {
		match self.account_control() {
			Some(accounts) => accounts
				.set_proxy(args)
				.unwrap_or_else(|error| json!({"error": error})),
			None => json!({"error": "account supervisor is unavailable"}),
		}
	}

	pub fn call_account_tool(&self, account_id: &str, name: &str, args: &Value) -> Value {
		let snapshot = self.snapshot();
		let local_slot = std::env::var("SEREIN_ACCOUNT_SLOT").unwrap_or_else(|_| "local".into());
		let worker = self.account_control().and_then(|accounts| {
			accounts.workers().into_iter().find(|worker| {
				worker.slot_id == account_id || worker.discord_id.as_deref() == Some(account_id)
			})
		});
		if account_id != local_slot
			&& worker.is_some()
			&& snapshot.account_id.as_deref() == Some(account_id)
		{
			return json!({"error":"Discord user ID exists in multiple slots; use the stable account slot ID"});
		}
		if account_id == local_slot
			|| (snapshot.account_id.as_deref() == Some(account_id) && worker.is_none())
		{
			let mut local_args = args.clone();
			local_args["_serein_local_only"] = json!(true);
			let request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
				"name":name,"arguments":local_args
			}});
			return crate::protocol::handle_jsonrpc(self, &request.to_string())
				.and_then(|response| response.result)
				.unwrap_or_else(|| json!({"error":"local account tool returned no result"}));
		}
		let Some(worker) = worker else {
			return json!({"error":"unknown account_id; refusing active-account fallback"});
		};
		let mut request = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
			"name":name,"arguments":args
		}});
		request["params"]["arguments"] = args.clone();
		request["params"]["arguments"]["_serein_local_only"] = json!(true);
		match crate::remote::AccountEndpoint::from_discovery(&worker.discovery_path)
			.and_then(|endpoint| endpoint.call(&request))
		{
			Ok(response) => response
				.get("result")
				.cloned()
				.unwrap_or_else(|| json!({"error":"account worker rejected the tool"})),
			Err(error) => json!({"error": error, "account_id": worker.slot_id}),
		}
	}

	pub fn call_all_accounts(&self, name: &str, args: &Value) -> Value {
		let mut results = Vec::new();
		let local_slot = std::env::var("SEREIN_ACCOUNT_SLOT").unwrap_or_else(|_| "local".into());
		results.push(
			json!({"account_id":local_slot,"result":self.call_account_tool(&local_slot,name,args)}),
		);
		if let Some(accounts) = self.account_control() {
			for worker in accounts
				.workers()
				.into_iter()
				.filter(|worker| worker.running || worker.discovery_path.exists())
			{
				results.push(json!({"account_id":worker.slot_id.clone(),"result":self.call_account_tool(&worker.slot_id,name,args)}));
			}
		}
		json!({"content":[{"type":"text","text":format!("Aggregated {} account results",results.len())}],"structuredContent":{"accounts":results},"isError":false})
	}

	pub fn unified_inbox(&self, args: &Value) -> Value {
		if args.get("_serein_local_only").and_then(Value::as_bool) != Some(true)
			&& self.has_account_workers()
		{
			return self.call_all_accounts("get_unified_inbox", args);
		}
		let snapshot = self.snapshot();
		let mut router = crate::account_router::AccountRouter::default();
		let slot = std::env::var("SEREIN_ACCOUNT_SLOT").unwrap_or_else(|_| "local".into());
		let limit = args.get("limit").and_then(Value::as_u64).unwrap_or(50) as usize;
		match router
			.upsert_snapshot(slot, snapshot)
			.and_then(|_| router.get_unified_inbox(None, None, None, false, limit))
		{
			Ok(inbox) => {
				json!({"content":[{"type":"text","text":format!("{} cached conversations",inbox.count)}],"structuredContent":inbox,"isError":false})
			}
			Err(error) => {
				json!({"content":[{"type":"text","text":error.to_string()}],"structuredContent":{"error":error.to_string()},"isError":true})
			}
		}
	}

	pub fn update_snapshot(&self, next: DiscordSnapshot) {
		if let Ok(mut guard) = self.snapshot.write() {
			*guard = next;
		}
	}

	pub fn snapshot(&self) -> DiscordSnapshot {
		self.snapshot.read().map(|g| g.clone()).unwrap_or_default()
	}

	pub fn catalog(&self) -> KingMapsCatalog {
		self.catalog
			.read()
			.map(|g| g.clone())
			.unwrap_or_else(|_| KingMapsCatalog::builtin())
	}

	pub fn reload_catalog(&self, path: Option<&Path>) -> KingMapsCatalog {
		let next = KingMapsCatalog::load_or_builtin(path);
		if let Ok(mut guard) = self.catalog.write() {
			*guard = next.clone();
		}
		next
	}

	pub fn crm(&self) -> &KingMapsCrmStore {
		&self.crm
	}

	pub fn send_ui_action(&self, action: UiAction) {
		let _ = self.ui_tx.send(action);
		if let Some(wake) = &self.wake_ui {
			wake();
		}
	}

	/// Fast query over Serein's local SQLite `messages` cache merged with in-RAM snapshot messages.
	pub fn query_cached_messages(
		&self,
		query: Option<&str>,
		channel_id: Option<&str>,
		guild_id: Option<&str>,
		author_query: Option<&str>,
		limit: usize,
	) -> Vec<CachedMessageHit> {
		let limit = limit.clamp(1, 200);
		let snap = self.snapshot();
		let mut by_id: BTreeMap<String, CachedMessageHit> = BTreeMap::new();

		let allowed_channels: Option<Vec<String>> = guild_id.map(|gid| {
			snap.channels
				.iter()
				.filter(|c| c.guild_id.as_deref() == Some(gid))
				.map(|c| c.id.clone())
				.collect()
		});

		let q_lower = query
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(|s| s.to_ascii_lowercase());
		let a_lower = author_query
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(|s| s.to_ascii_lowercase());

		// 1. Query SQLite `messages` table if available.
		if let Some(path) = &self.sqlite_path
			&& path.exists()
			&& let Ok(conn) = Connection::open(path)
		{
			let _ = conn.busy_timeout(std::time::Duration::from_secs(2));
			let has_messages: bool = conn
				.query_row(
					"SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='messages')",
					[],
					|row| row.get(0),
				)
				.unwrap_or(false);
			if has_messages {
				let account = snap.account_id.as_deref();
				let like_q = q_lower.as_deref().map(|q| format!("%{q}%"));
				let like_a = a_lower.as_deref().map(|a| format!("%{a}%"));
				let sql_limit = (limit * 4).min(800) as i64;

				let sql = "SELECT channel, id, author, name, content, edited, reply,
					COALESCE(webhook, 0), COALESCE(account_kind, 0)
					FROM messages
					WHERE (?1 IS NULL OR account = ?1)
						AND (?2 IS NULL OR channel = ?2)
						AND (?3 IS NULL OR lower(content) LIKE ?3)
						AND (?4 IS NULL OR lower(name) LIKE ?4 OR author = ?5)
					ORDER BY length(id) DESC, id DESC
					LIMIT ?6";

				if let Ok(mut stmt) = conn.prepare(sql) {
					let rows = stmt.query_map(
						params![
							account,
							channel_id,
							like_q,
							like_a,
							author_query.unwrap_or(""),
							sql_limit,
						],
						|row| {
							let ch: String = row.get(0)?;
							let id: String = row.get(1)?;
							let author: String = row.get(2)?;
							let name: String = row.get(3)?;
							let content: String = row.get(4)?;
							let edited: i64 = row.get(5)?;
							let reply: Option<String> = row.get(6)?;
							let webhook: i64 = row.get(7)?;
							let kind: i64 = row.get(8)?;
							Ok((
								ch,
								id,
								author,
								name,
								content,
								edited != 0,
								reply,
								webhook != 0 || kind != 0,
							))
						},
					);
					if let Ok(rows) = rows {
						for row in rows.flatten() {
							let (ch, id, author, name, content, edited, reply, is_bot) = row;
							if let Some(allowed) = &allowed_channels
								&& !allowed.iter().any(|c| c == &ch)
							{
								continue;
							}
							let ch_meta = snap.channel_by_id(&ch);
							let ch_guild_id = ch_meta.and_then(|c| c.guild_id.clone());
							let ch_guild_name = ch_guild_id
								.as_deref()
								.and_then(|g| snap.guild_name(g))
								.map(str::to_owned);
							by_id.insert(
								id.clone(),
								CachedMessageHit {
									message_id: id,
									channel_id: ch,
									channel_name: ch_meta.map(|c| c.name.clone()),
									guild_id: ch_guild_id,
									guild_name: ch_guild_name,
									author_id: author,
									author_name: name,
									is_bot,
									content,
									edited,
									reply_to: reply,
								},
							);
						}
					}
				}
			}
		}

		// 2. Overlay fresh in-RAM messages from Serein's active timeline & resident windows.
		for (ch_id, msgs) in &snap.ram_messages {
			if channel_id.is_some_and(|want| want != ch_id) {
				continue;
			}
			if let Some(allowed) = &allowed_channels
				&& !allowed.iter().any(|c| c == ch_id)
			{
				continue;
			}
			let ch_meta = snap.channel_by_id(ch_id);
			let ch_guild_id = ch_meta.and_then(|c| c.guild_id.clone());
			let ch_guild_name = ch_guild_id
				.as_deref()
				.and_then(|g| snap.guild_name(g))
				.map(str::to_owned);

			for m in msgs {
				if let Some(q) = &q_lower
					&& !m.content.to_ascii_lowercase().contains(q)
				{
					continue;
				}
				if let Some(a) = &a_lower
					&& !m.author_name.to_ascii_lowercase().contains(a)
					&& m.author_id != *a
				{
					continue;
				}
				by_id.insert(
					m.id.clone(),
					CachedMessageHit {
						message_id: m.id.clone(),
						channel_id: m.channel_id.clone(),
						channel_name: ch_meta.map(|c| c.name.clone()),
						guild_id: m.guild_id.clone().or_else(|| ch_guild_id.clone()),
						guild_name: ch_guild_name.clone(),
						author_id: m.author_id.clone(),
						author_name: m.author_name.clone(),
						is_bot: m.is_bot,
						content: m.content.clone(),
						edited: m.edited,
						reply_to: m.reply_to.clone(),
					},
				);
			}
		}

		// Sort newest snowflake first.
		let mut results: Vec<CachedMessageHit> = by_id.into_values().collect();
		results.sort_by(|a, b| {
			b.message_id
				.len()
				.cmp(&a.message_id.len())
				.then_with(|| b.message_id.cmp(&a.message_id))
		});
		results.truncate(limit);
		results
	}
}

pub fn discord_channel_kind_label(kind: u8) -> &'static str {
	match kind {
		0 => "text",
		1 => "dm",
		2 => "voice",
		3 => "group_dm",
		4 => "category",
		5 => "announcement",
		10 => "announcement_thread",
		11 => "public_thread",
		12 => "private_thread",
		13 => "stage",
		15 => "forum",
		16 => "media",
		_ => "other",
	}
}
