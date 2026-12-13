# Serein Embedded Discord MCP Server & KingMaps.net Sales / Lead-Finder

Serein includes an embedded localhost-only (`127.0.0.1`) **Model Context Protocol (MCP)** server and a native `egui` **KingMaps Sales & MCP** side panel designed to help discover high-intent FiveM server-owner leads for [kingmaps.net](https://kingmaps.net/), match them to the right MLOs or **Kingmaps Pro** subscriptions, track leads in local SQLite, and stage human-reviewed replies safely.

---

## Post a KingMaps showcase

Open a server channel that permits promotions, then choose **Ctrl+Shift+K → Drafts → Draft KingMaps promo**. This creates a local, editable English draft for that channel, subject to the existing staging cooldown. Review the text and destination, then choose **Approve & Send… → Confirm Send Now**. The destination must still be selected. A queued send is not a delivery receipt. MCP cannot send or confirm messages.

## Architecture

| Component | Location | Responsibility |
| --- | --- | --- |
| **MCP Core & CRM** | `crates/kingmaps-mcp/` | KingMaps.net catalog (`catalog.rs`), SQLite CRM (`crm.rs`: `kingmaps_leads`, `kingmaps_drafts`, `kingmaps_channel_cooldowns`), FiveM lead scanner (`scanner.rs`), live state bridge (`bridge.rs`), MCP JSON-RPC 2.0 dispatcher (`protocol.rs`), and localhost Streamable HTTP + legacy SSE server (`server.rs`). |
| **Stdio MCP Bridge** | `tools/serein-mcp-bridge/` | Lightweight zero-config `stdio` binary that auto-discovers Serein's `mcp-runtime.json` and forwards MCP JSON-RPC over `127.0.0.1` with Bearer auth. |
| **Desktop Runtime & UI** | `apps/desktop/src/mcp_runtime.rs`, `apps/desktop/src/kingmaps_panel.rs` | Spawns the MCP server on Serein's Tokio runtime, syncs live `client_core::State` snapshots, executes UI navigation/composer actions, and renders the **KingMaps Sales & MCP** right-hand `egui` side panel (`Ctrl+Shift+K`). The default Accounts view combines loaded DMs and servers from every running worker. |
| **Account supervisor** | `apps/desktop/src/account_manager.rs`, `crates/platform/src/single_instance.rs` | Persists at most 16 credential-free account slots; starts isolated native workers with separate data, saved-login launch entries, instance claims, MCP discovery and optional proxy routes. |
| **Scoped aggregation** | `crates/kingmaps-mcp/src/account_router.rs`, `remote.rs` | Bounds and labels cross-account results, forwards calls only to the selected localhost worker, and never substitutes the active account after a routing failure. |
| **Local Storage Hook** | `crates/local-store/src/lib.rs` | Exposes `LocalStore::default_db_path()` so CRM tables and fast cached-message queries share Serein's `client.sqlite3` database cleanly without modifying Serein's existing schema migrations. |

---

## Security & Human-in-the-Loop Guardrails

1. **Localhost Only:** The HTTP/SSE server binds strictly to `127.0.0.1` (default port `3847`, or next free ephemeral port; overridable via `SEREIN_MCP_PORT`).
2. **Bearer Token Auth:** Every `/mcp`, `/sse`, and `/messages` request requires a constant-time verified 256-bit local Bearer token (auto-generated per launch or set via `SEREIN_MCP_TOKEN`).
3. **Explicit Outbound Sending:** `stage_draft_reply` only enqueues a draft into **Pending Agent Drafts** (`mode: "queue"`) or loads it into Serein's active composer (`mode: "composer"`). `send_message` performs a live send through Serein's native composer path; MCP clients should expose that write tool only when the operator intends to authorize live messages. Queued means accepted locally, not delivered.
4. **Per-Channel Anti-Spam Cooldowns:** `kingmaps_channel_cooldowns` enforces a default 300-second (5-minute) per-channel cooldown on staged and sent replies to protect the Discord account.
5. **Account-scoped routing:** Multi-account reads carry a stable local account-slot ID. Writes require an explicit account scope whenever more than one worker is configured; a missing or stopped worker is an error, never a fallback to the active window. Each worker has an isolated data directory, saved-login launch entry, instance claim, localhost MCP discovery file, and optional proxy route. Proxy credentials remain in the OS credential store and never appear in account configuration or MCP responses.

---

## MCP Tools & Resources

### Multi-account operations
- **Ctrl+Shift+K → Accounts** is the default operations view. Add up to 16 labeled workers, choose a direct or custom proxy at creation, then start/stop/show/remove workers independently. Existing workers can be returned to Direct here; `set_account_proxy` also supports System and custom routes for the next start.
- `list_accounts` returns the local window and configured workers with source identity, running state and route mode, without tokens or proxy credentials.
- `get_unified_inbox` returns bounded cached DM/group-DM messages with `account_id`; it does not fetch history or claim unread semantics. The Accounts view separately lists every loaded DM/group conversation and server, including empty conversations.
- `add_account`, `start_account`, `show_account`, `stop_account` and `remove_account` manage explicitly named slots. Adding creates only local configuration. Starting opens the normal native login when no saved login exists; the owner completes login and verification. Removal preserves local data and credentials.
- `set_account_proxy` (`account_id`, `mode: direct | system | custom_proxy`, optional `proxy_url`) changes the next launch. Routes accept `socks5`, `socks5h`, `http` or `https` endpoints without embedded credentials. Authenticated proxies use Serein's existing OS credential flow.
- Read directories aggregate running accounts when `account_id` is omitted. `send_message`, `stage_draft_reply`, navigation, profile changes, invite joins, channel-history reads and role reads require an explicit `account_id` whenever workers are configured. Unknown or offline accounts return an error and never fall back to the active window.
- Aggregated responses retain a result per `account_id`. Worker HTTP calls use loopback Bearer discovery, a ten-second timeout, 1 MiB request and 2 MiB response ceilings. The supervisor stores no token, proxy password or runtime bearer secret in `kingmaps-accounts.json`.

### Discovery & Reading
- `list_roles` (`guild_id`, optional `role_id`) lists the selected server's loaded roles. Supply a role ID to return matching users instead. Open the selected channel's member pane first (up to 200 slots). `partial: true` means zero matches does not rule out other members. The server ID denotes the implicit @everyone role. A role name does not prove ownership. No additional records are fetched.
- `list_guilds` — List loaded Discord servers (`query`).
- `list_channels` — List channels & DMs (`guild_id`, `include_dms`, `kind`, `query`).
- `get_channel_messages` — Read recent messages for a channel, merging Serein's live RAM timeline and SQLite cache (`channel_id`, `limit`).
- `search_cached_messages` — Fast case-insensitive search across Serein's local SQLite `messages` table and RAM timelines (`query`, `guild_id`, `channel_id`, `author`, `limit`).
- `list_threads_and_forums` — List forum, media, and thread channels (`guild_id`).
- `get_current_context` — Return currently selected guild/channel, active composer draft, recent messages, and CRM counts.

### UI Navigation
- `focus_channel` — Focus a Discord channel (and optionally jump to `message_id`) inside Serein.
- `open_dm_view` — Focus an existing DM or trigger Serein's native safe DM open flow for `user_id`.

### KingMaps Lead CRM & Catalog
- `scan_for_leads` — Score cached and live messages for high-intent FiveM server-owner buyer signals (MLOs, Pillbox, MRPD, Le Miroir/Restaurant, Burgershot, shops, FPS optimization, QBCore/ESX/Qbox), match top `kingmaps.net` products, and optionally auto-save (`auto_save: true`).
- `upsert_lead` — Create or update a lead in `kingmaps_leads` (`status`: `new | contacted | replied | won | ignored`), auto-enriching `kingmaps.net` product links when omitted.
- `list_leads` — Filter and list tracked leads (`status`, `min_intent`, `query`, `limit`).
- `get_kingmaps_catalog` — Query all 20 KingMaps FiveM MLOs, all 4 **Kingmaps Pro** subscription tiers (`1/3/6 Months` & `Lifetime`), active 20% Christmas Sale details (valid through Jan 6, 2027), and keyword product matching (`match_text`).

### Human-in-the-Loop Sales Composer
- `send_message` performs a live send to an explicit verified channel through Serein's native composer path. In multi-account mode `account_id` is mandatory; approval of the recipient and content remains an operator responsibility.
- `stage_draft_reply` — Stage a tailored sales reply (`mode`: `"queue"` or `"composer"`, `channel_id`, `lead_id`, `content`, `rationale`). Enforces per-channel cooldowns and never auto-sends.
- `list_pending_drafts` — Inspect pending, loaded, approved, or dismissed agent drafts.

### MCP Resources
- `kingmaps://catalog` — Full JSON product & subscription catalog.
- `kingmaps://leads` — Local SQLite leads CRM snapshot.
- `kingmaps://drafts` — Local SQLite staged drafts queue.

---

## Building & Running

### Prerequisites
- Rust `1.100.1` (auto-installed via `rust-toolchain.toml`).
- Standard C/C++ build tools & CMake.
- **Windows:** `nasm.exe` on `PATH` (required by BoringSSL / `btls-sys`).

### Build Serein + Stdio Bridge
```bash
cargo build -p serein -p serein-mcp-bridge
```

### Run Tests
```bash
cargo test -p kingmaps-mcp
```

### Launch Serein
Run the compiled `serein` desktop binary (or `cargo run -p serein --features demo -- --demo` for offline synthetic preview). Press **`Ctrl+Shift+K`** or click the **`KM`** button on the right edge rail to open the **KingMaps Sales & MCP** panel.

---

## Connecting to T3 Code / MCP Clients

When Serein starts, it automatically writes its active localhost URL and Bearer token to:
- **Windows:** `%APPDATA%\serein\mcp-runtime.json` (or `%LOCALAPPDATA%\serein\mcp-runtime.json` depending on build feature)
- **macOS:** `~/Library/Application Support/serein/mcp-runtime.json`
- **Linux:** `~/.local/share/serein/mcp-runtime.json`

Click **Copy MCP Config** inside Serein's **KingMaps Sales & MCP** panel to copy the exact active configuration, or configure one of the two modes below:

### Option A — Stdio Bridge (Recommended, Auto-Discovers Running Serein)
Works with **T3 Code**, Claude Desktop, Cursor, and Gemini CLI with no manual token rotation:

```json
{
  "mcpServers": {
    "serein-kingmaps": {
      "command": "/ABSOLUTE/PATH/TO/Serein/target/debug/serein-mcp-bridge.exe"
    }
  }
}
```

### Option B — Direct Streamable HTTP (Fixed Port & Token)
Launch Serein with a fixed local token (`SEREIN_MCP_PORT=3847` and `SEREIN_MCP_TOKEN=<your-secret>`), then configure:

```json
{
  "mcpServers": {
    "serein-kingmaps-http": {
      "url": "http://127.0.0.1:3847/mcp",
      "headers": {
        "Authorization": "Bearer <your-secret>"
      }
    }
  }
}
```
