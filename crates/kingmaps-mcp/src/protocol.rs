//! Model Context Protocol (MCP) JSON-RPC 2.0 dispatcher and typed tool suite.
use crate::bridge::{McpBridge, ProfileUpdateRequest, UiAction};
use crate::catalog::ProductKind;
use crate::crm::{CrmError, DraftStatus, LeadStatus, StageDraftInput, UpsertLeadInput};
use crate::scanner::{ScanOptions, ScannableMessage, scan_messages};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const PROTOCOL_VERSION: &str = "2025-03-26";
pub const SERVER_NAME: &str = "serein-kingmaps-mcp";
pub const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Deserialize)]
pub struct JsonRpcRequest {
	#[serde(default)]
	pub jsonrpc: Option<String>,
	#[serde(default)]
	pub id: Option<Value>,
	pub method: String,
	#[serde(default)]
	pub params: Value,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct JsonRpcResponse {
	pub jsonrpc: &'static str,
	pub id: Value,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub result: Option<Value>,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub error: Option<JsonRpcError>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct JsonRpcError {
	pub code: i64,
	pub message: String,
	#[serde(skip_serializing_if = "Option::is_none")]
	pub data: Option<Value>,
}

impl JsonRpcResponse {
	fn ok(id: Value, result: Value) -> Self {
		Self {
			jsonrpc: "2.0",
			id,
			result: Some(result),
			error: None,
		}
	}

	fn err(id: Value, code: i64, message: impl Into<String>, data: Option<Value>) -> Self {
		Self {
			jsonrpc: "2.0",
			id,
			result: None,
			error: Some(JsonRpcError {
				code,
				message: message.into(),
				data,
			}),
		}
	}
}

/// Handles a single MCP JSON-RPC 2.0 request. Returns `None` for notifications (no `id`).
pub fn handle_jsonrpc(bridge: &McpBridge, raw: &str) -> Option<JsonRpcResponse> {
	let request: JsonRpcRequest = match serde_json::from_str(raw) {
		Ok(req) => req,
		Err(err) => {
			return Some(JsonRpcResponse::err(
				Value::Null,
				-32700,
				format!("Parse error: {err}"),
				None,
			));
		}
	};

	let Some(id) = request.id else {
		// Notifications (e.g. `notifications/initialized`) require no JSON-RPC response.
		return None;
	};

	if request.jsonrpc.as_deref().is_some_and(|v| v != "2.0") {
		return Some(JsonRpcResponse::err(
			id,
			-32600,
			"Invalid Request: jsonrpc must be \"2.0\"",
			None,
		));
	}

	let response = match request.method.as_str() {
		"initialize" => {
			let requested = request
				.params
				.get("protocolVersion")
				.and_then(Value::as_str)
				.unwrap_or(PROTOCOL_VERSION);
			let version = match requested {
				"2024-11-05" | "2025-03-26" => requested,
				_ => PROTOCOL_VERSION,
			};
			JsonRpcResponse::ok(
				id,
				json!({
					"protocolVersion": version,
					"capabilities": {
						"tools": { "listChanged": false },
						"resources": { "subscribe": false, "listChanged": false }
					},
					"serverInfo": {
						"name": SERVER_NAME,
						"version": SERVER_VERSION
					},
					"instructions": "Serein Discord & KingMaps.net Sales MCP server. Multi-account reads are source-labeled; writes require account_id when workers are configured. send_message performs a live send through the named account's native composer path. Unknown or offline accounts never fall back to the active window."
				}),
			)
		}
		"ping" => JsonRpcResponse::ok(id, json!({})),
		"tools/list" => JsonRpcResponse::ok(id, json!({ "tools": tool_definitions() })),
		"tools/call" => handle_tool_call(bridge, id, &request.params),
		"resources/list" => JsonRpcResponse::ok(
			id,
			json!({
				"resources": [
					{
						"uri": "kingmaps://catalog",
						"name": "KingMaps.net Product & Pro Catalog",
						"description": "All KingMaps.net FiveM MLOs, Kingmaps Pro plans, and active promo details",
						"mimeType": "application/json"
					},
					{
						"uri": "kingmaps://leads",
						"name": "KingMaps Leads CRM Inbox",
						"description": "Tracked FiveM server-owner leads stored in Serein's local SQLite CRM",
						"mimeType": "application/json"
					},
					{
						"uri": "kingmaps://drafts",
						"name": "Pending Agent Drafts",
						"description": "Human-in-the-loop staged replies awaiting review in Serein",
						"mimeType": "application/json"
					}
				]
			}),
		),
		"resources/read" => handle_resource_read(bridge, id, &request.params),
		other => JsonRpcResponse::err(id, -32601, format!("Method not found: {other}"), None),
	};

	Some(response)
}

fn handle_resource_read(bridge: &McpBridge, id: Value, params: &Value) -> JsonRpcResponse {
	let Some(uri) = params.get("uri").and_then(Value::as_str) else {
		return JsonRpcResponse::err(id, -32602, "Missing required parameter: uri", None);
	};
	let payload = match uri {
		"kingmaps://catalog" => serde_json::to_string_pretty(&bridge.catalog()),
		"kingmaps://leads" => match bridge.crm().list_leads(None, None, None, 100) {
			Ok(leads) => serde_json::to_string_pretty(&leads),
			Err(e) => {
				return JsonRpcResponse::err(id, -32000, format!("CRM error: {e}"), None);
			}
		},
		"kingmaps://drafts" => match bridge.crm().list_drafts(None, 100) {
			Ok(drafts) => serde_json::to_string_pretty(&drafts),
			Err(e) => {
				return JsonRpcResponse::err(id, -32000, format!("CRM error: {e}"), None);
			}
		},
		_ => {
			return JsonRpcResponse::err(id, -32002, format!("Resource not found: {uri}"), None);
		}
	};

	match payload {
		Ok(text) => JsonRpcResponse::ok(
			id,
			json!({
				"contents": [{
					"uri": uri,
					"mimeType": "application/json",
					"text": text
				}]
			}),
		),
		Err(e) => JsonRpcResponse::err(id, -32603, format!("Serialization failed: {e}"), None),
	}
}

fn tool_ok(data: Value) -> Value {
	let text = serde_json::to_string_pretty(&data).unwrap_or_else(|_| "{}".to_owned());
	json!({
		"content": [{ "type": "text", "text": text }],
		"structuredContent": data,
		"isError": false
	})
}

fn tool_err(message: impl Into<String>, details: Option<Value>) -> Value {
	let msg = message.into();
	let mut payload = json!({ "error": msg });
	if let Some(d) = details {
		payload["details"] = d;
	}
	let text = serde_json::to_string_pretty(&payload).unwrap_or(msg);
	json!({
		"content": [{ "type": "text", "text": text }],
		"structuredContent": payload,
		"isError": true
	})
}

fn handle_tool_call(bridge: &McpBridge, id: Value, params: &Value) -> JsonRpcResponse {
	let Some(name) = params.get("name").and_then(Value::as_str) else {
		return JsonRpcResponse::err(id, -32602, "Missing tool name", None);
	};
	let args = params
		.get("arguments")
		.cloned()
		.unwrap_or_else(|| json!({}));
	let local_only = args.get("_serein_local_only").and_then(Value::as_bool) == Some(true);
	let account_id = args
		.get("account_id")
		.and_then(Value::as_str)
		.map(str::to_owned);
	let worker_management = matches!(
		name,
		"add_account"
			| "start_account"
			| "stop_account"
			| "show_account"
			| "remove_account"
			| "set_account_proxy"
	);
	let mut args = args;
	if let Some(object) = args.as_object_mut() {
		if !worker_management {
			object.remove("account_id");
		}
		object.remove("_serein_local_only");
	}
	if !local_only {
		if let Some(account_id) = account_id.filter(|_| !worker_management) {
			let value = bridge.call_account_tool(&account_id, name, &args);
			let value = if value.get("isError").is_some() {
				value
			} else if let Some(error) = value
				.get("error")
				.and_then(Value::as_str)
				.map(str::to_owned)
			{
				tool_err(error, Some(value))
			} else {
				tool_ok(value)
			};
			return JsonRpcResponse::ok(id, value);
		}
		let aggregates = matches!(
			name,
			"list_guilds"
				| "list_channels"
				| "search_cached_messages"
				| "list_threads_and_forums"
				| "scan_for_leads"
		);
		if aggregates && bridge.has_account_workers() {
			return JsonRpcResponse::ok(id, bridge.call_all_accounts(name, &args));
		}
		let writes = matches!(
			name,
			"focus_channel"
				| "open_dm_view"
				| "stage_draft_reply"
				| "send_message"
				| "update_own_profile"
				| "join_invite"
		);
		let scoped_reads = matches!(name, "get_channel_messages" | "list_roles");
		if (writes || scoped_reads) && bridge.has_account_workers() {
			return JsonRpcResponse::ok(
				id,
				tool_err(
					"account_id is required when multiple accounts are configured; no active-account fallback is used",
					None,
				),
			);
		}
	}

	let result = match name {
		"list_accounts" => tool_ok(bridge.list_accounts()),
		"get_unified_inbox" => bridge.unified_inbox(&args),
		"add_account" | "start_account" | "stop_account" | "show_account" | "remove_account" => {
			let value = match name {
				"add_account" => bridge.add_account(&args),
				"start_account" => bridge.start_account(&args),
				"stop_account" => bridge.stop_account(&args),
				"show_account" => bridge.show_account(&args),
				_ => bridge.remove_account(&args),
			};
			if let Some(error) = value.get("error").and_then(Value::as_str) {
				tool_err(error, None)
			} else {
				tool_ok(value)
			}
		}
		"set_account_proxy" => {
			let value = bridge.set_account_proxy(&args);
			if let Some(error) = value.get("error").and_then(Value::as_str) {
				tool_err(error, None)
			} else {
				tool_ok(value)
			}
		}
		"list_guilds" => call_list_guilds(bridge, &args),
		"list_roles" => call_roles(bridge, &args),
		"list_channels" => call_list_channels(bridge, &args),
		"get_channel_messages" => call_get_channel_messages(bridge, &args),
		"search_cached_messages" => call_search_cached_messages(bridge, &args),
		"list_threads_and_forums" => call_list_threads_and_forums(bridge, &args),
		"get_current_context" => call_get_current_context(bridge),
		"focus_channel" => call_focus_channel(bridge, &args),
		"open_dm_view" => call_open_dm_view(bridge, &args),
		"scan_for_leads" => call_scan_for_leads(bridge, &args),
		"upsert_lead" => call_upsert_lead(bridge, &args),
		"list_leads" => call_list_leads(bridge, &args),
		"get_kingmaps_catalog" => call_get_kingmaps_catalog(bridge, &args),
		"stage_draft_reply" => call_stage_draft_reply(bridge, &args),
		"send_message" => call_send_message(bridge, &args),
		"list_pending_drafts" => call_list_pending_drafts(bridge, &args),
		"update_own_profile" => call_update_own_profile(bridge, &args),
		"join_invite" => call_join_invite(bridge, &args),
		unknown => {
			return JsonRpcResponse::err(id, -32602, format!("Unknown tool: {unknown}"), None);
		}
	};

	JsonRpcResponse::ok(id, result)
}

fn call_roles(bridge: &McpBridge, args: &Value) -> Value {
	let snap = bridge.snapshot();
	let Some(guild) = args["guild_id"].as_str() else {
		return tool_err("guild_id is required", None);
	};
	if snap.selected_guild_id.as_deref() != Some(guild) {
		return tool_err("Select a channel in the requested server first", None);
	}
	let Some(directory) = snap.directory else {
		return tool_err("Server roles are not loaded", None);
	};
	let Some(filter) = args.get("role_id") else {
		return tool_ok(
			json!({"guild_id": guild, "count": directory.roles.len(), "roles": directory.roles}),
		);
	};
	let Some(role) = directory
		.roles
		.iter()
		.find(|role| Some(role.id.as_str()) == filter.as_str())
	else {
		return tool_err("Expected a role_id from list_roles for this server", None);
	};
	let Ok(id) = role.id.parse::<u64>() else {
		return tool_err("Invalid role ID", None);
	};
	let Some(loaded) = &directory.members else {
		return tool_err("Open the member pane in the selected channel first", None);
	};
	let matches: Vec<_> = loaded
		.iter()
		.filter(|(_, ids)| role.id == guild || ids.contains(&id))
		.map(|(user, _)| user)
		.collect();
	tool_ok(
		json!({"guild_id": guild, "channel_id": snap.selected_channel_id, "role": role,
		"partial": true, "loaded_count": loaded.len(), "count": matches.len(), "members": matches}),
	)
}

fn call_list_guilds(bridge: &McpBridge, args: &Value) -> Value {
	let query = args
		.get("query")
		.and_then(Value::as_str)
		.map(|s| s.trim().to_ascii_lowercase());
	let snap = bridge.snapshot();
	let guilds: Vec<_> = snap
		.guilds
		.into_iter()
		.filter(|g| {
			query
				.as_deref()
				.filter(|q| !q.is_empty())
				.is_none_or(|q| g.name.to_ascii_lowercase().contains(q) || g.id == q)
		})
		.collect();
	tool_ok(json!({
		"count": guilds.len(),
		"selected_guild_id": snap.selected_guild_id,
		"guilds": guilds
	}))
}

fn call_list_channels(bridge: &McpBridge, args: &Value) -> Value {
	let guild_id = args.get("guild_id").and_then(Value::as_str);
	let include_dms = args
		.get("include_dms")
		.and_then(Value::as_bool)
		.unwrap_or(guild_id.is_none());
	let query = args
		.get("query")
		.and_then(Value::as_str)
		.map(|s| s.trim().to_ascii_lowercase());
	let kind_filter = args.get("kind").and_then(Value::as_str);

	let snap = bridge.snapshot();
	let channels: Vec<_> = snap
		.channels
		.into_iter()
		.filter(|c| match guild_id {
			Some(gid) => c.guild_id.as_deref() == Some(gid),
			None => include_dms || c.guild_id.is_some(),
		})
		.filter(|c| kind_filter.is_none_or(|k| c.kind_label.eq_ignore_ascii_case(k)))
		.filter(|c| {
			query.as_deref().filter(|q| !q.is_empty()).is_none_or(|q| {
				c.name.to_ascii_lowercase().contains(q)
					|| c.id == q
					|| c.recipients
						.iter()
						.any(|r| r.name.to_ascii_lowercase().contains(q))
			})
		})
		.collect();

	tool_ok(json!({
		"count": channels.len(),
		"selected_channel_id": snap.selected_channel_id,
		"channels": channels
	}))
}

fn call_get_channel_messages(bridge: &McpBridge, args: &Value) -> Value {
	let snap = bridge.snapshot();
	let channel_id = args
		.get("channel_id")
		.and_then(Value::as_str)
		.map(str::to_owned)
		.or(snap.selected_channel_id.clone());

	let Some(channel_id) = channel_id else {
		return tool_err(
			"channel_id is required when no channel is currently selected in Serein",
			None,
		);
	};
	let limit = args
		.get("limit")
		.and_then(Value::as_u64)
		.unwrap_or(50)
		.clamp(1, 200) as usize;

	let messages = bridge.query_cached_messages(None, Some(&channel_id), None, None, limit);
	let channel = snap.channel_by_id(&channel_id).cloned();
	tool_ok(json!({
		"channel_id": channel_id,
		"channel": channel,
		"count": messages.len(),
		"messages": messages
	}))
}

fn call_search_cached_messages(bridge: &McpBridge, args: &Value) -> Value {
	let query = args.get("query").and_then(Value::as_str);
	let channel_id = args.get("channel_id").and_then(Value::as_str);
	let guild_id = args.get("guild_id").and_then(Value::as_str);
	let author = args.get("author").and_then(Value::as_str);
	let limit = args
		.get("limit")
		.and_then(Value::as_u64)
		.unwrap_or(40)
		.clamp(1, 200) as usize;

	let hits = bridge.query_cached_messages(query, channel_id, guild_id, author, limit);
	tool_ok(json!({
		"query": query,
		"count": hits.len(),
		"hits": hits
	}))
}

fn call_list_threads_and_forums(bridge: &McpBridge, args: &Value) -> Value {
	let guild_id = args.get("guild_id").and_then(Value::as_str);
	let snap = bridge.snapshot();
	let items: Vec<_> = snap
		.channels
		.into_iter()
		.filter(|c| matches!(c.kind, 10 | 11 | 12 | 15 | 16))
		.filter(|c| guild_id.is_none_or(|gid| c.guild_id.as_deref() == Some(gid)))
		.collect();

	tool_ok(json!({
		"count": items.len(),
		"threads_and_forums": items
	}))
}

fn call_get_current_context(bridge: &McpBridge) -> Value {
	let snap = bridge.snapshot();
	let active_messages = snap
		.selected_channel_id
		.as_deref()
		.map(|ch| bridge.query_cached_messages(None, Some(ch), None, None, 15))
		.unwrap_or_default();
	let pending_draft_count = bridge
		.crm()
		.list_drafts(Some(DraftStatus::Pending), 200)
		.map(|v| v.len())
		.unwrap_or(0);
	let new_lead_count = bridge
		.crm()
		.list_leads(Some(LeadStatus::New), None, None, 200)
		.map(|v| v.len())
		.unwrap_or(0);

	tool_ok(json!({
		"account_id": snap.account_id,
		"account_name": snap.account_name,
		"gateway_connected": snap.gateway_connected,
		"demo_mode": snap.demo_mode,
		"own_profile": snap.own_profile,
		"invite_join": snap.invite_join,
		"selected_guild_id": snap.selected_guild_id,
		"selected_guild_name": snap.selected_guild_name,
		"selected_channel_id": snap.selected_channel_id,
		"selected_channel_name": snap.selected_channel_name,
		"active_composer_draft": snap.active_composer_draft,
		"guild_count": snap.guilds.len(),
		"channel_count": snap.channels.len(),
		"new_lead_count": new_lead_count,
		"pending_draft_count": pending_draft_count,
		"recent_messages": active_messages
	}))
}

fn call_focus_channel(bridge: &McpBridge, args: &Value) -> Value {
	let Some(channel_id) = args
		.get("channel_id")
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|s| !s.is_empty())
	else {
		return tool_err("channel_id is required", None);
	};
	let message_id = args
		.get("message_id")
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(str::to_owned);

	bridge.send_ui_action(UiAction::FocusChannel {
		channel_id: channel_id.to_owned(),
		message_id: message_id.clone(),
	});

	tool_ok(json!({
		"focused": true,
		"channel_id": channel_id,
		"message_id": message_id
	}))
}

fn call_open_dm_view(bridge: &McpBridge, args: &Value) -> Value {
	let Some(user_id) = args
		.get("user_id")
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|s| !s.is_empty())
	else {
		return tool_err("user_id is required", None);
	};

	bridge.send_ui_action(UiAction::OpenDmView {
		user_id: user_id.to_owned(),
	});

	tool_ok(json!({
		"requested": true,
		"user_id": user_id,
		"note": "Serein will open the existing DM or initiate the native user-safe DM open flow."
	}))
}

fn call_scan_for_leads(bridge: &McpBridge, args: &Value) -> Value {
	let guild_id = args.get("guild_id").and_then(Value::as_str);
	let channel_id = args.get("channel_id").and_then(Value::as_str);
	let min_score = args
		.get("min_score")
		.and_then(Value::as_u64)
		.unwrap_or(35)
		.min(100) as u8;
	let limit = args
		.get("limit")
		.and_then(Value::as_u64)
		.unwrap_or(20)
		.clamp(1, 100) as usize;
	let auto_save = args
		.get("auto_save")
		.and_then(Value::as_bool)
		.unwrap_or(false);
	let custom_keywords: Vec<String> = args
		.get("keywords")
		.and_then(Value::as_array)
		.map(|arr| {
			arr.iter()
				.filter_map(Value::as_str)
				.map(str::to_owned)
				.collect()
		})
		.unwrap_or_default();

	let snap = bridge.snapshot();
	let raw_messages = bridge.query_cached_messages(None, channel_id, guild_id, None, 200);
	let scannable: Vec<ScannableMessage> = raw_messages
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

	let catalog = bridge.catalog();
	let candidates = scan_messages(
		&scannable,
		&catalog,
		&ScanOptions {
			min_score,
			limit,
			custom_keywords,
			exclude_author_id: snap.account_id,
		},
	);

	let mut saved_ids = Vec::new();
	if auto_save {
		for c in &candidates {
			let top = c.recommended_products.first().map(|m| &m.product);
			if let Ok(lead) = bridge.crm().upsert_lead(UpsertLeadInput {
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
				notes: Some(format!("Auto-detected signals: {}", c.signals.join(", "))),
			}) {
				saved_ids.push(lead.id);
			}
		}
		if !saved_ids.is_empty() {
			bridge.send_ui_action(UiAction::RefreshSalesPanel);
		}
	}

	tool_ok(json!({
		"scanned_messages": scannable.len(),
		"matches_found": candidates.len(),
		"auto_saved_lead_ids": saved_ids,
		"candidates": candidates
	}))
}

fn call_upsert_lead(bridge: &McpBridge, args: &Value) -> Value {
	let Some(user_id) = args.get("user_id").and_then(Value::as_str) else {
		return tool_err("user_id is required", None);
	};
	let Some(username) = args.get("username").and_then(Value::as_str) else {
		return tool_err("username is required", None);
	};
	let need = args
		.get("need")
		.and_then(Value::as_str)
		.unwrap_or("FiveM MLO inquiry");
	let intent_score = args
		.get("intent_score")
		.and_then(Value::as_u64)
		.unwrap_or(70)
		.min(100) as u8;

	let status = match args.get("status").and_then(Value::as_str) {
		Some(raw) => match LeadStatus::parse(raw) {
			Ok(st) => Some(st),
			Err(e) => return tool_err(e.to_string(), None),
		},
		None => None,
	};

	let catalog = bridge.catalog();
	let mut rec_id = args
		.get("recommended_product_id")
		.and_then(Value::as_str)
		.map(str::to_owned);
	let mut rec_name = args
		.get("recommended_product_name")
		.and_then(Value::as_str)
		.map(str::to_owned);
	let mut rec_url = args
		.get("recommended_product_url")
		.and_then(Value::as_str)
		.map(str::to_owned);

	// Auto-enrich product recommendation from KingMaps catalog when omitted.
	if rec_url.is_none() {
		if let Some(id_or_slug) = rec_id.as_deref()
			&& let Some(prod) = catalog.find_by_id_or_slug(id_or_slug)
		{
			rec_id = Some(prod.id.clone());
			rec_name = Some(prod.name.clone());
			rec_url = Some(prod.url.clone());
		} else {
			let probe = format!(
				"{need} {}",
				args.get("snippet").and_then(Value::as_str).unwrap_or("")
			);
			if let Some(best) = catalog.match_products(&probe, 1).into_iter().next() {
				rec_id = Some(best.product.id);
				rec_name = Some(best.product.name);
				rec_url = Some(best.product.url);
			}
		}
	}

	let input = UpsertLeadInput {
		id: args.get("id").and_then(Value::as_i64),
		user_id: user_id.to_owned(),
		username: username.to_owned(),
		guild_id: args
			.get("guild_id")
			.and_then(Value::as_str)
			.map(str::to_owned),
		guild_name: args
			.get("guild_name")
			.and_then(Value::as_str)
			.map(str::to_owned),
		channel_id: args
			.get("channel_id")
			.and_then(Value::as_str)
			.map(str::to_owned),
		channel_name: args
			.get("channel_name")
			.and_then(Value::as_str)
			.map(str::to_owned),
		message_id: args
			.get("message_id")
			.and_then(Value::as_str)
			.map(str::to_owned),
		snippet: args
			.get("snippet")
			.and_then(Value::as_str)
			.map(str::to_owned),
		need: need.to_owned(),
		intent_score,
		recommended_product_id: rec_id,
		recommended_product_name: rec_name,
		recommended_product_url: rec_url,
		status,
		notes: args.get("notes").and_then(Value::as_str).map(str::to_owned),
	};

	match bridge.crm().upsert_lead(input) {
		Ok(lead) => {
			bridge.send_ui_action(UiAction::RefreshSalesPanel);
			tool_ok(json!({ "lead": lead }))
		}
		Err(e) => tool_err(e.to_string(), None),
	}
}

fn call_list_leads(bridge: &McpBridge, args: &Value) -> Value {
	let status = match args.get("status").and_then(Value::as_str) {
		Some(raw) if !raw.eq_ignore_ascii_case("all") && !raw.trim().is_empty() => {
			match LeadStatus::parse(raw) {
				Ok(st) => Some(st),
				Err(e) => return tool_err(e.to_string(), None),
			}
		}
		_ => None,
	};
	let min_intent = args
		.get("min_intent")
		.and_then(Value::as_u64)
		.map(|v| v.min(100) as u8);
	let query = args.get("query").and_then(Value::as_str);
	let limit = args
		.get("limit")
		.and_then(Value::as_u64)
		.unwrap_or(50)
		.clamp(1, 200) as usize;

	match bridge.crm().list_leads(status, min_intent, query, limit) {
		Ok(leads) => tool_ok(json!({ "count": leads.len(), "leads": leads })),
		Err(e) => tool_err(e.to_string(), None),
	}
}

fn call_get_kingmaps_catalog(bridge: &McpBridge, args: &Value) -> Value {
	let query = args.get("query").and_then(Value::as_str);
	let category = args.get("category").and_then(Value::as_str);
	let kind = match args.get("kind").and_then(Value::as_str) {
		Some("mlo") => Some(ProductKind::Mlo),
		Some("subscription") => Some(ProductKind::Subscription),
		_ => None,
	};
	let match_text = args.get("match_text").and_then(Value::as_str);

	let catalog = bridge.catalog();
	let products = catalog.filter(query, category, kind.as_ref());
	let recommended = match_text.map(|text| catalog.match_products(text, 5));

	tool_ok(json!({
		"storefront_url": catalog.storefront_url,
		"discord_url": catalog.discord_url,
		"livemap_url": catalog.livemap_url,
		"promo": catalog.promo,
		"source": catalog.source,
		"count": products.len(),
		"products": products,
		"matched_recommendations": recommended
	}))
}

fn call_stage_draft_reply(bridge: &McpBridge, args: &Value) -> Value {
	let snap = bridge.snapshot();
	let channel_id = args
		.get("channel_id")
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(str::to_owned)
		.or(snap.selected_channel_id.clone());

	let Some(channel_id) = channel_id else {
		return tool_err(
			"channel_id is required when no channel is selected in Serein",
			None,
		);
	};
	let Some(content) = args.get("content").and_then(Value::as_str) else {
		return tool_err("content is required", None);
	};
	let mode = args.get("mode").and_then(Value::as_str).unwrap_or("queue");
	let load_into_composer = match mode {
		"queue" => false,
		"composer" => true,
		other => {
			return tool_err(
				format!("invalid mode '{other}' (expected 'queue' or 'composer')"),
				None,
			);
		}
	};
	let focus_channel = args
		.get("focus_channel")
		.and_then(Value::as_bool)
		.unwrap_or(load_into_composer);

	let ch_meta = snap.channel_by_id(&channel_id);
	let input = StageDraftInput {
		lead_id: args.get("lead_id").and_then(Value::as_i64),
		guild_id: args
			.get("guild_id")
			.and_then(Value::as_str)
			.map(str::to_owned)
			.or_else(|| ch_meta.and_then(|c| c.guild_id.clone())),
		channel_id: channel_id.clone(),
		channel_name: args
			.get("channel_name")
			.and_then(Value::as_str)
			.map(str::to_owned)
			.or_else(|| ch_meta.map(|c| c.name.clone())),
		target_user_id: args
			.get("target_user_id")
			.and_then(Value::as_str)
			.map(str::to_owned),
		target_username: args
			.get("target_username")
			.and_then(Value::as_str)
			.map(str::to_owned),
		reply_to_message_id: args
			.get("reply_to_message_id")
			.and_then(Value::as_str)
			.map(str::to_owned),
		content: content.to_owned(),
		recommended_product_url: args
			.get("recommended_product_url")
			.and_then(Value::as_str)
			.map(str::to_owned),
		rationale: args
			.get("rationale")
			.and_then(Value::as_str)
			.map(str::to_owned),
		load_into_composer,
	};

	match bridge.crm().stage_draft(input) {
		Ok(draft) => {
			if load_into_composer {
				bridge.send_ui_action(UiAction::LoadDraftIntoComposer {
					channel_id,
					content: draft.content.clone(),
					focus_channel,
				});
			}
			bridge.send_ui_action(UiAction::RefreshSalesPanel);
			tool_ok(json!({
				"staged": true,
				"sent_automatically": false,
				"requires_human_confirmation": true,
				"mode": mode,
				"draft": draft
			}))
		}
		Err(CrmError::CooldownActive {
			channel_id,
			remaining_seconds,
		}) => tool_err(
			format!(
				"Per-channel anti-spam cooldown active for channel {channel_id}: wait {remaining_seconds}s before staging another reply."
			),
			Some(json!({
				"code": "cooldown_active",
				"channel_id": channel_id,
				"remaining_seconds": remaining_seconds
			})),
		),
		Err(e) => tool_err(e.to_string(), None),
	}
}

fn call_list_pending_drafts(bridge: &McpBridge, args: &Value) -> Value {
	let status = match args.get("status").and_then(Value::as_str) {
		Some("all") => None,
		Some(raw) => match DraftStatus::parse(raw) {
			Ok(st) => Some(st),
			Err(e) => return tool_err(e.to_string(), None),
		},
		None => Some(DraftStatus::Pending),
	};
	let limit = args
		.get("limit")
		.and_then(Value::as_u64)
		.unwrap_or(50)
		.clamp(1, 200) as usize;
	match bridge.crm().list_drafts(status, limit) {
		Ok(drafts) => tool_ok(json!({ "count": drafts.len(), "drafts": drafts })),
		Err(e) => tool_err(e.to_string(), None),
	}
}

fn call_update_own_profile(bridge: &McpBridge, args: &Value) -> Value {
	let global_name = args
		.get("global_name")
		.and_then(Value::as_str)
		.map(|s| s.trim().to_owned());
	if let Some(ref name) = global_name
		&& (name.is_empty() || name.chars().count() > 32)
	{
		return tool_err("global_name must be 1..=32 characters", None);
	}

	let bio = args.get("bio").and_then(Value::as_str).map(str::to_owned);
	if let Some(ref b) = bio
		&& b.chars().count() > 190
	{
		return tool_err("bio must be at most 190 characters", None);
	}

	let pronouns = args
		.get("pronouns")
		.and_then(Value::as_str)
		.map(str::to_owned);
	if let Some(ref p) = pronouns
		&& p.chars().count() > 40
	{
		return tool_err("pronouns must be at most 40 characters", None);
	}

	let accent_color = match args.get("accent_color").and_then(Value::as_str) {
		Some(hex) => {
			let trimmed = hex.trim().trim_start_matches('#');
			if trimmed.len() != 6 || !trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
				return tool_err(
					"accent_color must be a 6-digit hex color like #D69127",
					None,
				);
			}
			match u32::from_str_radix(trimmed, 16) {
				Ok(v) => Some(v),
				Err(_) => return tool_err("invalid accent_color hex", None),
			}
		}
		None => None,
	};

	let avatar_data_uri = args
		.get("avatar_data_uri")
		.and_then(Value::as_str)
		.map(str::to_owned);
	if let Some(ref uri) = avatar_data_uri
		&& (!uri.starts_with("data:image/png;base64,") || uri.len() > 350_000)
	{
		return tool_err(
			"avatar_data_uri must be a PNG data URI ('data:image/png;base64,...') under 350 KB",
			None,
		);
	}

	if global_name.is_none()
		&& bio.is_none()
		&& pronouns.is_none()
		&& accent_color.is_none()
		&& avatar_data_uri.is_none()
	{
		return tool_err(
			"provide at least one of global_name, bio, pronouns, accent_color, or avatar_data_uri",
			None,
		);
	}

	bridge.send_ui_action(UiAction::UpdateOwnProfile(ProfileUpdateRequest {
		global_name: global_name.clone(),
		bio: bio.clone(),
		pronouns: pronouns.clone(),
		accent_color,
		avatar_data_uri: avatar_data_uri.clone(),
	}));

	tool_ok(json!({
		"queued": true,
		"global_name": global_name,
		"bio": bio,
		"pronouns": pronouns,
		"accent_color": accent_color.map(|c| format!("#{c:06X}")),
		"avatar_included": avatar_data_uri.is_some()
	}))
}

fn call_send_message(bridge: &McpBridge, args: &Value) -> Value {
	let snap = bridge.snapshot();
	let channel_id = args
		.get("channel_id")
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|s| !s.is_empty())
		.map(str::to_owned)
		.or(snap.selected_channel_id.clone());
	let Some(channel_id) = channel_id else {
		return tool_err(
			"channel_id is required when no channel is selected in Serein",
			None,
		);
	};
	let content = args
		.get("content")
		.and_then(Value::as_str)
		.map(str::to_owned)
		.unwrap_or_default();
	let trimmed = content.trim();
	if trimmed.is_empty() {
		return tool_err("content is required", None);
	}
	if content.chars().count() > 2000 {
		return tool_err("content must be at most 2000 characters", None);
	}
	if !snap.gateway_connected {
		return tool_err(
			"Serein is not connected to the Discord gateway yet; cannot queue a send.",
			None,
		);
	}

	bridge.send_ui_action(UiAction::SendMessage {
		channel_id: channel_id.clone(),
		content: content.clone(),
	});

	tool_ok(json!({
		"queued": true,
		"channel_id": channel_id,
		"note": "Queued through Serein's native composer send path; delivery status appears in Serein's timeline."
	}))
}

fn call_join_invite(bridge: &McpBridge, args: &Value) -> Value {
	let Some(raw) = args.get("code").and_then(Value::as_str) else {
		return tool_err(
			"code is required (e.g. 'paragonroleplay' or 'https://discord.gg/paragonroleplay')",
			None,
		);
	};
	let code = raw
		.trim()
		.trim_end_matches('/')
		.rsplit('/')
		.next()
		.unwrap_or("")
		.trim();
	if code.is_empty()
		|| code.len() > 64
		|| !code
			.bytes()
			.all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
	{
		return tool_err("invalid Discord invite code", None);
	}

	bridge.send_ui_action(UiAction::JoinInvite {
		code: code.to_owned(),
	});

	tool_ok(json!({
		"queued": true,
		"code": code,
		"note": "Serein will preview and request joining this invite. If Discord requests human verification (CAPTCHA), Serein will open its native verification window for manual completion."
	}))
}

pub fn tool_definitions() -> Value {
	let mut tools = json!([
		{
			"name": "list_roles",
			"description": "List selected server roles, or supply role_id to filter its loaded channel member window. Membership is partial. Names do not establish ownership.",
			"inputSchema": {"type":"object", "required":["guild_id"], "properties":{"guild_id":{"type":"string"},"role_id":{"type":"string"}}}
		},
		{
			"name": "list_guilds",
			"description": "List Discord servers (guilds) currently loaded in the running Serein client.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"query": { "type": "string", "description": "Optional case-insensitive guild name or ID filter." }
				}
			}
		},
		{
			"name": "list_channels",
			"description": "List Discord channels (text, forum, threads, DMs) loaded in Serein, optionally filtered by guild, kind, or name.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"guild_id": { "type": "string", "description": "Optional guild ID to filter channels." },
					"include_dms": { "type": "boolean", "description": "Include DM and group DM channels when guild_id is omitted." },
					"kind": { "type": "string", "description": "Optional kind label: text, dm, group_dm, forum, public_thread, private_thread, announcement, voice." },
					"query": { "type": "string", "description": "Optional channel name or recipient substring filter." }
				}
			}
		},
		{
			"name": "get_channel_messages",
			"description": "Read recent messages from a Discord channel (merges Serein's live RAM timeline with its local SQLite cache).",
			"inputSchema": {
				"type": "object",
				"properties": {
					"channel_id": { "type": "string", "description": "Channel ID. Defaults to the currently selected channel in Serein." },
					"limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 50 }
				}
			}
		},
		{
			"name": "search_cached_messages",
			"description": "Fast query over Serein's local SQLite message cache and in-RAM timelines across channels and servers.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"query": { "type": "string", "description": "Case-insensitive message content substring." },
					"guild_id": { "type": "string", "description": "Optional guild ID filter." },
					"channel_id": { "type": "string", "description": "Optional channel ID filter." },
					"author": { "type": "string", "description": "Optional author username substring or author ID." },
					"limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 40 }
				}
			}
		},
		{
			"name": "list_threads_and_forums",
			"description": "List forum channels, media channels, and active threads loaded in Serein.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"guild_id": { "type": "string", "description": "Optional guild ID filter." }
				}
			}
		},
		{
			"name": "get_current_context",
			"description": "Return the currently focused guild, channel, active composer draft, recent messages, and KingMaps CRM summary from Serein.",
			"inputSchema": { "type": "object", "properties": {} }
		},
		{
			"name": "focus_channel",
			"description": "Navigate Serein's UI directly to a Discord channel (and optionally jump to a specific message ID).",
			"inputSchema": {
				"type": "object",
				"required": ["channel_id"],
				"properties": {
					"channel_id": { "type": "string", "description": "Discord channel ID to focus." },
					"message_id": { "type": "string", "description": "Optional message ID to highlight/scroll to." }
				}
			}
		},
		{
			"name": "open_dm_view",
			"description": "Open a direct-message conversation view with a Discord user inside Serein (uses Serein's native safe DM flow).",
			"inputSchema": {
				"type": "object",
				"required": ["user_id"],
				"properties": {
					"user_id": { "type": "string", "description": "Discord user ID to open a DM view with." }
				}
			}
		},
		{
			"name": "scan_for_leads",
			"description": "Scan cached & live Discord messages for high-intent FiveM server owners looking for MLOs, maps, hospitals, police stations, restaurants, shops, or FPS optimization, and rank matching kingmaps.net products.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"guild_id": { "type": "string", "description": "Optional guild ID to restrict scan." },
					"channel_id": { "type": "string", "description": "Optional channel ID to restrict scan." },
					"min_score": { "type": "integer", "minimum": 1, "maximum": 100, "default": 35 },
					"limit": { "type": "integer", "minimum": 1, "maximum": 100, "default": 20 },
					"keywords": {
						"type": "array",
						"items": { "type": "string" },
						"description": "Optional extra boost keywords."
					},
					"auto_save": {
						"type": "boolean",
						"default": false,
						"description": "When true, automatically upserts discovered leads into kingmaps_leads."
					}
				}
			}
		},
		{
			"name": "upsert_lead",
			"description": "Create or update a FiveM server-owner lead in Serein's local SQLite kingmaps_leads CRM table with intent score, recommended kingmaps.net product URL, and pipeline status.",
			"inputSchema": {
				"type": "object",
				"required": ["user_id", "username", "need"],
				"properties": {
					"id": { "type": "integer", "description": "Optional existing lead ID to update." },
					"user_id": { "type": "string" },
					"username": { "type": "string" },
					"guild_id": { "type": "string" },
					"guild_name": { "type": "string" },
					"channel_id": { "type": "string" },
					"channel_name": { "type": "string" },
					"message_id": { "type": "string" },
					"snippet": { "type": "string" },
					"need": { "type": "string" },
					"intent_score": { "type": "integer", "minimum": 0, "maximum": 100, "default": 70 },
					"recommended_product_id": { "type": "string" },
					"recommended_product_name": { "type": "string" },
					"recommended_product_url": { "type": "string" },
					"status": {
						"type": "string",
						"enum": ["new", "contacted", "replied", "won", "ignored"]
					},
					"notes": { "type": "string" }
				}
			}
		},
		{
			"name": "list_leads",
			"description": "List tracked KingMaps leads from Serein's local SQLite CRM, ordered by intent score and recency.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"status": {
						"type": "string",
						"enum": ["all", "new", "contacted", "replied", "won", "ignored"],
						"default": "all"
					},
					"min_intent": { "type": "integer", "minimum": 0, "maximum": 100 },
					"query": { "type": "string", "description": "Search username, need, snippet, guild, or product." },
					"limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 50 }
				}
			}
		},
		{
			"name": "get_kingmaps_catalog",
			"description": "Return the KingMaps.net catalog of 20+ FiveM MLOs, Kingmaps Pro subscriptions (1/3/6 Months & Lifetime), active 20% Christmas Sale promo info, and optional keyword product matching.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"query": { "type": "string", "description": "Optional search filter across name, slug, ID, keywords." },
					"category": { "type": "string", "description": "Optional category filter." },
					"kind": { "type": "string", "enum": ["mlo", "subscription"] },
					"match_text": { "type": "string", "description": "Optional lead text to score and rank the best matching products." }
				}
			}
		},
		{
			"name": "stage_draft_reply",
			"description": "Safely stage a tailored KingMaps sales reply for human review (adds to Serein's Pending Agent Drafts queue or loads into Serein's active composer). NEVER sends messages automatically; enforces per-channel anti-spam cooldowns.",
			"inputSchema": {
				"type": "object",
				"required": ["content"],
				"properties": {
					"channel_id": { "type": "string", "description": "Target channel ID (defaults to currently selected channel)." },
					"guild_id": { "type": "string" },
					"channel_name": { "type": "string" },
					"lead_id": { "type": "integer", "description": "Optional linked lead ID from kingmaps_leads." },
					"target_user_id": { "type": "string" },
					"target_username": { "type": "string" },
					"reply_to_message_id": { "type": "string" },
					"content": { "type": "string", "description": "Tailored reply text (<= 2000 chars)." },
					"recommended_product_url": { "type": "string" },
					"rationale": { "type": "string", "description": "Why this reply/product fits the lead." },
					"mode": {
						"type": "string",
						"enum": ["queue", "composer"],
						"default": "queue",
						"description": "'queue' adds to Pending Agent Drafts; 'composer' also loads into Serein's active composer."
					},
					"focus_channel": { "type": "boolean", "description": "Focus the channel in Serein when mode='composer'." }
				}
			}
		},
		{
			"name": "send_message",
			"description": "Send a Discord message as the signed-in Serein user through Serein's native composer send path (selects the channel first if needed). Respects Serein's built-in send throttle; use for personalized KingMaps outreach.",
			"inputSchema": {
				"type": "object",
				"required": ["content"],
				"properties": {
					"channel_id": { "type": "string", "description": "Target channel or DM ID (defaults to currently selected channel)." },
					"content": { "type": "string", "maxLength": 2000, "description": "Message text (1..=2000 chars)." }
				}
			}
		},
		{
			"name": "list_pending_drafts",
			"description": "List staged KingMaps agent drafts and their human-review status.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"status": {
						"type": "string",
						"enum": ["all", "pending", "loaded_in_composer", "approved_sent", "dismissed"],
						"default": "pending"
					},
					"limit": { "type": "integer", "minimum": 1, "maximum": 200, "default": 50 }
				}
			}
		},
		{
			"name": "update_own_profile",
			"description": "Update the signed-in Discord account's profile inside Serein (display name, bio, pronouns/tagline, banner accent color, and/or PNG avatar data URI) via Serein's native profile API.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"global_name": { "type": "string", "maxLength": 32, "description": "Display name (1..=32 chars)." },
					"bio": { "type": "string", "maxLength": 190, "description": "About Me bio (<= 190 chars)." },
					"pronouns": { "type": "string", "maxLength": 40, "description": "Pronouns / short tagline shown under display name (<= 40 chars)." },
					"accent_color": { "type": "string", "description": "Profile accent hex color like #D69127." },
					"avatar_data_uri": { "type": "string", "description": "Optional PNG data URI ('data:image/png;base64,...')." }
				}
			}
		},
		{
			"name": "join_invite",
			"description": "Preview and join a Discord server invite inside Serein using Serein's native invite flow (shows Serein's native CAPTCHA window to the user if Discord requires human verification).",
			"inputSchema": {
				"type": "object",
				"required": ["code"],
				"properties": {
					"code": { "type": "string", "description": "Discord invite code or discord.gg URL." }
				}
			}
		}
	]);
	if let Some(items) = tools.as_array_mut() {
		for tool in &mut *items {
			tool["inputSchema"]["properties"]["account_id"] = json!({
				"type": "string",
				"description": "Stable KingMaps account slot or signed-in Discord user ID. Required for writes when multiple accounts are configured. Read tools aggregate all accounts when omitted."
			});
		}
		items.extend([
			json!({
				"name": "list_accounts",
				"description": "List configured KingMaps account slots, connection/proxy status and source identity without exposing credentials.",
				"inputSchema": {"type":"object", "properties":{}}
			}),
			json!({
				"name": "get_unified_inbox",
				"description": "List direct and group conversations across every running account, labeled by source account. Read-only and bounded.",
				"inputSchema": {"type":"object", "properties":{"limit":{"type":"integer","minimum":1,"maximum":100,"default":50}}}
			}),
			json!({
				"name": "add_account",
				"description": "Create an isolated labeled account slot with an optional next-start proxy. No login or Discord connection is attempted until start_account.",
				"inputSchema": {"type":"object", "required":["label"], "properties":{
					"label":{"type":"string","maxLength":80},"mode":{"type":"string","enum":["direct","system","custom_proxy"]},"proxy_url":{"type":"string"}
				}}
			}),
			json!({
				"name": "show_account",
				"description": "Foreground one running account worker's native window.",
				"inputSchema": {"type":"object", "required":["account_id"], "properties":{"account_id":{"type":"string"}}}
			}),
			json!({
				"name": "remove_account",
				"description": "Remove a stopped slot from the supervisor while preserving its local data and credentials.",
				"inputSchema": {"type":"object", "required":["account_id"], "properties":{"account_id":{"type":"string"}}}
			}),
			json!({
				"name": "start_account",
				"description": "Start an isolated configured account worker. The owner completes any login or verification in its native window.",
				"inputSchema": {"type":"object", "required":["account_id"], "properties":{"account_id":{"type":"string"}}}
			}),
			json!({
				"name": "stop_account",
				"description": "Stop one isolated account worker without affecting other accounts.",
				"inputSchema": {"type":"object", "required":["account_id"], "properties":{"account_id":{"type":"string"}}}
			}),
			json!({
				"name": "set_account_proxy",
				"description": "Set a worker's non-secret direct/system/SOCKS5/SOCKS5h/HTTP/HTTPS route for its next start. Proxy credentials stay in the OS credential store.",
				"inputSchema": {"type":"object", "required":["account_id","mode"], "properties":{
					"account_id":{"type":"string"},
					"mode":{"type":"string","enum":["direct","system","custom_proxy"]},
					"proxy_url":{"type":"string","description":"Required for custom_proxy; scheme://host:port without embedded credentials."}
				}}
			})
		]);
	}
	tools
}
