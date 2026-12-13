//! Account-scoped, synchronous preparation and aggregation for the MCP surface.
//!
//! `AccountRouter` keys snapshots by Serein's stable account **slot ID**, never by a
//! Discord user ID, account name, selection index, or currently selected account.
//! It performs no networking. Callers dispatch [`PreparedEndpoint`] values to the
//! endpoint for that exact slot, or activate the slot before dispatching every
//! [`UiAction`] in [`AccountUiActions`].
//!
//! The unified inbox is a bounded view of cached DM/group-DM messages already in
//! snapshots. It is not an unread-message API and does not fetch Discord history.

use crate::bridge::{
	DiscordSnapshot, SnapshotChannel, SnapshotGuild, SnapshotMessage, SnapshotUser, UiAction,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use thiserror::Error;

pub const DEFAULT_MAX_ACCOUNTS: usize = 16;
pub const MAX_ACCOUNTS: usize = 32;
pub const MAX_SNAPSHOT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TOOL_ARGUMENT_BYTES: usize = 64 * 1024;
pub const MAX_MERGE_ITEM_BYTES: usize = 64 * 1024;
pub const MAX_MERGE_FAILURES: usize = 32;
pub const MAX_MERGE_ERROR_CHARS: usize = 512;
pub const MAX_GUILDS_PER_ACCOUNT: usize = 250;
pub const MAX_CHANNELS_PER_ACCOUNT: usize = 2_000;
pub const MAX_MESSAGE_CHANNELS_PER_ACCOUNT: usize = 500;
pub const MAX_MESSAGES_PER_CHANNEL: usize = 200;
pub const MAX_MESSAGES_PER_ACCOUNT: usize = 2_000;
pub const MAX_RECIPIENTS_PER_CHANNEL: usize = 100;
pub const MAX_AGGREGATE_ITEMS: usize = 200;
pub const MAX_ACCOUNT_ID_CHARS: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum AccountRouteError {
	#[error(
		"account_id is required and must be a non-empty string of at most {MAX_ACCOUNT_ID_CHARS} characters"
	)]
	InvalidAccountId,
	#[error("unknown account slot '{0}'; refusing to use the currently selected account")]
	UnknownAccount(String),
	#[error("account registry is full ({0} slots)")]
	RegistryFull(usize),
	#[error("account snapshot is {actual} bytes; maximum is {MAX_SNAPSHOT_BYTES}")]
	SnapshotTooLarge { actual: usize },
	#[error("tool arguments must be a JSON object of at most {MAX_TOOL_ARGUMENT_BYTES} bytes")]
	InvalidArguments,
	#[error("argument account_id does not match the routed account slot")]
	AccountArgumentMismatch,
	#[error("tool '{0}' is not account-scoped by this router")]
	UnsupportedTool(String),
	#[error("tool '{tool}' requires an explicit {field} in multi-account mode")]
	MissingTarget { tool: String, field: &'static str },
	#[error("{kind} '{id}' does not belong to account slot '{account_id}'")]
	TargetOutsideAccount {
		account_id: String,
		kind: &'static str,
		id: String,
	},
	#[error("account slot '{0}' is not connected to the Discord gateway")]
	AccountOffline(String),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountSummary {
	/// Stable Serein account slot ID. This is deliberately not a Discord user ID.
	pub account_id: String,
	pub account_name: Option<String>,
	pub gateway_connected: bool,
	pub demo_mode: bool,
	pub guild_count: usize,
	pub channel_count: usize,
	pub cached_message_count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountList {
	pub count: usize,
	pub accounts: Vec<AccountSummary>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AccountGuild {
	pub account_id: String,
	#[serde(flatten)]
	pub guild: SnapshotGuild,
}

#[derive(Clone, Debug, Serialize)]
pub struct AccountChannel {
	pub account_id: String,
	#[serde(flatten)]
	pub channel: SnapshotChannel,
}

#[derive(Clone, Debug, Serialize)]
pub struct GuildDirectory {
	pub count: usize,
	pub truncated: bool,
	pub guilds: Vec<AccountGuild>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChannelDirectory {
	pub count: usize,
	pub truncated: bool,
	pub channels: Vec<AccountChannel>,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnifiedInboxItem {
	pub account_id: String,
	pub channel_name: String,
	pub recipients: Vec<SnapshotUser>,
	#[serde(flatten)]
	pub message: SnapshotMessage,
}

#[derive(Clone, Debug, Serialize)]
pub struct UnifiedInbox {
	/// Always true: this view never claims unread state or fetches messages.
	pub cached_dm_messages_only: bool,
	pub count: usize,
	pub truncated: bool,
	pub messages: Vec<UnifiedInboxItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PreparedEndpoint {
	pub account_id: String,
	pub tool_name: String,
	pub arguments: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountUiActions {
	pub account_id: String,
	/// Ordered, bounded (at most two) actions for this exact account slot.
	pub actions: Vec<UiAction>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PreparedAccountCall {
	Endpoint(PreparedEndpoint),
	Ui(AccountUiActions),
}

/// One account's already-decoded array response. Errors stay attached to their slot.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountItems {
	pub account_id: String,
	pub items: Result<Vec<Value>, String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct AccountMergeFailure {
	pub account_id: String,
	pub error: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MergedAccountItems {
	pub count: usize,
	pub truncated: bool,
	pub items: Vec<Value>,
	pub failures: Vec<AccountMergeFailure>,
}

#[derive(Debug)]
pub struct AccountRouter {
	accounts: BTreeMap<String, DiscordSnapshot>,
	max_accounts: usize,
}

impl Default for AccountRouter {
	fn default() -> Self {
		Self::new(DEFAULT_MAX_ACCOUNTS)
	}
}

impl AccountRouter {
	/// `max_accounts` is clamped to 1..=`MAX_ACCOUNTS` so every instance is bounded.
	pub fn new(max_accounts: usize) -> Self {
		Self {
			accounts: BTreeMap::new(),
			max_accounts: max_accounts.clamp(1, MAX_ACCOUNTS),
		}
	}

	pub fn len(&self) -> usize {
		self.accounts.len()
	}

	pub fn is_empty(&self) -> bool {
		self.accounts.is_empty()
	}

	/// Replaces one slot atomically. Oversized snapshots are rejected rather than
	/// silently stored without a hard byte ceiling. Collection ceilings are applied
	/// deterministically before the byte check. No live account data is accessed.
	pub fn upsert_snapshot(
		&mut self,
		account_id: impl Into<String>,
		mut snapshot: DiscordSnapshot,
	) -> Result<(), AccountRouteError> {
		let account_id = account_id.into();
		let account_id = validate_account_id(&account_id)?;
		if !self.accounts.contains_key(account_id) && self.accounts.len() >= self.max_accounts {
			return Err(AccountRouteError::RegistryFull(self.max_accounts));
		}

		// Keep snapshot.account_id as the Discord author ID used by inbox filtering;
		// the BTreeMap key above is the independent, stable Serein slot ID.
		snapshot.directory = None;
		snapshot.guilds.truncate(MAX_GUILDS_PER_ACCOUNT);
		snapshot.channels.truncate(MAX_CHANNELS_PER_ACCOUNT);
		for channel in &mut snapshot.channels {
			channel.recipients.truncate(MAX_RECIPIENTS_PER_CHANNEL);
		}

		let retained_channels = snapshot
			.ram_messages
			.keys()
			.take(MAX_MESSAGE_CHANNELS_PER_ACCOUNT)
			.cloned()
			.collect::<Vec<_>>();
		snapshot.ram_messages = std::mem::take(&mut snapshot.ram_messages)
			.into_iter()
			.filter(|(channel_id, _)| retained_channels.contains(channel_id))
			.collect();
		let mut remaining_messages = MAX_MESSAGES_PER_ACCOUNT;
		for messages in snapshot.ram_messages.values_mut() {
			messages.truncate(MAX_MESSAGES_PER_CHANNEL.min(remaining_messages));
			remaining_messages -= messages.len();
		}

		let actual = serde_json::to_vec(&snapshot)
			.map_err(|_| AccountRouteError::SnapshotTooLarge { actual: usize::MAX })?
			.len();
		if actual > MAX_SNAPSHOT_BYTES {
			return Err(AccountRouteError::SnapshotTooLarge { actual });
		}
		self.accounts.insert(account_id.to_owned(), snapshot);
		Ok(())
	}

	pub fn remove_account(&mut self, account_id: &str) -> bool {
		self.accounts.remove(account_id).is_some()
	}

	pub fn list_accounts(&self) -> AccountList {
		let accounts = self
			.accounts
			.iter()
			.map(|(account_id, snapshot)| AccountSummary {
				account_id: account_id.clone(),
				account_name: snapshot.account_name.clone(),
				gateway_connected: snapshot.gateway_connected,
				demo_mode: snapshot.demo_mode,
				guild_count: snapshot.guilds.len(),
				channel_count: snapshot.channels.len(),
				cached_message_count: snapshot.ram_messages.values().map(Vec::len).sum(),
			})
			.collect::<Vec<_>>();
		AccountList {
			count: accounts.len(),
			accounts,
		}
	}

	pub fn list_guilds(
		&self,
		account_id: Option<&str>,
		query: Option<&str>,
		limit: usize,
	) -> Result<GuildDirectory, AccountRouteError> {
		let snapshots = self.selected_snapshots(account_id)?;
		let query = normalized_query(query);
		let mut matches = Vec::new();
		for (slot, snapshot) in snapshots {
			for guild in &snapshot.guilds {
				if query
					.as_deref()
					.is_none_or(|q| guild.name.to_ascii_lowercase().contains(q) || guild.id == q)
				{
					matches.push(AccountGuild {
						account_id: slot.clone(),
						guild: guild.clone(),
					});
				}
			}
		}
		matches.sort_by(|a, b| {
			a.account_id
				.cmp(&b.account_id)
				.then_with(|| a.guild.id.cmp(&b.guild.id))
		});
		let total = matches.len();
		matches.truncate(normalize_limit(limit));
		Ok(GuildDirectory {
			count: total,
			truncated: total > matches.len(),
			guilds: matches,
		})
	}

	#[allow(clippy::too_many_arguments)]
	pub fn list_channels(
		&self,
		account_id: Option<&str>,
		guild_id: Option<&str>,
		include_dms: bool,
		kind: Option<&str>,
		query: Option<&str>,
		limit: usize,
	) -> Result<ChannelDirectory, AccountRouteError> {
		let snapshots = self.selected_snapshots(account_id)?;
		let query = normalized_query(query);
		let mut matches = Vec::new();
		for (slot, snapshot) in snapshots {
			for channel in &snapshot.channels {
				if guild_id.is_some_and(|id| channel.guild_id.as_deref() != Some(id))
					|| (guild_id.is_none() && !include_dms && channel.guild_id.is_none())
					|| kind.is_some_and(|k| !channel.kind_label.eq_ignore_ascii_case(k))
				{
					continue;
				}
				if query.as_deref().is_some_and(|q| {
					!channel.name.to_ascii_lowercase().contains(q)
						&& channel.id != q
						&& !channel
							.recipients
							.iter()
							.any(|r| r.name.to_ascii_lowercase().contains(q))
				}) {
					continue;
				}
				matches.push(AccountChannel {
					account_id: slot.clone(),
					channel: channel.clone(),
				});
			}
		}
		matches.sort_by(|a, b| {
			a.account_id
				.cmp(&b.account_id)
				.then_with(|| a.channel.guild_id.cmp(&b.channel.guild_id))
				.then_with(|| a.channel.position.cmp(&b.channel.position))
				.then_with(|| a.channel.id.cmp(&b.channel.id))
		});
		let total = matches.len();
		matches.truncate(normalize_limit(limit));
		Ok(ChannelDirectory {
			count: total,
			truncated: total > matches.len(),
			channels: matches,
		})
	}

	pub fn list_dms(
		&self,
		account_id: Option<&str>,
		query: Option<&str>,
		limit: usize,
	) -> Result<ChannelDirectory, AccountRouteError> {
		let snapshots = self.selected_snapshots(account_id)?;
		let query = normalized_query(query);
		let mut matches = Vec::new();
		for (slot, snapshot) in snapshots {
			for channel in &snapshot.channels {
				if !matches!(channel.kind, 1 | 3) {
					continue;
				}
				if query.as_deref().is_some_and(|q| {
					!channel.name.to_ascii_lowercase().contains(q)
						&& channel.id != q
						&& !channel
							.recipients
							.iter()
							.any(|r| r.name.to_ascii_lowercase().contains(q))
				}) {
					continue;
				}
				matches.push(AccountChannel {
					account_id: slot.clone(),
					channel: channel.clone(),
				});
			}
		}
		matches.sort_by(|a, b| {
			a.account_id
				.cmp(&b.account_id)
				.then_with(|| a.channel.id.cmp(&b.channel.id))
		});
		let total = matches.len();
		matches.truncate(normalize_limit(limit));
		Ok(ChannelDirectory {
			count: total,
			truncated: total > matches.len(),
			channels: matches,
		})
	}

	/// Returns recent cached DM/group-DM messages, newest snowflake first. Own
	/// messages are excluded by default. There is no unread or timestamp semantics.
	pub fn get_unified_inbox(
		&self,
		account_id: Option<&str>,
		channel_id: Option<&str>,
		query: Option<&str>,
		include_own_messages: bool,
		limit: usize,
	) -> Result<UnifiedInbox, AccountRouteError> {
		let snapshots = self.selected_snapshots(account_id)?;
		let query = normalized_query(query);
		let mut messages = Vec::new();
		for (slot, snapshot) in snapshots {
			for channel in &snapshot.channels {
				if !matches!(channel.kind, 1 | 3) || channel_id.is_some_and(|id| id != channel.id) {
					continue;
				}
				let Some(cached) = snapshot.ram_messages.get(&channel.id) else {
					continue;
				};
				for message in cached {
					if (!include_own_messages
						&& snapshot.account_id.as_deref() == Some(message.author_id.as_str()))
						|| query.as_deref().is_some_and(|q| {
							!message.content.to_ascii_lowercase().contains(q)
								&& !message.author_name.to_ascii_lowercase().contains(q)
						}) {
						continue;
					}
					messages.push(UnifiedInboxItem {
						account_id: slot.clone(),
						channel_name: channel.name.clone(),
						recipients: channel.recipients.clone(),
						message: message.clone(),
					});
				}
			}
		}
		messages.sort_by(|a, b| {
			b.message
				.id
				.len()
				.cmp(&a.message.id.len())
				.then_with(|| b.message.id.cmp(&a.message.id))
				.then_with(|| a.account_id.cmp(&b.account_id))
		});
		let total = messages.len();
		messages.truncate(normalize_limit(limit));
		Ok(UnifiedInbox {
			cached_dm_messages_only: true,
			count: total,
			truncated: total > messages.len(),
			messages,
		})
	}

	/// Prepares an exact-account call. No missing target is filled from selection.
	pub fn prepare_call(
		&self,
		account_id: &str,
		tool_name: &str,
		arguments: Value,
	) -> Result<PreparedAccountCall, AccountRouteError> {
		let account_id = validate_account_id(account_id)?;
		let snapshot = self
			.accounts
			.get(account_id)
			.ok_or_else(|| AccountRouteError::UnknownAccount(account_id.to_owned()))?;
		validate_arguments(account_id, &arguments)?;

		match tool_name {
			"focus_channel" | "open_dm_view" | "send_message" | "update_own_profile"
			| "join_invite" => self.prepare_ui(account_id, snapshot, tool_name, arguments),
			"stage_draft_reply"
				if arguments.get("mode").and_then(Value::as_str) == Some("composer") =>
			{
				self.prepare_ui(account_id, snapshot, tool_name, arguments)
			}
			"list_guilds"
			| "list_channels"
			| "list_threads_and_forums"
			| "get_channel_messages"
			| "search_cached_messages"
			| "list_roles"
			| "get_current_context"
			| "scan_for_leads"
			| "stage_draft_reply" => {
				self.validate_endpoint_targets(account_id, snapshot, tool_name, &arguments)?;
				Ok(PreparedAccountCall::Endpoint(PreparedEndpoint {
					account_id: account_id.to_owned(),
					tool_name: tool_name.to_owned(),
					arguments,
				}))
			}
			other => Err(AccountRouteError::UnsupportedTool(other.to_owned())),
		}
	}

	fn selected_snapshots(
		&self,
		account_id: Option<&str>,
	) -> Result<Vec<(&String, &DiscordSnapshot)>, AccountRouteError> {
		match account_id {
			Some(id) => {
				let id = validate_account_id(id)?;
				let (slot, snapshot) = self
					.accounts
					.get_key_value(id)
					.ok_or_else(|| AccountRouteError::UnknownAccount(id.to_owned()))?;
				Ok(vec![(slot, snapshot)])
			}
			None => Ok(self.accounts.iter().collect()),
		}
	}

	fn validate_endpoint_targets(
		&self,
		slot: &str,
		snapshot: &DiscordSnapshot,
		tool_name: &str,
		arguments: &Value,
	) -> Result<(), AccountRouteError> {
		if matches!(
			tool_name,
			"list_channels"
				| "list_threads_and_forums"
				| "list_roles"
				| "search_cached_messages"
				| "scan_for_leads"
		) && let Some(guild_id) = required_string(arguments, "guild_id")
		{
			require_guild(slot, snapshot, guild_id)?;
		}
		if matches!(tool_name, "get_channel_messages") {
			let channel_id = required_string(arguments, "channel_id").ok_or_else(|| {
				AccountRouteError::MissingTarget {
					tool: tool_name.to_owned(),
					field: "channel_id",
				}
			})?;
			require_channel(slot, snapshot, channel_id)?;
		}
		if matches!(tool_name, "search_cached_messages" | "scan_for_leads")
			&& let Some(channel_id) = required_string(arguments, "channel_id")
		{
			require_channel(slot, snapshot, channel_id)?;
		}
		Ok(())
	}

	fn prepare_ui(
		&self,
		account_id: &str,
		snapshot: &DiscordSnapshot,
		tool_name: &str,
		arguments: Value,
	) -> Result<PreparedAccountCall, AccountRouteError> {
		let actions = match tool_name {
			"focus_channel" => {
				let channel_id = required_target(account_id, snapshot, tool_name, &arguments)?;
				vec![UiAction::FocusChannel {
					channel_id: channel_id.to_owned(),
					message_id: required_string(&arguments, "message_id").map(str::to_owned),
				}]
			}
			"open_dm_view" => {
				let user_id = required_string(&arguments, "user_id").ok_or_else(|| {
					AccountRouteError::MissingTarget {
						tool: tool_name.to_owned(),
						field: "user_id",
					}
				})?;
				vec![UiAction::OpenDmView {
					user_id: user_id.to_owned(),
				}]
			}
			"send_message" => {
				if !snapshot.gateway_connected {
					return Err(AccountRouteError::AccountOffline(account_id.to_owned()));
				}
				let channel_id = required_target(account_id, snapshot, tool_name, &arguments)?;
				let content = required_string(&arguments, "content").ok_or_else(|| {
					AccountRouteError::MissingTarget {
						tool: tool_name.to_owned(),
						field: "content",
					}
				})?;
				vec![UiAction::SendMessage {
					channel_id: channel_id.to_owned(),
					content: content.to_owned(),
				}]
			}
			"stage_draft_reply" => {
				let channel_id = required_target(account_id, snapshot, tool_name, &arguments)?;
				let content = required_string(&arguments, "content").ok_or_else(|| {
					AccountRouteError::MissingTarget {
						tool: tool_name.to_owned(),
						field: "content",
					}
				})?;
				vec![
					UiAction::LoadDraftIntoComposer {
						channel_id: channel_id.to_owned(),
						content: content.to_owned(),
						focus_channel: arguments
							.get("focus_channel")
							.and_then(Value::as_bool)
							.unwrap_or(true),
					},
					UiAction::RefreshSalesPanel,
				]
			}
			"update_own_profile" => {
				let request = serde_json::from_value(arguments)
					.map_err(|_| AccountRouteError::InvalidArguments)?;
				vec![UiAction::UpdateOwnProfile(request)]
			}
			"join_invite" => {
				let code = required_string(&arguments, "code").ok_or_else(|| {
					AccountRouteError::MissingTarget {
						tool: tool_name.to_owned(),
						field: "code",
					}
				})?;
				vec![UiAction::JoinInvite {
					code: code.to_owned(),
				}]
			}
			_ => return Err(AccountRouteError::UnsupportedTool(tool_name.to_owned())),
		};
		Ok(PreparedAccountCall::Ui(AccountUiActions {
			account_id: account_id.to_owned(),
			actions,
		}))
	}
}

/// Merges already-decoded per-account arrays. Every emitted object gets its
/// `account_id` from the trusted route, overwriting any payload-supplied value.
/// Non-object items become account-attributed failures instead of passing through.
pub fn merge_account_item_arrays(
	responses: impl IntoIterator<Item = AccountItems>,
	limit: usize,
) -> MergedAccountItems {
	let limit = normalize_limit(limit);
	let mut items = Vec::with_capacity(limit);
	let mut failures = Vec::new();
	let mut truncated = false;
	for (index, response) in responses.into_iter().enumerate() {
		if index >= MAX_ACCOUNTS {
			truncated = true;
			break;
		}
		let AccountItems {
			account_id,
			items: response_items,
		} = response;
		let mut record_failure = |error: String| {
			if failures.len() < MAX_MERGE_FAILURES {
				failures.push(AccountMergeFailure {
					account_id: account_id.clone(),
					error: error.chars().take(MAX_MERGE_ERROR_CHARS).collect(),
				});
			} else {
				truncated = true;
			}
		};
		match response_items {
			Err(error) => record_failure(error),
			Ok(values) => {
				for value in values {
					if items.len() >= limit {
						truncated = true;
						break;
					}
					match value {
						Value::Object(mut object)
							if serde_json::to_vec(&object)
								.is_ok_and(|bytes| bytes.len() <= MAX_MERGE_ITEM_BYTES) =>
						{
							object
								.insert("account_id".to_owned(), Value::String(account_id.clone()));
							items.push(Value::Object(object));
						}
						Value::Object(_) => {
							record_failure(format!(
								"array item exceeded {MAX_MERGE_ITEM_BYTES} bytes"
							));
						}
						_ => record_failure("array item was not an object".to_owned()),
					}
				}
			}
		}
	}
	MergedAccountItems {
		count: items.len(),
		truncated,
		items,
		failures,
	}
}

fn validate_account_id(account_id: &str) -> Result<&str, AccountRouteError> {
	let id = account_id.trim();
	if id.is_empty() || id.chars().count() > MAX_ACCOUNT_ID_CHARS {
		Err(AccountRouteError::InvalidAccountId)
	} else {
		Ok(id)
	}
}

fn validate_arguments(account_id: &str, arguments: &Value) -> Result<(), AccountRouteError> {
	if !arguments.is_object()
		|| serde_json::to_vec(arguments).map_or(true, |bytes| bytes.len() > MAX_TOOL_ARGUMENT_BYTES)
	{
		return Err(AccountRouteError::InvalidArguments);
	}
	if arguments
		.get("account_id")
		.and_then(Value::as_str)
		.is_some_and(|id| id != account_id)
	{
		return Err(AccountRouteError::AccountArgumentMismatch);
	}
	Ok(())
}

fn required_string<'a>(arguments: &'a Value, field: &str) -> Option<&'a str> {
	arguments
		.get(field)
		.and_then(Value::as_str)
		.map(str::trim)
		.filter(|s| !s.is_empty())
}

fn require_channel<'a>(
	account_id: &str,
	snapshot: &'a DiscordSnapshot,
	channel_id: &str,
) -> Result<&'a SnapshotChannel, AccountRouteError> {
	snapshot
		.channel_by_id(channel_id)
		.ok_or_else(|| AccountRouteError::TargetOutsideAccount {
			account_id: account_id.to_owned(),
			kind: "channel",
			id: channel_id.to_owned(),
		})
}

fn require_guild(
	account_id: &str,
	snapshot: &DiscordSnapshot,
	guild_id: &str,
) -> Result<(), AccountRouteError> {
	if snapshot.guilds.iter().any(|guild| guild.id == guild_id) {
		Ok(())
	} else {
		Err(AccountRouteError::TargetOutsideAccount {
			account_id: account_id.to_owned(),
			kind: "guild",
			id: guild_id.to_owned(),
		})
	}
}

fn required_target<'a>(
	account_id: &str,
	snapshot: &'a DiscordSnapshot,
	tool_name: &str,
	arguments: &Value,
) -> Result<&'a str, AccountRouteError> {
	let channel_id = required_string(arguments, "channel_id").ok_or_else(|| {
		AccountRouteError::MissingTarget {
			tool: tool_name.to_owned(),
			field: "channel_id",
		}
	})?;
	require_channel(account_id, snapshot, channel_id).map(|channel| channel.id.as_str())
}

fn normalized_query(query: Option<&str>) -> Option<String> {
	query
		.map(str::trim)
		.filter(|q| !q.is_empty())
		.map(str::to_ascii_lowercase)
}

fn normalize_limit(limit: usize) -> usize {
	limit.clamp(1, MAX_AGGREGATE_ITEMS)
}

#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;
	use std::collections::BTreeMap;

	fn user(id: &str, name: &str) -> SnapshotUser {
		SnapshotUser {
			id: id.into(),
			name: name.into(),
			is_bot: false,
		}
	}

	fn channel(id: &str, guild_id: Option<&str>, kind: u8, name: &str) -> SnapshotChannel {
		SnapshotChannel {
			id: id.into(),
			guild_id: guild_id.map(str::to_owned),
			name: name.into(),
			kind,
			kind_label: match kind {
				1 => "dm",
				3 => "group_dm",
				_ => "text",
			}
			.into(),
			recipients: if matches!(kind, 1 | 3) {
				vec![user("person", "Recipient")]
			} else {
				vec![]
			},
			..Default::default()
		}
	}

	fn message(id: &str, channel_id: &str, author_id: &str, content: &str) -> SnapshotMessage {
		SnapshotMessage {
			id: id.into(),
			channel_id: channel_id.into(),
			author_id: author_id.into(),
			author_name: format!("author-{author_id}"),
			content: content.into(),
			..Default::default()
		}
	}

	fn snapshot(slot: &str) -> DiscordSnapshot {
		let guild = SnapshotGuild {
			id: format!("guild-{slot}"),
			name: format!("Guild {slot}"),
			channel_count: 1,
		};
		let guild_channel = channel(&format!("text-{slot}"), Some(&guild.id), 0, "general");
		let dm = channel(&format!("dm-{slot}"), None, 1, "direct");
		let group = channel(&format!("group-{slot}"), None, 3, "group");
		let mut ram_messages = BTreeMap::new();
		ram_messages.insert(
			dm.id.clone(),
			vec![
				message("90", &dm.id, "other", "older inbound"),
				message("100", &dm.id, "other", "newest inbound"),
				message("101", &dm.id, &format!("discord-{slot}"), "own reply"),
			],
		);
		ram_messages.insert(
			group.id.clone(),
			vec![message("102", &group.id, "other", "group inbound")],
		);
		ram_messages.insert(
			guild_channel.id.clone(),
			vec![message("103", &guild_channel.id, "other", "not a dm")],
		);
		DiscordSnapshot {
			account_id: Some(format!("discord-{slot}")),
			account_name: Some(format!("Account {slot}")),
			gateway_connected: true,
			guilds: vec![guild],
			channels: vec![guild_channel, dm, group],
			ram_messages,
			..Default::default()
		}
	}

	fn router() -> AccountRouter {
		let mut router = AccountRouter::default();
		router
			.upsert_snapshot("slot-b", snapshot("slot-b"))
			.unwrap();
		router
			.upsert_snapshot("slot-a", snapshot("slot-a"))
			.unwrap();
		router
	}

	#[test]
	fn accounts_and_directories_are_bounded_sorted_and_account_attributed() {
		let router = router();
		let accounts = router.list_accounts();
		assert_eq!(accounts.count, 2);
		assert_eq!(accounts.accounts[0].account_id, "slot-a");
		assert_eq!(accounts.accounts[0].cached_message_count, 5);

		let guilds = router.list_guilds(None, None, 200).unwrap();
		assert_eq!(guilds.count, 2);
		assert!(
			guilds
				.guilds
				.iter()
				.all(|item| item.account_id.starts_with("slot-"))
		);

		let channels = router
			.list_channels(None, None, true, None, None, 200)
			.unwrap();
		assert_eq!(channels.count, 6);
		assert!(
			channels
				.channels
				.iter()
				.all(|item| !item.account_id.is_empty())
		);
		assert_eq!(
			router
				.list_channels(Some("slot-a"), None, true, None, None, 200)
				.unwrap()
				.count,
			3
		);
		assert_eq!(router.list_dms(None, None, 200).unwrap().count, 4);
		assert!(
			router
				.list_dms(None, None, 200)
				.unwrap()
				.channels
				.iter()
				.all(|item| matches!(item.channel.kind, 1 | 3))
		);

		let capped = router
			.list_channels(None, None, true, None, None, 2)
			.unwrap();
		assert_eq!(capped.count, 6);
		assert_eq!(capped.channels.len(), 2);
		assert!(capped.truncated);
		assert_eq!(
			router
				.list_channels(None, None, true, None, None, usize::MAX)
				.unwrap()
				.channels
				.len(),
			6
		);
	}

	#[test]
	fn inbox_is_cached_dm_only_excludes_own_and_sorts_newest_first() {
		let router = router();
		let inbox = router
			.get_unified_inbox(None, None, None, false, 200)
			.unwrap();
		assert!(inbox.cached_dm_messages_only);
		assert_eq!(inbox.count, 6);
		assert!(inbox.messages.iter().all(|item| matches!(item.message.channel_id.as_str(), id if id.starts_with("dm-") || id.starts_with("group-"))));
		assert!(
			inbox
				.messages
				.iter()
				.all(|item| item.message.author_id != item.account_id)
		);
		assert_eq!(inbox.messages[0].message.id, "102");

		let own = router
			.get_unified_inbox(Some("slot-a"), Some("dm-slot-a"), None, true, 200)
			.unwrap();
		assert_eq!(own.count, 3);
		let query = router
			.get_unified_inbox(None, None, Some("newest"), false, 200)
			.unwrap();
		assert_eq!(query.count, 2);
		let capped = router
			.get_unified_inbox(None, None, None, false, 1)
			.unwrap();
		assert_eq!(capped.messages.len(), 1);
		assert!(capped.truncated);
	}

	#[test]
	fn registry_replaces_only_the_named_slot_and_enforces_capacity() {
		let mut router = AccountRouter::new(1);
		router
			.upsert_snapshot("slot-a", snapshot("slot-a"))
			.unwrap();
		assert!(matches!(
			router.upsert_snapshot("slot-b", snapshot("slot-b")),
			Err(AccountRouteError::RegistryFull(1))
		));
		let mut replacement = snapshot("slot-a");
		replacement.account_name = Some("replacement".into());
		router.upsert_snapshot("slot-a", replacement).unwrap();
		assert_eq!(router.len(), 1);
		assert_eq!(
			router.list_accounts().accounts[0].account_name.as_deref(),
			Some("replacement")
		);
		assert!(router.remove_account("slot-a"));
		assert!(router.is_empty());
		assert!(matches!(
			router.list_guilds(Some("slot-a"), None, 10),
			Err(AccountRouteError::UnknownAccount(_))
		));
	}

	#[test]
	fn endpoint_routing_never_falls_back_or_accepts_cross_account_targets() {
		let router = router();
		assert!(matches!(
			router.prepare_call("", "list_guilds", json!({})),
			Err(AccountRouteError::InvalidAccountId)
		));
		assert!(matches!(
			router.prepare_call("current", "list_guilds", json!({})),
			Err(AccountRouteError::UnknownAccount(_))
		));
		assert!(matches!(
			router.prepare_call("slot-a", "get_channel_messages", json!({"limit": 5})),
			Err(AccountRouteError::MissingTarget { .. })
		));
		assert!(matches!(
			router.prepare_call(
				"slot-a",
				"get_channel_messages",
				json!({"channel_id": "text-slot-b"})
			),
			Err(AccountRouteError::TargetOutsideAccount { .. })
		));
		assert!(matches!(
			router.prepare_call("slot-a", "list_roles", json!({"guild_id": "guild-slot-b"})),
			Err(AccountRouteError::TargetOutsideAccount { .. })
		));
		assert!(matches!(
			router.prepare_call(
				"slot-a",
				"send_message",
				json!({"channel_id": "text-slot-a", "content": "x", "account_id": "slot-b"})
			),
			Err(AccountRouteError::AccountArgumentMismatch)
		));

		let prepared = router
			.prepare_call(
				"slot-a",
				"search_cached_messages",
				json!({"channel_id": "text-slot-a", "query": "hello", "limit": 4}),
			)
			.unwrap();
		let PreparedAccountCall::Endpoint(endpoint) = prepared else {
			panic!("expected endpoint")
		};
		assert_eq!(endpoint.account_id, "slot-a");
		assert_eq!(endpoint.arguments["channel_id"], "text-slot-a");
		assert_eq!(endpoint.arguments["limit"], 4);
	}

	#[test]
	fn ui_routes_keep_slot_and_exact_payload_without_selection_defaults() {
		let router = router();
		let focus = router
			.prepare_call(
				"slot-b",
				"focus_channel",
				json!({"channel_id": "text-slot-b", "message_id": "99"}),
			)
			.unwrap();
		assert_eq!(
			focus,
			PreparedAccountCall::Ui(AccountUiActions {
				account_id: "slot-b".into(),
				actions: vec![UiAction::FocusChannel {
					channel_id: "text-slot-b".into(),
					message_id: Some("99".into())
				}],
			})
		);
		assert!(matches!(
			router.prepare_call(
				"slot-a",
				"focus_channel",
				json!({"channel_id": "text-slot-b"})
			),
			Err(AccountRouteError::TargetOutsideAccount { .. })
		));
		assert!(matches!(
			router.prepare_call("slot-a", "send_message", json!({"content": "hello"})),
			Err(AccountRouteError::MissingTarget { .. })
		));

		let send = router
			.prepare_call(
				"slot-a",
				"send_message",
				json!({"channel_id": "text-slot-a", "content": "hello"}),
			)
			.unwrap();
		assert_eq!(
			send,
			PreparedAccountCall::Ui(AccountUiActions {
				account_id: "slot-a".into(),
				actions: vec![UiAction::SendMessage {
					channel_id: "text-slot-a".into(),
					content: "hello".into()
				}],
			})
		);
		let draft = router
			.prepare_call(
				"slot-a",
				"stage_draft_reply",
				json!({"channel_id": "text-slot-a", "content": "draft", "mode": "composer"}),
			)
			.unwrap();
		let PreparedAccountCall::Ui(actions) = draft else {
			panic!("expected UI actions")
		};
		assert_eq!(actions.account_id, "slot-a");
		assert_eq!(actions.actions.len(), 2);
	}

	#[test]
	fn merge_overwrites_spoofed_account_ids_and_retains_failures() {
		let merged = merge_account_item_arrays(
			vec![
				AccountItems {
					account_id: "slot-c".into(),
					items: Ok(vec![json!("invalid")]),
				},
				AccountItems {
					account_id: "slot-a".into(),
					items: Ok(vec![json!({"id": "same", "account_id": "spoofed"})]),
				},
				AccountItems {
					account_id: "slot-b".into(),
					items: Ok(vec![json!({"id": "same"})]),
				},
				AccountItems {
					account_id: "slot-d".into(),
					items: Err("offline".into()),
				},
			],
			2,
		);
		assert_eq!(merged.count, 2);
		assert_eq!(merged.items[0]["account_id"], "slot-a");
		assert_eq!(merged.items[1]["account_id"], "slot-b");
		assert_eq!(merged.failures.len(), 2);
		assert_eq!(merged.failures[0].account_id, "slot-c");
		assert_eq!(merged.failures[1].account_id, "slot-d");

		let capped = merge_account_item_arrays(
			vec![AccountItems {
				account_id: "slot-a".into(),
				items: Ok(vec![json!({"id": 1}), json!({"id": 2})]),
			}],
			1,
		);
		assert!(capped.truncated);
		assert_eq!(capped.items.len(), 1);
	}

	#[test]
	fn oversized_arguments_and_invalid_json_shapes_fail_before_dispatch() {
		let router = router();
		assert!(matches!(
			router.prepare_call("slot-a", "list_guilds", json!([])),
			Err(AccountRouteError::InvalidArguments)
		));
		let oversized = json!({"query": "x".repeat(MAX_TOOL_ARGUMENT_BYTES + 1)});
		assert!(matches!(
			router.prepare_call("slot-a", "list_guilds", oversized),
			Err(AccountRouteError::InvalidArguments)
		));
		assert!(matches!(
			router.prepare_call("slot-a", "list_leads", json!({})),
			Err(AccountRouteError::UnsupportedTool(_))
		));
	}
}
