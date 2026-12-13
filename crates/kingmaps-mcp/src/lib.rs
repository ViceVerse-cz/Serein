//! Embedded Discord MCP Server & KingMaps.net Sales / Lead-Finder Engine for Serein.
pub mod account_router;
pub mod bridge;
pub mod catalog;
pub mod crm;
pub mod protocol;
pub mod remote;
pub mod scanner;
pub mod server;

pub use bridge::{
	CachedMessageHit, DiscordSnapshot, InviteJoinSnapshot, McpBridge, OwnProfileSnapshot,
	ProfileUpdateRequest, SnapshotChannel, SnapshotGuild, SnapshotMessage, SnapshotUser, UiAction,
	discord_channel_kind_label,
};
pub use catalog::{KingMapsCatalog, KingMapsProduct, ProductKind, ProductMatch, PromoInfo};
pub use crm::{
	CooldownStatus, CrmError, DEFAULT_CHANNEL_COOLDOWN_SECS, DraftReply, DraftStatus,
	KingMapsCrmStore, Lead, LeadStatus, StageDraftInput, UpsertLeadInput, ensure_crm_schema,
};
pub use protocol::{JsonRpcError, JsonRpcRequest, JsonRpcResponse, handle_jsonrpc};
pub use scanner::{LeadCandidate, ScanOptions, ScannableMessage, evaluate_message, scan_messages};
pub use server::{
	DEFAULT_MCP_PORT, McpServerInfo, RunningMcpServer, RuntimeDiscovery, generate_token,
	start_server,
};

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;
	use std::path::PathBuf;
	use std::sync::Arc;
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	use tokio::net::TcpStream;
	use tokio::sync::mpsc;

	fn temp_db(label: &str) -> PathBuf {
		let mut p = std::env::temp_dir();
		p.push(format!(
			"serein_mcp_int_{label}_{}.sqlite3",
			&generate_token()[..12]
		));
		p
	}

	fn make_test_bridge(db_path: PathBuf) -> (Arc<McpBridge>, mpsc::UnboundedReceiver<UiAction>) {
		let crm = KingMapsCrmStore::new(db_path.clone()).unwrap();
		let (tx, rx) = mpsc::unbounded_channel();
		let bridge = Arc::new(McpBridge::new(
			crm,
			Some(db_path),
			KingMapsCatalog::builtin(),
			tx,
			None,
		));

		let mut snap = DiscordSnapshot {
			account_slot: Some("local".into()),
			account_id: Some("1".into()),
			account_name: Some("KingMapsRep".into()),
			gateway_connected: true,
			demo_mode: true,
			selected_guild_id: Some("100".into()),
			selected_guild_name: Some("FiveM Server Owners Hub".into()),
			selected_channel_id: Some("200".into()),
			selected_channel_name: Some("mlo-requests".into()),
			active_composer_draft: None,
			own_profile: OwnProfileSnapshot::default(),
			invite_join: InviteJoinSnapshot::default(),
			directory: Some(Arc::new(bridge::RoleDirectory {
				roles: vec![bridge::LoadedRole {
					id: "123".into(),
					name: "Staff".into(),
					position: 1,
				}],
				members: Some(vec![
					(
						SnapshotUser {
							id: "555".into(),
							..Default::default()
						},
						vec![123],
					),
					(
						SnapshotUser {
							id: "556".into(),
							..Default::default()
						},
						vec![1234],
					),
				]),
			})),
			guilds: vec![SnapshotGuild {
				id: "100".into(),
				name: "FiveM Server Owners Hub".into(),
				channel_count: 2,
			}],
			channels: vec![
				SnapshotChannel {
					id: "200".into(),
					guild_id: Some("100".into()),
					parent_id: None,
					name: "mlo-requests".into(),
					kind: 0,
					kind_label: "text".into(),
					position: 0,
					last_message_id: Some("9001".into()),
					message_count: None,
					slowmode_seconds: 0,
					recipients: vec![],
				},
				SnapshotChannel {
					id: "201".into(),
					guild_id: Some("100".into()),
					parent_id: None,
					name: "map-help-forum".into(),
					kind: 15,
					kind_label: "forum".into(),
					position: 1,
					last_message_id: None,
					message_count: Some(12),
					slowmode_seconds: 0,
					recipients: vec![],
				},
			],
			ram_messages: Default::default(),
		};
		snap.ram_messages.insert(
			"200".into(),
			vec![SnapshotMessage {
				id: "9001".into(),
				channel_id: "200".into(),
				guild_id: Some("100".into()),
				author_id: "555".into(),
				author_name: "RPFounder".into(),
				is_bot: false,
				content: "Anyone recommend a high FPS Pillbox Hospital and Le Miroir restaurant MLO for our FiveM QBCore server?".into(),
				edited: false,
				reply_to: None,
			}],
		);
		bridge.update_snapshot(snap);
		(bridge, rx)
	}

	#[test]
	fn mcp_jsonrpc_end_to_end_lead_scan_upsert_and_safe_draft_staging() {
		let db = temp_db("rpc");
		let (bridge, mut rx) = make_test_bridge(db.clone());

		// 1. initialize
		let init = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 1,
				"method": "initialize",
				"params": { "protocolVersion": "2025-03-26" }
			})
			.to_string(),
		)
		.unwrap();
		assert!(init.error.is_none());
		assert_eq!(
			init.result.unwrap()["serverInfo"]["name"],
			"serein-kingmaps-mcp"
		);

		// 2. scan_for_leads with auto_save
		let scan = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 2,
				"method": "tools/call",
				"params": {
					"name": "scan_for_leads",
					"arguments": { "auto_save": true, "min_score": 40 }
				}
			})
			.to_string(),
		)
		.unwrap();
		let scan_res = scan.result.unwrap();
		assert_eq!(scan_res["isError"], false);
		assert_eq!(scan_res["structuredContent"]["matches_found"], 1);
		let lead_id = scan_res["structuredContent"]["auto_saved_lead_ids"][0]
			.as_i64()
			.unwrap();

		// 3. list_leads sees persisted lead
		let leads = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 3,
				"method": "tools/call",
				"params": { "name": "list_leads", "arguments": { "status": "new" } }
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(leads["structuredContent"]["count"], 1);

		// 4. stage_draft_reply in composer mode queues UiAction and never auto-sends
		let stage = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 4,
				"method": "tools/call",
				"params": {
					"name": "stage_draft_reply",
					"arguments": {
						"channel_id": "200",
						"lead_id": lead_id,
						"content": "Hey RPFounder! Check out KingMaps Pillbox Hospital (https://kingmaps.net/products/7727432)!",
						"mode": "composer"
					}
				}
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(stage["isError"], false);
		assert_eq!(stage["structuredContent"]["sent_automatically"], false);
		assert_eq!(
			stage["structuredContent"]["requires_human_confirmation"],
			true
		);

		// Verify UI received LoadDraftIntoComposer (never an auto-send)
		let mut saw_load = false;
		while let Ok(action) = rx.try_recv() {
			if matches!(action, UiAction::LoadDraftIntoComposer { ref channel_id, .. } if channel_id == "200")
			{
				saw_load = true;
			}
		}
		assert!(saw_load);

		// 5. Immediate second stage_draft_reply in same channel hits cooldown guardrail
		let blocked = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 5,
				"method": "tools/call",
				"params": {
					"name": "stage_draft_reply",
					"arguments": {
						"channel_id": "200",
						"content": "Double post attempt"
					}
				}
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(blocked["isError"], true);
		assert_eq!(
			blocked["structuredContent"]["details"]["code"],
			"cooldown_active"
		);

		let _ = std::fs::remove_file(db);
	}

	#[tokio::test]
	async fn send_message_emits_ui_action_and_validates_input() {
		let db = temp_db("sendmsg");
		let (bridge, mut rx) = make_test_bridge(db.clone());

		// Happy path queues SendMessage through the bridge with exact payload.
		let response = crate::handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 1,
				"method": "tools/call",
				"params": {
					"name": "send_message",
					"arguments": { "channel_id": "201", "content": "Hello from Serein MCP!" }
				}
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(response["isError"], false);
		let action = rx.try_recv().unwrap();
		assert_eq!(
			action,
			UiAction::SendMessage {
				channel_id: "201".into(),
				content: "Hello from Serein MCP!".into(),
			}
		);

		// Empty content is a tool error, not an action.
		let empty = crate::handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 2,
				"method": "tools/call",
				"params": { "name": "send_message", "arguments": { "content": "   " } }
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(empty["isError"], true);
		assert!(rx.try_recv().is_err());

		// Offline gateway blocks sends before any action is queued.
		bridge.update_snapshot(DiscordSnapshot::default());
		let offline = crate::handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 3,
				"method": "tools/call",
				"params": {
					"name": "send_message",
					"arguments": { "channel_id": "201", "content": "hi" }
				}
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(offline["isError"], true);
		assert!(rx.try_recv().is_err());

		let _ = std::fs::remove_file(db);
	}

	#[test]
	fn unknown_account_never_falls_back_to_the_active_sender() {
		let db = temp_db("unknown_account");
		let (bridge, mut rx) = make_test_bridge(db.clone());
		let result = bridge.call_account_tool(
			"missing-slot",
			"send_message",
			&json!({"channel_id":"201","content":"wrong account?"}),
		);
		assert!(result["error"].as_str().is_some());
		assert!(rx.try_recv().is_err());
		let managed = handle_jsonrpc(
			&bridge,
			&json!({"jsonrpc":"2.0","id":9,"method":"tools/call","params":{
				"name":"start_account","arguments":{"account_id":"missing-slot"}
			}})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(managed["isError"], true);
		assert!(
			managed["structuredContent"]["error"]
				.as_str()
				.unwrap()
				.contains("supervisor")
		);
		let _ = std::fs::remove_file(db);
	}

	#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
	async fn remote_forwarding_preserves_the_exact_account_action() {
		let db = temp_db("remote_forward");
		let (bridge, mut rx) = make_test_bridge(db.clone());
		let token = generate_token();
		let mut server = start_server(bridge, 0, token.clone(), None).await.unwrap();
		let discovery = temp_db("remote_discovery");
		std::fs::write(
			&discovery,
			serde_json::to_vec(&crate::RuntimeDiscovery {
				url: format!("http://{}/mcp", server.info.addr),
				sse_url: format!("http://{}/sse", server.info.addr),
				host: "127.0.0.1".into(),
				port: server.info.addr.port(),
				token,
				pid: std::process::id(),
			})
			.unwrap(),
		)
		.unwrap();
		let endpoint = crate::remote::AccountEndpoint::from_discovery(&discovery).unwrap();
		let response = endpoint
			.call(
				&json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{
					"name":"send_message","arguments":{"channel_id":"201","content":"routed once"}
				}}),
			)
			.unwrap();
		assert_eq!(response["result"]["isError"], false);
		assert_eq!(
			rx.try_recv().unwrap(),
			UiAction::SendMessage {
				channel_id: "201".into(),
				content: "routed once".into()
			}
		);
		server.shutdown();
		let _ = std::fs::remove_file(db);
		let _ = std::fs::remove_file(discovery);
	}

	#[tokio::test]
	async fn http_mcp_server_enforces_auth_and_serves_tools() {
		let db = temp_db("http");
		let (bridge, _rx) = make_test_bridge(db.clone());
		let token = generate_token();
		let mut server = start_server(bridge, 0, token.clone(), None).await.unwrap();
		let addr = server.info.addr;

		// 1. Unauthenticated POST /mcp must return 401
		let mut s = TcpStream::connect(addr).await.unwrap();
		let req = "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{}";
		s.write_all(req.as_bytes()).await.unwrap();
		let mut out = String::new();
		s.read_to_string(&mut out).await.unwrap();
		assert!(out.starts_with("HTTP/1.1 401 Unauthorized"));

		// 2. Authenticated tools/list must return 200 with all tools
		let body = json!({
			"jsonrpc": "2.0",
			"id": 9,
			"method": "tools/list",
			"params": {}
		})
		.to_string();
		let mut s2 = TcpStream::connect(addr).await.unwrap();
		let req2 = format!(
			"POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
			body.len()
		);
		s2.write_all(req2.as_bytes()).await.unwrap();
		let mut out2 = String::new();
		s2.read_to_string(&mut out2).await.unwrap();
		assert!(out2.starts_with("HTTP/1.1 200 OK"));
		assert!(out2.contains("scan_for_leads"));
		assert!(out2.contains("stage_draft_reply"));
		assert!(out2.contains("get_kingmaps_catalog"));

		server.shutdown();
		let _ = std::fs::remove_file(db);
	}

	#[test]
	fn searches_serein_sqlite_messages_and_exposes_mcp_resources_and_navigation() {
		let db = temp_db("sqlite_search");
		// Seed a real Serein-compatible `messages` table before starting McpBridge.
		{
			let conn = rusqlite::Connection::open(&db).unwrap();
			conn.execute_batch(
				"CREATE TABLE messages(
					account TEXT NOT NULL,
					channel TEXT NOT NULL,
					id TEXT NOT NULL,
					author TEXT NOT NULL,
					name TEXT NOT NULL,
					content TEXT NOT NULL,
					edited INTEGER NOT NULL,
					reply TEXT,
					unsupported INTEGER NOT NULL DEFAULT 0,
					webhook INTEGER NOT NULL DEFAULT 0,
					account_kind INTEGER NOT NULL DEFAULT 0,
					PRIMARY KEY(account,channel,id)
				);
				INSERT INTO messages(account,channel,id,author,name,content,edited,reply,unsupported,webhook,account_kind)
				VALUES ('1','201','8800','777','ServerFounder','WTB a custom Burgershot and Fleeca Bank MLO for our FiveM ESX city',0,NULL,0,0,0);",
			)
			.unwrap();
		}

		let (bridge, mut rx) = make_test_bridge(db.clone());

		// 1. search_cached_messages finds the SQLite-only message in forum channel 201
		let search = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 10,
				"method": "tools/call",
				"params": {
					"name": "search_cached_messages",
					"arguments": { "query": "Burgershot" }
				}
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(search["structuredContent"]["count"], 1);
		assert_eq!(
			search["structuredContent"]["hits"][0]["author_name"],
			"ServerFounder"
		);

		// 2. list_threads_and_forums returns forum channel 201
		let forums = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 11,
				"method": "tools/call",
				"params": { "name": "list_threads_and_forums", "arguments": {} }
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		assert_eq!(forums["structuredContent"]["count"], 1);
		let lookup = |args: serde_json::Value| {
			handle_jsonrpc(
				&bridge,
				&json!({
					"jsonrpc":"2.0", "id":12, "method":"tools/call",
					"params":{"name":"list_roles","arguments":args}
				})
				.to_string(),
			)
			.unwrap()
			.result
			.unwrap()
		};
		assert_eq!(lookup(json!({"guild_id":"101"}))["isError"], true);
		let roles = lookup(json!({"guild_id":"100"}));
		let id = &roles["structuredContent"]["roles"][0]["id"];
		let result = lookup(json!({"guild_id":"100","role_id":id}));
		let data = &result["structuredContent"];
		assert_eq!(data["partial"], true);
		assert_eq!(data["count"], 1);
		assert_eq!(data["members"][0]["id"], "555");
		assert_eq!(
			forums["structuredContent"]["threads_and_forums"][0]["id"],
			"201"
		);

		// 3. focus_channel and open_dm_view emit UiActions
		let _ = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 12,
				"method": "tools/call",
				"params": {
					"name": "focus_channel",
					"arguments": { "channel_id": "201", "message_id": "8800" }
				}
			})
			.to_string(),
		);
		let _ = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 13,
				"method": "tools/call",
				"params": {
					"name": "open_dm_view",
					"arguments": { "user_id": "777" }
				}
			})
			.to_string(),
		);
		assert_eq!(
			rx.try_recv().unwrap(),
			UiAction::FocusChannel {
				channel_id: "201".into(),
				message_id: Some("8800".into()),
			}
		);
		assert_eq!(
			rx.try_recv().unwrap(),
			UiAction::OpenDmView {
				user_id: "777".into(),
			}
		);

		// 4. resources/read kingmaps://catalog returns JSON with active Christmas sale
		let res = handle_jsonrpc(
			&bridge,
			&json!({
				"jsonrpc": "2.0",
				"id": 14,
				"method": "resources/read",
				"params": { "uri": "kingmaps://catalog" }
			})
			.to_string(),
		)
		.unwrap()
		.result
		.unwrap();
		let text = res["contents"][0]["text"].as_str().unwrap();
		assert!(text.contains("2027-01-06"));
		assert!(text.contains("7872522"));

		let _ = std::fs::remove_file(db);
	}
}
