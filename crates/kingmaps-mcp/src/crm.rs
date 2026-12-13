//! SQLite CRM persistence (`kingmaps_leads`, `kingmaps_drafts`, `kingmaps_channel_cooldowns`)
//! and strict human-in-the-loop safety guardrails for KingMaps.net sales workflows.
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use thiserror::Error;
use time::OffsetDateTime;

pub const DEFAULT_CHANNEL_COOLDOWN_SECS: i64 = 300;
pub const MAX_LEADS: usize = 2_000;
pub const MAX_DRAFTS: usize = 500;
pub const MAX_DRAFT_CHARS: usize = 2_000;
pub const MAX_SNIPPET_CHARS: usize = 600;
pub const MAX_NOTE_CHARS: usize = 1_000;

#[derive(Debug, Error)]
pub enum CrmError {
	#[error("SQLite error: {0}")]
	Sql(#[from] rusqlite::Error),
	#[error("invalid argument: {0}")]
	InvalidArgument(String),
	#[error("cooldown active for channel {channel_id}: {remaining_seconds}s remaining")]
	CooldownActive {
		channel_id: String,
		remaining_seconds: i64,
	},
	#[error("not found: {0}")]
	NotFound(String),
}

pub type Result<T> = std::result::Result<T, CrmError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeadStatus {
	New,
	Contacted,
	Replied,
	Won,
	Ignored,
}

impl LeadStatus {
	pub fn as_str(self) -> &'static str {
		match self {
			Self::New => "new",
			Self::Contacted => "contacted",
			Self::Replied => "replied",
			Self::Won => "won",
			Self::Ignored => "ignored",
		}
	}

	pub fn parse(raw: &str) -> Result<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"new" => Ok(Self::New),
			"contacted" => Ok(Self::Contacted),
			"replied" => Ok(Self::Replied),
			"won" => Ok(Self::Won),
			"ignored" => Ok(Self::Ignored),
			other => Err(CrmError::InvalidArgument(format!(
				"invalid lead status '{other}' (expected: new|contacted|replied|won|ignored)"
			))),
		}
	}

	pub const ALL: [Self; 5] = [
		Self::New,
		Self::Contacted,
		Self::Replied,
		Self::Won,
		Self::Ignored,
	];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftStatus {
	Pending,
	LoadedInComposer,
	ApprovedSent,
	Dismissed,
}

impl DraftStatus {
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Pending => "pending",
			Self::LoadedInComposer => "loaded_in_composer",
			Self::ApprovedSent => "approved_sent",
			Self::Dismissed => "dismissed",
		}
	}

	pub fn parse(raw: &str) -> Result<Self> {
		match raw.trim().to_ascii_lowercase().as_str() {
			"pending" => Ok(Self::Pending),
			"loaded_in_composer" => Ok(Self::LoadedInComposer),
			"approved_sent" => Ok(Self::ApprovedSent),
			"dismissed" => Ok(Self::Dismissed),
			other => Err(CrmError::InvalidArgument(format!(
				"invalid draft status '{other}'"
			))),
		}
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lead {
	pub id: i64,
	pub user_id: String,
	pub username: String,
	pub guild_id: Option<String>,
	pub guild_name: Option<String>,
	pub channel_id: Option<String>,
	pub channel_name: Option<String>,
	pub message_id: Option<String>,
	pub snippet: String,
	pub need: String,
	pub intent_score: u8,
	pub recommended_product_id: Option<String>,
	pub recommended_product_name: Option<String>,
	pub recommended_product_url: Option<String>,
	pub status: LeadStatus,
	pub notes: String,
	pub created_at: i64,
	pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpsertLeadInput {
	pub id: Option<i64>,
	pub user_id: String,
	pub username: String,
	pub guild_id: Option<String>,
	pub guild_name: Option<String>,
	pub channel_id: Option<String>,
	pub channel_name: Option<String>,
	pub message_id: Option<String>,
	pub snippet: Option<String>,
	pub need: String,
	pub intent_score: u8,
	pub recommended_product_id: Option<String>,
	pub recommended_product_name: Option<String>,
	pub recommended_product_url: Option<String>,
	pub status: Option<LeadStatus>,
	pub notes: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftReply {
	pub id: i64,
	pub lead_id: Option<i64>,
	pub guild_id: Option<String>,
	pub channel_id: String,
	pub channel_name: Option<String>,
	pub target_user_id: Option<String>,
	pub target_username: Option<String>,
	pub reply_to_message_id: Option<String>,
	pub content: String,
	pub recommended_product_url: Option<String>,
	pub rationale: String,
	pub status: DraftStatus,
	pub created_at: i64,
	pub updated_at: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StageDraftInput {
	pub lead_id: Option<i64>,
	pub guild_id: Option<String>,
	pub channel_id: String,
	pub channel_name: Option<String>,
	pub target_user_id: Option<String>,
	pub target_username: Option<String>,
	pub reply_to_message_id: Option<String>,
	pub content: String,
	pub recommended_product_url: Option<String>,
	pub rationale: Option<String>,
	/// `queue` (default) adds to Pending Agent Drafts; `composer` also loads into Serein's composer.
	pub load_into_composer: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CooldownStatus {
	pub channel_id: String,
	pub cooldown_seconds: i64,
	pub last_activity_at: Option<i64>,
	pub remaining_seconds: i64,
	pub allowed: bool,
}

/// Persistent SQLite CRM backed by Serein's `client.sqlite3` (or a test DB path).
#[derive(Clone, Debug)]
pub struct KingMapsCrmStore {
	db_path: Option<PathBuf>,
	cooldown_seconds: i64,
}

fn now_unix() -> i64 {
	OffsetDateTime::now_utc().unix_timestamp()
}

fn clamp_str(input: &str, max_chars: usize) -> String {
	input.trim().chars().take(max_chars).collect()
}

fn validate_id_like(label: &str, value: &str) -> Result<String> {
	let trimmed = value.trim();
	if trimmed.is_empty() || trimmed.len() > 64 {
		return Err(CrmError::InvalidArgument(format!(
			"{label} must be 1..=64 characters"
		)));
	}
	Ok(trimmed.to_owned())
}

pub fn ensure_crm_schema(conn: &Connection) -> std::result::Result<(), rusqlite::Error> {
	conn.busy_timeout(std::time::Duration::from_secs(3))?;
	conn.execute_batch(
		"CREATE TABLE IF NOT EXISTS kingmaps_leads (
			id INTEGER PRIMARY KEY AUTOINCREMENT,
			user_id TEXT NOT NULL,
			username TEXT NOT NULL,
			guild_id TEXT,
			guild_name TEXT,
			channel_id TEXT,
			channel_name TEXT,
			message_id TEXT,
			snippet TEXT NOT NULL DEFAULT '',
			need TEXT NOT NULL DEFAULT '',
			intent_score INTEGER NOT NULL DEFAULT 50 CHECK(intent_score BETWEEN 0 AND 100),
			recommended_product_id TEXT,
			recommended_product_name TEXT,
			recommended_product_url TEXT,
			status TEXT NOT NULL DEFAULT 'new' CHECK(status IN ('new','contacted','replied','won','ignored')),
			notes TEXT NOT NULL DEFAULT '',
			created_at INTEGER NOT NULL,
			updated_at INTEGER NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_kingmaps_leads_status_score
			ON kingmaps_leads(status, intent_score DESC, updated_at DESC);
		CREATE INDEX IF NOT EXISTS idx_kingmaps_leads_user_channel
			ON kingmaps_leads(user_id, channel_id);
		CREATE TABLE IF NOT EXISTS kingmaps_drafts (
			id INTEGER PRIMARY KEY AUTOINCREMENT,
			lead_id INTEGER,
			guild_id TEXT,
			channel_id TEXT NOT NULL,
			channel_name TEXT,
			target_user_id TEXT,
			target_username TEXT,
			reply_to_message_id TEXT,
			content TEXT NOT NULL,
			recommended_product_url TEXT,
			rationale TEXT NOT NULL DEFAULT '',
			status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','loaded_in_composer','approved_sent','dismissed')),
			created_at INTEGER NOT NULL,
			updated_at INTEGER NOT NULL
		);
		CREATE INDEX IF NOT EXISTS idx_kingmaps_drafts_status
			ON kingmaps_drafts(status, updated_at DESC);
		CREATE TABLE IF NOT EXISTS kingmaps_channel_cooldowns (
			channel_id TEXT PRIMARY KEY NOT NULL,
			last_staged_at INTEGER NOT NULL,
			last_sent_at INTEGER
		);",
	)
}

impl KingMapsCrmStore {
	pub fn new(db_path: PathBuf) -> Result<Self> {
		let store = Self {
			db_path: Some(db_path),
			cooldown_seconds: DEFAULT_CHANNEL_COOLDOWN_SECS,
		};
		let conn = store.connect()?;
		ensure_crm_schema(&conn)?;
		Ok(store)
	}

	pub fn with_cooldown_seconds(mut self, seconds: i64) -> Self {
		self.cooldown_seconds = seconds.max(0);
		self
	}

	pub fn db_path(&self) -> Option<&Path> {
		self.db_path.as_deref()
	}

	pub fn cooldown_seconds(&self) -> i64 {
		self.cooldown_seconds
	}

	fn connect(&self) -> Result<Connection> {
		let Some(path) = &self.db_path else {
			return Err(CrmError::InvalidArgument(
				"CRM database path not configured".into(),
			));
		};
		if let Some(parent) = path.parent() {
			let _ = std::fs::create_dir_all(parent);
		}
		let conn = Connection::open(path)?;
		conn.busy_timeout(std::time::Duration::from_secs(3))?;
		ensure_crm_schema(&conn)?;
		Ok(conn)
	}

	pub fn upsert_lead(&self, input: UpsertLeadInput) -> Result<Lead> {
		let user_id = validate_id_like("user_id", &input.user_id)?;
		let username = clamp_str(&input.username, 128);
		if username.is_empty() {
			return Err(CrmError::InvalidArgument(
				"username must not be empty".into(),
			));
		}
		let need = clamp_str(&input.need, MAX_SNIPPET_CHARS);
		let snippet = clamp_str(input.snippet.as_deref().unwrap_or(""), MAX_SNIPPET_CHARS);
		let notes = clamp_str(input.notes.as_deref().unwrap_or(""), MAX_NOTE_CHARS);
		let intent_score = input.intent_score.min(100);
		let status = input.status.unwrap_or(LeadStatus::New);
		let now = now_unix();

		let conn = self.connect()?;

		// Locate an existing lead by explicit id, or by (user_id, channel_id) / message_id.
		let existing_id: Option<i64> = if let Some(id) = input.id {
			conn.query_row(
				"SELECT id FROM kingmaps_leads WHERE id = ?1",
				params![id],
				|row| row.get(0),
			)
			.optional()?
		} else if let Some(msg_id) = input.message_id.as_deref().filter(|s| !s.is_empty()) {
			conn.query_row(
				"SELECT id FROM kingmaps_leads WHERE user_id = ?1 AND message_id = ?2 LIMIT 1",
				params![user_id, msg_id],
				|row| row.get(0),
			)
			.optional()?
		} else if let Some(ch_id) = input.channel_id.as_deref().filter(|s| !s.is_empty()) {
			conn.query_row(
				"SELECT id FROM kingmaps_leads WHERE user_id = ?1 AND channel_id = ?2 LIMIT 1",
				params![user_id, ch_id],
				|row| row.get(0),
			)
			.optional()?
		} else {
			conn.query_row(
				"SELECT id FROM kingmaps_leads WHERE user_id = ?1 AND channel_id IS NULL LIMIT 1",
				params![user_id],
				|row| row.get(0),
			)
			.optional()?
		};

		let lead_id = if let Some(id) = existing_id {
			conn.execute(
				"UPDATE kingmaps_leads SET
					username = ?1,
					guild_id = COALESCE(?2, guild_id),
					guild_name = COALESCE(?3, guild_name),
					channel_id = COALESCE(?4, channel_id),
					channel_name = COALESCE(?5, channel_name),
					message_id = COALESCE(?6, message_id),
					snippet = CASE WHEN length(?7) > 0 THEN ?7 ELSE snippet END,
					need = CASE WHEN length(?8) > 0 THEN ?8 ELSE need END,
					intent_score = ?9,
					recommended_product_id = COALESCE(?10, recommended_product_id),
					recommended_product_name = COALESCE(?11, recommended_product_name),
					recommended_product_url = COALESCE(?12, recommended_product_url),
					status = ?13,
					notes = CASE WHEN length(?14) > 0 THEN ?14 ELSE notes END,
					updated_at = ?15
				WHERE id = ?16",
				params![
					username,
					input.guild_id,
					input.guild_name,
					input.channel_id,
					input.channel_name,
					input.message_id,
					snippet,
					need,
					i64::from(intent_score),
					input.recommended_product_id,
					input.recommended_product_name,
					input.recommended_product_url,
					status.as_str(),
					notes,
					now,
					id,
				],
			)?;
			id
		} else {
			conn.execute(
				"INSERT INTO kingmaps_leads (
					user_id, username, guild_id, guild_name, channel_id, channel_name, message_id,
					snippet, need, intent_score, recommended_product_id, recommended_product_name,
					recommended_product_url, status, notes, created_at, updated_at
				) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
				params![
					user_id,
					username,
					input.guild_id,
					input.guild_name,
					input.channel_id,
					input.channel_name,
					input.message_id,
					snippet,
					need,
					i64::from(intent_score),
					input.recommended_product_id,
					input.recommended_product_name,
					input.recommended_product_url,
					status.as_str(),
					notes,
					now,
					now,
				],
			)?;
			let inserted_id = conn.last_insert_rowid();
			// Keep table bounded to MAX_LEADS by pruning oldest ignored/stale entries if exceeded.
			conn.execute(
				"DELETE FROM kingmaps_leads WHERE id IN (
					SELECT id FROM kingmaps_leads ORDER BY updated_at DESC LIMIT -1 OFFSET ?1
				)",
				params![MAX_LEADS as i64],
			)?;
			inserted_id
		};

		self.get_lead_with_conn(&conn, lead_id)?
			.ok_or_else(|| CrmError::NotFound(format!("lead {lead_id}")))
	}

	pub fn update_lead_status(&self, lead_id: i64, status: LeadStatus) -> Result<Lead> {
		let conn = self.connect()?;
		let changed = conn.execute(
			"UPDATE kingmaps_leads SET status = ?1, updated_at = ?2 WHERE id = ?3",
			params![status.as_str(), now_unix(), lead_id],
		)?;
		if changed == 0 {
			return Err(CrmError::NotFound(format!("lead {lead_id}")));
		}
		self.get_lead_with_conn(&conn, lead_id)?
			.ok_or_else(|| CrmError::NotFound(format!("lead {lead_id}")))
	}

	pub fn list_leads(
		&self,
		status: Option<LeadStatus>,
		min_intent: Option<u8>,
		query: Option<&str>,
		limit: usize,
	) -> Result<Vec<Lead>> {
		let conn = self.connect()?;
		let limit = limit.clamp(1, 200) as i64;
		let min_score = i64::from(min_intent.unwrap_or(0));
		let status_str = status.map(LeadStatus::as_str);
		let q = query
			.map(str::trim)
			.filter(|s| !s.is_empty())
			.map(|s| format!("%{}%", s.to_ascii_lowercase()));

		let mut stmt = conn.prepare(
			"SELECT id, user_id, username, guild_id, guild_name, channel_id, channel_name,
				message_id, snippet, need, intent_score, recommended_product_id,
				recommended_product_name, recommended_product_url, status, notes,
				created_at, updated_at
			FROM kingmaps_leads
			WHERE (?1 IS NULL OR status = ?1)
				AND intent_score >= ?2
				AND (?3 IS NULL
					OR lower(username) LIKE ?3
					OR lower(need) LIKE ?3
					OR lower(snippet) LIKE ?3
					OR lower(COALESCE(guild_name, '')) LIKE ?3
					OR lower(COALESCE(recommended_product_name, '')) LIKE ?3)
			ORDER BY intent_score DESC, updated_at DESC
			LIMIT ?4",
		)?;

		let rows = stmt.query_map(params![status_str, min_score, q, limit], map_lead_row)?;
		let mut out = Vec::new();
		for row in rows {
			out.push(row?);
		}
		Ok(out)
	}

	pub fn check_channel_cooldown(&self, channel_id: &str) -> Result<CooldownStatus> {
		let channel_id = validate_id_like("channel_id", channel_id)?;
		let conn = self.connect()?;
		self.check_channel_cooldown_at(&conn, &channel_id, now_unix())
	}

	fn check_channel_cooldown_at(
		&self,
		conn: &Connection,
		channel_id: &str,
		now: i64,
	) -> Result<CooldownStatus> {
		let last: Option<(i64, Option<i64>)> = conn
			.query_row(
				"SELECT last_staged_at, last_sent_at FROM kingmaps_channel_cooldowns WHERE channel_id = ?1",
				params![channel_id],
				|row| Ok((row.get(0)?, row.get(1)?)),
			)
			.optional()?;

		let last_activity = last.map(|(staged, sent)| sent.map_or(staged, |s| s.max(staged)));
		let remaining = match last_activity {
			Some(ts) => (self.cooldown_seconds - (now - ts)).max(0),
			None => 0,
		};

		Ok(CooldownStatus {
			channel_id: channel_id.to_owned(),
			cooldown_seconds: self.cooldown_seconds,
			last_activity_at: last_activity,
			remaining_seconds: remaining,
			allowed: remaining == 0,
		})
	}

	/// Stages a human-reviewed draft reply. Enforces per-channel cooldown and never auto-sends.
	pub fn stage_draft(&self, input: StageDraftInput) -> Result<DraftReply> {
		let channel_id = validate_id_like("channel_id", &input.channel_id)?;
		let content = input.content.trim().to_owned();
		if content.is_empty() {
			return Err(CrmError::InvalidArgument(
				"draft content must not be empty".into(),
			));
		}
		if content.chars().count() > MAX_DRAFT_CHARS {
			return Err(CrmError::InvalidArgument(format!(
				"draft content exceeds Discord's {MAX_DRAFT_CHARS}-character limit"
			)));
		}

		let conn = self.connect()?;
		let now = now_unix();
		let cooldown = self.check_channel_cooldown_at(&conn, &channel_id, now)?;
		if !cooldown.allowed {
			return Err(CrmError::CooldownActive {
				channel_id,
				remaining_seconds: cooldown.remaining_seconds,
			});
		}

		let status = if input.load_into_composer {
			DraftStatus::LoadedInComposer
		} else {
			DraftStatus::Pending
		};
		let rationale = clamp_str(input.rationale.as_deref().unwrap_or(""), MAX_NOTE_CHARS);

		conn.execute(
			"INSERT INTO kingmaps_drafts (
				lead_id, guild_id, channel_id, channel_name, target_user_id, target_username,
				reply_to_message_id, content, recommended_product_url, rationale, status,
				created_at, updated_at
			) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
			params![
				input.lead_id,
				input.guild_id,
				channel_id,
				input.channel_name,
				input.target_user_id,
				input.target_username,
				input.reply_to_message_id,
				content,
				input.recommended_product_url,
				rationale,
				status.as_str(),
				now,
				now,
			],
		)?;
		let draft_id = conn.last_insert_rowid();

		conn.execute(
			"INSERT INTO kingmaps_channel_cooldowns (channel_id, last_staged_at, last_sent_at)
			 VALUES (?1, ?2, NULL)
			 ON CONFLICT(channel_id) DO UPDATE SET last_staged_at = excluded.last_staged_at",
			params![channel_id, now],
		)?;

		// Keep drafts table bounded.
		conn.execute(
			"DELETE FROM kingmaps_drafts WHERE id IN (
				SELECT id FROM kingmaps_drafts ORDER BY updated_at DESC LIMIT -1 OFFSET ?1
			)",
			params![MAX_DRAFTS as i64],
		)?;

		self.get_draft_with_conn(&conn, draft_id)?
			.ok_or_else(|| CrmError::NotFound(format!("draft {draft_id}")))
	}

	pub fn list_drafts(
		&self,
		status: Option<DraftStatus>,
		limit: usize,
	) -> Result<Vec<DraftReply>> {
		let conn = self.connect()?;
		let limit = limit.clamp(1, 200) as i64;
		let status_str = status.map(DraftStatus::as_str);

		let mut stmt = conn.prepare(
			"SELECT id, lead_id, guild_id, channel_id, channel_name, target_user_id,
				target_username, reply_to_message_id, content, recommended_product_url,
				rationale, status, created_at, updated_at
			FROM kingmaps_drafts
			WHERE (?1 IS NULL OR status = ?1)
			ORDER BY updated_at DESC
			LIMIT ?2",
		)?;
		let rows = stmt.query_map(params![status_str, limit], map_draft_row)?;
		let mut out = Vec::new();
		for row in rows {
			out.push(row?);
		}
		Ok(out)
	}

	pub fn update_draft_content(&self, draft_id: i64, content: &str) -> Result<DraftReply> {
		let trimmed = content.trim();
		if trimmed.is_empty() || trimmed.chars().count() > MAX_DRAFT_CHARS {
			return Err(CrmError::InvalidArgument(format!(
				"draft content must be 1..={MAX_DRAFT_CHARS} chars"
			)));
		}
		let conn = self.connect()?;
		let changed = conn.execute(
			"UPDATE kingmaps_drafts SET content = ?1, updated_at = ?2 WHERE id = ?3",
			params![trimmed, now_unix(), draft_id],
		)?;
		if changed == 0 {
			return Err(CrmError::NotFound(format!("draft {draft_id}")));
		}
		self.get_draft_with_conn(&conn, draft_id)?
			.ok_or_else(|| CrmError::NotFound(format!("draft {draft_id}")))
	}

	pub fn mark_draft_status(&self, draft_id: i64, status: DraftStatus) -> Result<DraftReply> {
		let conn = self.connect()?;
		let now = now_unix();
		let draft = self
			.get_draft_with_conn(&conn, draft_id)?
			.ok_or_else(|| CrmError::NotFound(format!("draft {draft_id}")))?;
		conn.execute(
			"UPDATE kingmaps_drafts SET status = ?1, updated_at = ?2 WHERE id = ?3",
			params![status.as_str(), now, draft_id],
		)?;
		if status == DraftStatus::ApprovedSent {
			conn.execute(
				"INSERT INTO kingmaps_channel_cooldowns (channel_id, last_staged_at, last_sent_at)
				 VALUES (?1, ?2, ?2)
				 ON CONFLICT(channel_id) DO UPDATE SET last_sent_at = excluded.last_sent_at",
				params![draft.channel_id, now],
			)?;
			if let Some(lead_id) = draft.lead_id {
				let _ = conn.execute(
					"UPDATE kingmaps_leads SET status = 'contacted', updated_at = ?1
					 WHERE id = ?2 AND status = 'new'",
					params![now, lead_id],
				);
			}
		}
		self.get_draft_with_conn(&conn, draft_id)?
			.ok_or_else(|| CrmError::NotFound(format!("draft {draft_id}")))
	}

	fn get_lead_with_conn(&self, conn: &Connection, id: i64) -> Result<Option<Lead>> {
		conn.query_row(
			"SELECT id, user_id, username, guild_id, guild_name, channel_id, channel_name,
				message_id, snippet, need, intent_score, recommended_product_id,
				recommended_product_name, recommended_product_url, status, notes,
				created_at, updated_at
			FROM kingmaps_leads WHERE id = ?1",
			params![id],
			map_lead_row,
		)
		.optional()
		.map_err(Into::into)
	}

	fn get_draft_with_conn(&self, conn: &Connection, id: i64) -> Result<Option<DraftReply>> {
		conn.query_row(
			"SELECT id, lead_id, guild_id, channel_id, channel_name, target_user_id,
				target_username, reply_to_message_id, content, recommended_product_url,
				rationale, status, created_at, updated_at
			FROM kingmaps_drafts WHERE id = ?1",
			params![id],
			map_draft_row,
		)
		.optional()
		.map_err(Into::into)
	}
}

fn map_lead_row(row: &rusqlite::Row<'_>) -> std::result::Result<Lead, rusqlite::Error> {
	let status_raw: String = row.get(14)?;
	let status = LeadStatus::parse(&status_raw).unwrap_or(LeadStatus::New);
	let intent: i64 = row.get(10)?;
	Ok(Lead {
		id: row.get(0)?,
		user_id: row.get(1)?,
		username: row.get(2)?,
		guild_id: row.get(3)?,
		guild_name: row.get(4)?,
		channel_id: row.get(5)?,
		channel_name: row.get(6)?,
		message_id: row.get(7)?,
		snippet: row.get(8)?,
		need: row.get(9)?,
		intent_score: intent.clamp(0, 100) as u8,
		recommended_product_id: row.get(11)?,
		recommended_product_name: row.get(12)?,
		recommended_product_url: row.get(13)?,
		status,
		notes: row.get(15)?,
		created_at: row.get(16)?,
		updated_at: row.get(17)?,
	})
}

fn map_draft_row(row: &rusqlite::Row<'_>) -> std::result::Result<DraftReply, rusqlite::Error> {
	let status_raw: String = row.get(11)?;
	let status = DraftStatus::parse(&status_raw).unwrap_or(DraftStatus::Pending);
	Ok(DraftReply {
		id: row.get(0)?,
		lead_id: row.get(1)?,
		guild_id: row.get(2)?,
		channel_id: row.get(3)?,
		channel_name: row.get(4)?,
		target_user_id: row.get(5)?,
		target_username: row.get(6)?,
		reply_to_message_id: row.get(7)?,
		content: row.get(8)?,
		recommended_product_url: row.get(9)?,
		rationale: row.get(10)?,
		status,
		created_at: row.get(12)?,
		updated_at: row.get(13)?,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	fn temp_db(name: &str) -> PathBuf {
		let mut p = std::env::temp_dir();
		let mut rand = [0u8; 8];
		let _ = getrandom::fill(&mut rand);
		let hex: String = rand.iter().map(|b| format!("{b:02x}")).collect();
		p.push(format!("serein_kingmaps_{name}_{hex}.sqlite3"));
		p
	}

	#[test]
	fn lead_upsert_deduplicates_and_updates_status() {
		let path = temp_db("leads");
		let store = KingMapsCrmStore::new(path.clone()).unwrap();
		let first = store
			.upsert_lead(UpsertLeadInput {
				id: None,
				user_id: "123456789".into(),
				username: "FiveMOwner".into(),
				guild_id: Some("100".into()),
				guild_name: Some("FiveM Devs".into()),
				channel_id: Some("200".into()),
				channel_name: Some("mlo-requests".into()),
				message_id: Some("300".into()),
				snippet: Some("Need a Pillbox hospital MLO with good FPS".into()),
				need: "Pillbox Hospital MLO".into(),
				intent_score: 88,
				recommended_product_id: Some("7727432".into()),
				recommended_product_name: Some("Pillbox Hospital".into()),
				recommended_product_url: Some("https://kingmaps.net/products/7727432".into()),
				status: None,
				notes: Some("High intent QBCore owner".into()),
			})
			.unwrap();

		let updated = store
			.upsert_lead(UpsertLeadInput {
				id: None,
				user_id: "123456789".into(),
				username: "FiveMOwner".into(),
				guild_id: None,
				guild_name: None,
				channel_id: Some("200".into()),
				channel_name: None,
				message_id: Some("300".into()),
				snippet: None,
				need: "Pillbox Hospital + MRPD".into(),
				intent_score: 94,
				recommended_product_id: Some("6217887".into()),
				recommended_product_name: Some("Kingmaps Pro (1 Month)".into()),
				recommended_product_url: Some("https://kingmaps.net/products/6217887".into()),
				status: Some(LeadStatus::Contacted),
				notes: None,
			})
			.unwrap();

		assert_eq!(first.id, updated.id);
		assert_eq!(updated.intent_score, 94);
		assert_eq!(updated.status, LeadStatus::Contacted);
		let all = store.list_leads(None, None, None, 50).unwrap();
		assert_eq!(all.len(), 1);
		let _ = std::fs::remove_file(path);
	}

	#[test]
	fn channel_cooldown_blocks_rapid_double_staging() {
		let path = temp_db("cooldown");
		let store = KingMapsCrmStore::new(path.clone())
			.unwrap()
			.with_cooldown_seconds(300);

		let draft = store
			.stage_draft(StageDraftInput {
				lead_id: None,
				guild_id: Some("100".into()),
				channel_id: "555".into(),
				channel_name: Some("looking-for-devs".into()),
				target_user_id: Some("999".into()),
				target_username: Some("Owner1".into()),
				reply_to_message_id: Some("888".into()),
				content: "Hey! Check out KingMaps Pillbox Hospital: https://kingmaps.net/products/7727432".into(),
				recommended_product_url: Some("https://kingmaps.net/products/7727432".into()),
				rationale: Some("Matched Pillbox Hospital".into()),
				load_into_composer: false,
			})
			.unwrap();
		assert_eq!(draft.status, DraftStatus::Pending);

		let err = store
			.stage_draft(StageDraftInput {
				lead_id: None,
				guild_id: Some("100".into()),
				channel_id: "555".into(),
				channel_name: Some("looking-for-devs".into()),
				target_user_id: Some("999".into()),
				target_username: Some("Owner1".into()),
				reply_to_message_id: None,
				content: "Second reply too quickly".into(),
				recommended_product_url: None,
				rationale: None,
				load_into_composer: false,
			})
			.unwrap_err();
		assert!(matches!(err, CrmError::CooldownActive { .. }));

		// Different channel should still be allowed.
		let other = store
			.stage_draft(StageDraftInput {
				lead_id: None,
				guild_id: Some("100".into()),
				channel_id: "556".into(),
				channel_name: Some("general".into()),
				target_user_id: None,
				target_username: None,
				reply_to_message_id: None,
				content: "Allowed in another channel".into(),
				recommended_product_url: None,
				rationale: None,
				load_into_composer: true,
			})
			.unwrap();
		assert_eq!(other.status, DraftStatus::LoadedInComposer);
		let _ = std::fs::remove_file(path);
	}
}
