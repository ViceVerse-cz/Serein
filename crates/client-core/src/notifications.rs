//! Bounded session activity; badge counts never use snowflake subtraction.
use crate::{MAX_NAV, State};
use model::{Id, Message};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const MAX_OBSERVED: usize = 4096;
const MAX_OBSERVED_BYTES: usize = 128 * 1024;
const MAX_NOTIFICATIONS: usize = 32;
const MAX_NOTIFICATION_BYTES: usize = 16 * 1024;
const MAX_SETTINGS_BYTES: usize = 32 * 1024 * 1024;

/// A bounded, session-only Inbox page. Counts have the same limits as rail badges.
pub const INBOX_PAGE_SIZE: usize = 50;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InboxFilter {
	#[default]
	Unread,
	Mentions,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InboxCursor(Id, Id);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboxRow {
	pub channel: Id,
	pub mention_count: u32,
	pub target: Option<Id>,
}

#[derive(Default)]
pub struct InboxPage {
	pub rows: Vec<InboxRow>,
	pub next: Option<InboxCursor>,
}

pub struct Notification {
	pub channel: Id,
	pub message: Id,
	pub sender: String,
	pub preview: String,
	pub avatar_key: String,
	/// The account owner is mentioned by ID; notification admission matches on it.
	direct: bool,
	/// The message came from a direct or group conversation rather than a server.
	conversation: bool,
	everyone: bool,
	roles: Vec<Id>,
}
impl Notification {
	/// Whether the message came from a direct or group conversation.
	pub fn is_direct(&self) -> bool {
		self.conversation
	}
	fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.roles.capacity() * size_of::<Id>()
			+ self.sender.capacity()
			+ self.preview.capacity()
			+ self.avatar_key.capacity()
	}
}

fn alert_text(text: &str, chars: usize, bytes: usize) -> String {
	let mut output = String::new();
	for character in text.chars().take(chars) {
		let character = if character.is_control() || character.is_whitespace() {
			' '
		} else {
			character
		};
		if output.len() + character.len_utf8() > bytes {
			break;
		}
		output.push(character);
	}
	output.trim().to_owned()
}
#[derive(Default)]
pub(crate) struct Activity {
	counts: BTreeMap<Id, u32>,
	high_water: BTreeMap<Id, Id>,
	observed_counts: BTreeMap<Id, (u32, u32)>,
	/// Channel, message, local mention, service coverage, and proven service contribution at creation.
	observed: VecDeque<(Id, Id, bool, bool, bool)>,
	notifications: VecDeque<Notification>,
}
impl Activity {
	pub(crate) fn clear_notifications(&mut self) {
		self.notifications.clear();
	}
	pub(crate) fn forget(&mut self, channel: Id) {
		self.high_water.remove(&channel);
		self.revoke(channel);
	}
	fn revoke(&mut self, channel: Id) {
		self.counts.remove(&channel);
		self.observed_counts.remove(&channel);
		self.observed.retain(|(c, ..)| *c != channel);
		self.notifications.retain(|n| n.channel != channel);
	}
	pub(crate) fn delete(&mut self, channel: Id, message: Id) {
		self.observed
			.retain(|(c, id, ..)| (*c, *id) != (channel, message));
		self.notifications
			.retain(|n| (n.channel, n.message) != (channel, message));
		if self.observed_counts.contains_key(&channel) {
			self.recount(channel);
		}
	}
	pub(crate) fn observe_latest(&mut self, channel: Id, message: Id) {
		let latest = self.high_water.entry(channel).or_insert(message);
		*latest = (*latest).max(message);
	}
	pub(crate) fn set_count(&mut self, channel: Id, count: u32) {
		self.counts.insert(channel, count);
	}
	/// Prune read observations/alerts and count only proven service contributions removed.
	fn retain_unread(&mut self, channel: Id, message: Option<Id>) -> u32 {
		let mut acknowledged = 0;
		self.observed
			.retain(|(c, id, _, covered, service_mention)| {
				let keep = *c != channel || message.is_none_or(|read| *id > read);
				if !keep && *covered && *service_mention {
					acknowledged += 1;
				}
				keep
			});
		self.notifications
			.retain(|n| n.channel != channel || message.is_none_or(|read| n.message > read));
		acknowledged
	}

	/// HTTP success removes known acknowledged mentions without discarding unknown service
	/// activity. The monotonic high water prevents stale latest metadata clearing the baseline.
	pub(crate) fn ack_local(&mut self, channel: Id, message: Id, latest: Option<Id>) {
		let acknowledged = self.retain_unread(channel, Some(message));
		if let Some(count) = self.counts.get_mut(&channel) {
			*count = count.saturating_sub(acknowledged);
		}
		let latest = latest.max(self.high_water.get(&channel).copied());
		if latest.is_some_and(|latest| latest <= message) {
			self.counts.remove(&channel);
		}
		self.recount(channel);
	}

	/// Apply a Gateway count while retaining bounded per-message evidence for later local reads.
	pub(crate) fn ack(&mut self, channel: Id, message: Option<Id>, count: Option<u32>) {
		self.retain_unread(channel, message);
		// The service count includes messages after this ACK. Avoid counting those twice.
		if let Some(count) = count {
			self.counts.insert(channel, count);
			for (c, _, _, covered, _) in &mut self.observed {
				if *c == channel {
					*covered = true;
				}
			}
		} else {
			// Without a refreshed service count, only retained observed messages are countable.
			self.counts.remove(&channel);
			for (c, _, _, covered, _) in &mut self.observed {
				if *c == channel {
					*covered = false;
				}
			}
		}
		self.recount(channel);
	}
	/// Count only activity not already represented by the current service baseline.
	fn recount(&mut self, channel: Id) {
		let mut counts = (0, 0);
		for (c, _, mention, covered, _) in &self.observed {
			if *c == channel && !covered {
				counts.0 += 1;
				counts.1 += u32::from(*mention);
			}
		}
		if counts.0 == 0 {
			self.observed_counts.remove(&channel);
		} else {
			self.observed_counts.insert(channel, counts);
		}
	}
	fn count(&self, channel: Id, mentions_only: bool) -> u32 {
		let counts = self
			.observed_counts
			.get(&channel)
			.copied()
			.unwrap_or_default();
		self.counts
			.get(&channel)
			.copied()
			.unwrap_or(0)
			.saturating_add(if mentions_only { counts.1 } else { counts.0 })
	}
}

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Setting {
	/// True only after a validated full settings row or complete snapshot fallback.
	pub overrides_known: bool,
	pub mute_until: Option<i64>,
	pub guild: Option<Id>,
	pub muted: Option<bool>,
	pub level: Option<u8>,
	pub suppress_everyone: Option<bool>,
	pub suppress_roles: Option<bool>,
	pub hide_muted_channels: Option<bool>,
	pub channels: Vec<(Id, Option<bool>, Option<u8>)>,
	pub channel_mute_until: Vec<(Id, i64)>,
	/// Guild settings flags; unknown until a full settings row is admitted.
	pub flags: Option<u32>,
	/// Known channel override flags, sorted by channel ID; absent rows are 0 when known.
	pub channel_flags: Vec<(Id, u32)>,
}
impl Setting {
	fn muted(&self) -> Option<bool> {
		if self.muted == Some(true)
			&& self
				.mute_until
				.is_some_and(|until| until <= State::permission_time())
		{
			Some(false)
		} else {
			self.muted
		}
	}
	pub(crate) fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.channels.capacity() * size_of::<(Id, Option<bool>, Option<u8>)>()
			+ self.channel_mute_until.capacity() * size_of::<(Id, i64)>()
			+ self.channel_flags.capacity() * size_of::<(Id, u32)>()
	}
	/// Flags for one channel override, when this row's overrides are known.
	pub(crate) fn channel_flags(&self, channel: Id) -> Option<u32> {
		match self
			.channel_flags
			.binary_search_by_key(&channel, |(id, _)| *id)
		{
			Ok(index) => Some(self.channel_flags[index].1),
			Err(_) => self.overrides_known.then_some(0),
		}
	}
	fn mute_expired(&self, channel: Id) -> bool {
		self.channel_mute_until
			.iter()
			.any(|(id, until)| *id == channel && *until <= State::permission_time())
	}
}
pub enum Event {
	Settings {
		entries: Vec<Setting>,
		replace: bool,
	},
	Presence(Option<bool>), // Some(true) means at least one session is DND.
	Invalidate,
}
impl Event {
	pub fn bytes(&self) -> usize {
		match self {
			Self::Settings { entries, .. } => {
				entries.capacity() * size_of::<Setting>()
					+ entries
						.iter()
						.map(|e| {
							e.channels.capacity() * size_of::<(Id, Option<bool>, Option<u8>)>()
								+ e.channel_mute_until.capacity() * size_of::<(Id, i64)>()
								+ e.channel_flags.capacity() * size_of::<(Id, u32)>()
						})
						.sum::<usize>()
			}
			_ => 0,
		}
	}
}
#[derive(Default)]
pub struct Preferences {
	complete: bool,
	settings: BTreeMap<Option<Id>, Setting>,
	dnd: Option<bool>,
}
impl Preferences {
	/// Every stored row, plus whether they came from a complete snapshot.
	pub(crate) fn export(&self) -> (Vec<Setting>, bool) {
		(self.settings.values().cloned().collect(), self.complete)
	}
	// Only the empty synthesized fallback is cloned; resident override vectors stay in place.
	fn initial_guild_setting(&self, guild: Id) -> Setting {
		if self.settings.contains_key(&Some(guild)) {
			Setting::default()
		} else {
			self.setting(Some(guild)).cloned().unwrap_or_default()
		}
	}
	pub(crate) fn setting(&self, guild: Option<Id>) -> Option<&Setting> {
		static DEFAULT_GUILD: Setting = Setting {
			overrides_known: true,
			guild: None,
			muted: Some(false),
			level: Some(3),
			mute_until: None,
			suppress_everyone: Some(false),
			suppress_roles: Some(false),
			hide_muted_channels: Some(false),
			channels: Vec::new(),
			channel_mute_until: Vec::new(),
			flags: Some(0),
			channel_flags: Vec::new(),
		};
		self.settings
			.get(&guild)
			.or_else(|| (self.complete && guild.is_some()).then_some(&DEFAULT_GUILD))
	}
}
impl State {
	pub fn server_notification_settings(
		&self,
		guild: Id,
	) -> crate::server_actions::NotificationOptions {
		let Some(setting) = self.notification_preferences.setting(Some(guild)) else {
			return Default::default();
		};
		crate::server_actions::NotificationOptions {
			level: setting.level.filter(|level| *level <= 3),
			muted: setting.muted(),
			suppress_everyone: setting.suppress_everyone,
			suppress_roles: setting.suppress_roles,
		}
	}
	pub(crate) fn confirm_server_notifications(
		&mut self,
		guild: Id,
		options: crate::server_actions::NotificationOptions,
	) -> Result<(), &'static str> {
		let initial = self.notification_preferences.initial_guild_setting(guild);
		let preferences = &mut self.notification_preferences;
		if !preferences.settings.contains_key(&Some(guild)) && preferences.settings.len() >= MAX_NAV
		{
			return Err("Notification settings exceed safe capacity");
		}
		let setting = preferences.settings.entry(Some(guild)).or_insert(Setting {
			guild: Some(guild),
			..initial
		});
		if let Some(level) = options.level {
			setting.level = Some(level);
		}
		if let Some(muted) = options.muted {
			setting.muted = Some(muted);
			setting.mute_until = None;
		}
		if let Some(suppress) = options.suppress_everyone {
			setting.suppress_everyone = Some(suppress);
		}
		if let Some(suppress) = options.suppress_roles {
			setting.suppress_roles = Some(suppress);
		}
		self.read_state.activity.clear_notifications();
		self.check_notification_capacity()
	}
	pub(crate) fn invalidate_startup_preferences(&mut self, settings: bool, sessions: bool) {
		if settings {
			self.notification_preferences.settings.clear();
			self.notification_preferences.complete = false;
		}
		if sessions {
			self.notification_preferences.dnd = None;
		}
		self.read_state.activity.clear_notifications();
	}
	fn check_notification_capacity(&mut self) -> Result<(), &'static str> {
		let settings = &self.notification_preferences.settings;
		if settings.len() > MAX_NAV
			|| settings
				.values()
				.map(|setting| setting.bytes() + 64)
				.sum::<usize>()
				> MAX_SETTINGS_BYTES
		{
			self.notification_preferences.settings.clear();
			self.notification_preferences.complete = false;
			self.startup_warnings.notifications = true;
			self.read_state.activity.clear_notifications();
			return Err("Notification settings exceed safe byte capacity");
		}
		Ok(())
	}
	/// Threads count only while joined, active and not muted through their membership at
	/// `now` (Unix milliseconds), and forums only through their new posts; retained read
	/// history of a left or unjoined thread does not light the server.
	pub fn lights_guild_rail(&self, channel: &model::Channel, now: i64) -> bool {
		let unread = match channel.kind {
			2 => false,
			15 | 16 => self.forum_latest_unseen(channel),
			10..=12 => {
				self.post_lights_forum(channel)
					|| (self.thread_joined(channel)
						&& !self
							.thread_member(channel.id)
							.is_some_and(|member| member.muted_at(now))
						&& self.channel_unread(channel) == Some(true))
			}
			_ => self.channel_unread(channel) == Some(true),
		};
		// Channels removed from the opt-in channel list do not light the server; mentions still
		// count through the separate mention badge.
		unread && !self.muted_for_guild_rail(channel) && self.channel_listed(channel)
	}

	pub fn muted_for_guild_rail(&self, channel: &model::Channel) -> bool {
		let Some(guild) = channel.guild else {
			return false;
		};
		if self
			.notification_preferences
			.setting(Some(guild))
			.is_some_and(|setting| setting.muted() == Some(true))
			|| self
				.thread_member(channel.id)
				.is_some_and(|member| member.muted_at(Self::permission_time() * 1_000))
		{
			return true;
		}
		let mut current = Some(channel.id);
		for _ in 0..8 {
			let Some(id) = current else {
				break;
			};
			if self.guild_channel_muted(id) == Some(true) {
				return true;
			}
			current = self
				.channel(id)
				.and_then(|c| c.parent_id.filter(|p| *p != id));
		}
		false
	}
	pub fn guild_channel_muted(&self, channel: Id) -> Option<bool> {
		let guild = self.channel(channel)?.guild?;
		let setting = self.notification_preferences.setting(Some(guild));
		let muted = setting.and_then(|s| {
			s.channels
				.iter()
				.find(|(id, ..)| *id == channel)
				.and_then(|(_, muted, _)| *muted)
		});
		if muted == Some(true) && setting.is_some_and(|s| s.mute_expired(channel)) {
			return Some(false);
		}
		muted.or_else(|| (self.demo || setting.is_some()).then_some(false))
	}
	pub fn channel_notification_level(&self, channel: Id) -> Option<u8> {
		let guild = self.channel(channel)?.guild?;
		let setting = self.notification_preferences.setting(Some(guild))?;
		setting
			.channels
			.iter()
			.find(|(id, ..)| *id == channel)
			.and_then(|(_, _, level)| *level)
			.or(Some(3))
	}
	pub(crate) fn confirm_channel_mute_timer(
		&mut self,
		channel: Id,
		muted: Option<bool>,
		until: Option<i64>,
	) -> Result<(), &'static str> {
		let Some(guild) = self.channel(channel).and_then(|c| c.guild) else {
			return Ok(());
		};
		let Some(setting) = self.notification_preferences.settings.get_mut(&Some(guild)) else {
			return Ok(());
		};
		setting.channel_mute_until.retain(|(id, _)| *id != channel);
		if muted == Some(true)
			&& let Some(until) = until
		{
			if setting.channel_mute_until.len() >= MAX_NAV {
				return Err("Mute timers exceed safe capacity");
			}
			setting.channel_mute_until.push((channel, until));
		}
		self.check_notification_capacity()
	}
	pub(crate) fn confirm_channel_preferences(
		&mut self,
		guild: Id,
		channel: Id,
		muted: Option<bool>,
		level: Option<u8>,
	) -> Result<(), &'static str> {
		let initial = self.notification_preferences.initial_guild_setting(guild);
		let preferences = &mut self.notification_preferences;
		let existing = preferences.settings.get(&Some(guild));
		if existing.is_none() && preferences.settings.len() >= MAX_NAV {
			return Err("Notification settings exceed safe capacity");
		}
		if !existing.is_some_and(|s| s.channels.iter().any(|(id, ..)| *id == channel))
			&& preferences
				.settings
				.values()
				.map(|s| s.channels.len())
				.sum::<usize>()
				>= MAX_NAV
		{
			return Err("Notification settings exceed safe capacity");
		}
		let setting = preferences
			.settings
			.entry(Some(guild))
			.or_insert_with(|| Setting {
				guild: Some(guild),
				..initial
			});
		if let Some((_, m, l)) = setting.channels.iter_mut().find(|(id, ..)| *id == channel) {
			if muted.is_some() {
				*m = muted;
			}
			if level.is_some() {
				*l = level;
			}
		} else {
			setting.channels.push((
				channel,
				muted.or(setting.overrides_known.then_some(false)),
				level.or(setting.overrides_known.then_some(3)),
			));
		}
		self.read_state.activity.clear_notifications();
		self.check_notification_capacity()
	}

	/// Records a confirmed channel-list write; other override fields keep their known values.
	pub(crate) fn confirm_channel_list(
		&mut self,
		write: &crate::channel_list::Write,
	) -> Result<(), &'static str> {
		let guild = write.guild;
		let initial = self.notification_preferences.initial_guild_setting(guild);
		let preferences = &mut self.notification_preferences;
		let existing = preferences.settings.get(&Some(guild));
		if existing.is_none() && preferences.settings.len() >= MAX_NAV {
			return Err("Notification settings exceed safe capacity");
		}
		let added = write
			.channels
			.iter()
			.filter(|(id, _)| !existing.is_some_and(|s| s.channels.iter().any(|(c, ..)| c == id)))
			.count();
		if preferences
			.settings
			.values()
			.map(|s| s.channels.len())
			.sum::<usize>()
			.saturating_add(added)
			> MAX_NAV
		{
			return Err("Notification settings exceed safe capacity");
		}
		let setting = preferences
			.settings
			.entry(Some(guild))
			.or_insert_with(|| Setting {
				guild: Some(guild),
				..initial
			});
		// A row whose flags became unknown meanwhile stays read-only.
		if let Some(flags) = write.flags
			&& setting.flags.is_some()
		{
			setting.flags = Some(flags);
		}
		let known = setting.overrides_known;
		for (channel, flags) in &write.channels {
			if !setting.channels.iter().any(|(id, ..)| id == channel) {
				setting
					.channels
					.push((*channel, known.then_some(false), known.then_some(3)));
			}
			match setting
				.channel_flags
				.binary_search_by_key(channel, |(id, _)| *id)
			{
				Ok(index) => setting.channel_flags[index].1 = *flags,
				Err(index) => setting.channel_flags.insert(index, (*channel, *flags)),
			}
		}
		self.check_notification_capacity()
	}

	pub fn hides_muted_channels(&self, guild: Id) -> Option<bool> {
		self.notification_preferences
			.setting(Some(guild))
			.and_then(|setting| setting.hide_muted_channels)
	}

	pub(crate) fn confirm_guild_hides_muted(
		&mut self,
		guild: Id,
		hide: bool,
	) -> Result<(), &'static str> {
		let initial = self.notification_preferences.initial_guild_setting(guild);
		let preferences = &mut self.notification_preferences;
		if !preferences.settings.contains_key(&Some(guild)) && preferences.settings.len() >= MAX_NAV
		{
			return Err("Notification settings exceed safe capacity");
		}
		let setting = preferences
			.settings
			.entry(Some(guild))
			.or_insert_with(|| Setting {
				guild: Some(guild),
				..initial
			});
		setting.hide_muted_channels = Some(hide);
		self.check_notification_capacity()
	}

	/// Time until the next timed mute lapses, so counts that hide muted conversations can be
	/// refreshed by an otherwise idle window.
	pub fn next_mute_expiry(&self) -> Option<std::time::Duration> {
		let now = Self::permission_time();
		self.notification_preferences
			.settings
			.values()
			.flat_map(|s| {
				s.mute_until
					.into_iter()
					.chain(s.channel_mute_until.iter().map(|(_, until)| *until))
			})
			.chain(self.thread_info.values().filter_map(|info| {
				// Thread mutes end in milliseconds; round up so the mute has lapsed by then.
				let member = info.member.filter(|member| member.muted)?;
				Some(member.mute_end?.div_euclid(1_000) + 1)
			}))
			.filter(|until| *until > now)
			.min()
			.map(|until| std::time::Duration::from_secs(until.abs_diff(now)))
	}

	/// Per-DM notification override; absent settings remain unknown outside the fixture.
	pub fn dm_muted(&self, channel: Id) -> Option<bool> {
		if let Some(muted) = self.pending_dm_muted(channel) {
			return Some(muted);
		}
		let Some(setting) = self.notification_preferences.settings.get(&None) else {
			return self.demo.then_some(false);
		};
		setting
			.channels
			.iter()
			.find(|(id, ..)| *id == channel)
			.map(|(_, muted, _)| {
				// Expired timed mutes keep `muted: true` on the service.
				if *muted == Some(true) && setting.mute_expired(channel) {
					Some(false)
				} else {
					*muted
				}
			})
			.unwrap_or_else(|| (self.demo || setting.muted.is_some()).then_some(false))
	}
	/// Service mute state without a pending optimistic toggle; missing partial overrides stay unknown.
	fn confirmed_dm_muted(&self, channel: Id) -> Option<bool> {
		let Some(setting) = self.notification_preferences.settings.get(&None) else {
			return (self.demo || self.notification_preferences.complete).then_some(false);
		};
		match setting.channels.iter().find(|(id, ..)| *id == channel) {
			Some((_, muted, _)) if *muted == Some(true) && setting.mute_expired(channel) => {
				Some(false)
			}
			Some((_, muted, _)) => *muted,
			None => {
				(self.demo || setting.overrides_known || self.notification_preferences.complete)
					.then_some(false)
			}
		}
	}
	pub(crate) fn confirm_dm_muted(
		&mut self,
		channel: Id,
		muted: bool,
	) -> Result<(), &'static str> {
		let existing = self.notification_preferences.settings.get(&None);
		if !existing.is_some_and(|s| s.channels.iter().any(|(id, ..)| *id == channel))
			&& self
				.notification_preferences
				.settings
				.values()
				.map(|s| s.channels.len())
				.sum::<usize>()
				>= MAX_NAV
		{
			return Err("Notification settings exceed safe capacity");
		}
		let setting = self
			.notification_preferences
			.settings
			.entry(None)
			.or_default();
		if let Some((_, value, _)) = setting.channels.iter_mut().find(|(id, ..)| *id == channel) {
			*value = Some(muted);
		} else {
			setting.channels.push((channel, Some(muted), None));
		}
		// DM mute writes are untimed, so a stale expiry must not unmute them.
		setting.channel_mute_until.retain(|(id, _)| *id != channel);
		self.read_state.activity.clear_notifications();
		self.check_notification_capacity()
	}
	/// Latest known message activity, retained across deletion for navigation ordering.
	pub fn channel_activity(&self, channel: &model::Channel) -> Id {
		self.read_state
			.activity
			.high_water
			.get(&channel.id)
			.copied()
			.max(channel.last_message)
			.unwrap_or(channel.id)
	}
	pub fn inbox_scope(&self) -> Option<(u64, Id)> {
		(self.auth == crate::auth::AuthState::Authenticated && self.gateway_connected)
			.then_some(())?;
		Some((self.generation, self.user.as_ref()?.id))
	}
	fn inbox_candidate(&self, channel: &model::Channel, filter: InboxFilter) -> Option<u32> {
		if !channel.supports_text()
			|| self.message_request_pending(channel.id)
			|| self.spam_direct(channel.id)
			|| (matches!(channel.kind, 10..=12) && !self.thread_joined(channel))
		{
			return None;
		}
		let mentions = if channel.guild.is_some() {
			self.read_state.activity.count(channel.id, true)
		} else {
			0
		};
		let candidate = match filter {
			InboxFilter::Unread
				if self.channel_unread(channel) == Some(true)
					|| self.read_state.activity.count(channel.id, false) > 0 =>
			{
				Some(mentions)
			}
			InboxFilter::Mentions if mentions > 0 => Some(mentions),
			_ => None,
		}?;
		self.can_read_history(channel.id).then_some(candidate)
	}
	pub fn inbox_row_eligible(&self, filter: InboxFilter, channel: Id) -> bool {
		self.inbox_scope().is_some()
			&& self
				.channel(channel)
				.is_some_and(|channel| self.inbox_candidate(channel, filter).is_some())
	}
	fn inbox_mention_target(&self, channel: Id) -> Option<Id> {
		self.read_state
			.activity
			.observed
			.iter()
			.filter(|(c, id, mention, ..)| {
				*c == channel && *mention && id.0 != 0 && id.0 != u64::MAX
			})
			.map(|(_, id, ..)| *id)
			.max()
	}
	/// Borrow up to three unread messages from an already trusted conversation window.
	/// Service badge-only rows have no content; never open or fetch history here.
	pub fn inbox_previews(&self, filter: InboxFilter, channel: Id) -> Vec<&Message> {
		if !self.inbox_row_eligible(filter, channel) {
			return Vec::new();
		}
		let timeline =
			if self.selected == Some(channel) && self.freshness == model::Freshness::Fresh {
				&self.timeline
			} else if self.resident_current(channel) {
				let Some(timeline) = self.resident_timeline(channel) else {
					return Vec::new();
				};
				timeline
			} else {
				return Vec::new();
			};
		let observed: BTreeSet<_> = self
			.read_state
			.activity
			.observed
			.iter()
			.filter_map(|(c, id, mention, ..)| {
				(*c == channel && (filter == InboxFilter::Unread || *mention)).then_some(*id)
			})
			.collect();
		let marker = self.read_marker(channel).flatten();
		let mut messages: Vec<_> = timeline
			.iter()
			.rev()
			.filter(|message| {
				message.channel == channel
					&& !message.ephemeral
					&& !message.unsupported
					&& !message.is_system()
					&& !message.forwarded
					&& self.service_author_excluded(message.author.id) == Some(false)
					&& self
						.user
						.as_ref()
						.is_some_and(|own| own.id != message.author.id)
					&& marker.is_none_or(|read| message.id > read)
					&& observed.contains(&message.id)
			})
			.take(3)
			.collect();
		messages.reverse();
		messages
	}
	/// No history fetches, no unbounded results or persisted message content.
	pub fn inbox_page(&self, filter: InboxFilter, before: Option<InboxCursor>) -> InboxPage {
		self.inbox_page_matching(filter, |key| before.is_none_or(|before| key < before))
	}
	/// Continue a traversal by excluding already displayed channel IDs rather
	/// than comparing a mutable activity cursor.
	pub fn inbox_page_excluding(&self, filter: InboxFilter, loaded: &BTreeSet<Id>) -> InboxPage {
		self.inbox_page_matching(filter, |InboxCursor(_, channel)| !loaded.contains(&channel))
	}
	pub fn inbox_row(&self, filter: InboxFilter, channel: Id) -> Option<InboxRow> {
		self.inbox_scope()?;
		let mention_count = self.inbox_candidate(self.channel(channel)?, filter)?;
		Some(InboxRow {
			channel,
			mention_count,
			target: (filter == InboxFilter::Mentions)
				.then(|| self.inbox_mention_target(channel))
				.flatten(),
		})
	}
	fn inbox_page_matching(
		&self,
		filter: InboxFilter,
		include: impl Fn(InboxCursor) -> bool,
	) -> InboxPage {
		if self.inbox_scope().is_none() {
			return InboxPage::default();
		}
		let mut newest = BTreeMap::new();
		for channel in &self.channels {
			let key = InboxCursor(self.channel_activity(channel), channel.id);
			if !include(key) {
				continue;
			}
			if let Some(mentions) = self.inbox_candidate(channel, filter) {
				newest.insert(key, mentions);
				if newest.len() > INBOX_PAGE_SIZE + 1 {
					newest.pop_first();
				}
			}
		}
		let more = newest.len() > INBOX_PAGE_SIZE;
		if more {
			newest.pop_first();
		}
		let next = if more {
			newest.first_key_value().map(|(key, _)| *key)
		} else {
			None
		};
		InboxPage {
			rows: newest
				.into_iter()
				.rev()
				.map(|(InboxCursor(_, channel), mention_count)| InboxRow {
					channel,
					mention_count,
					target: (filter == InboxFilter::Mentions)
						.then(|| self.inbox_mention_target(channel))
						.flatten(),
				})
				.collect(),
			next,
		}
	}
	/// Treat the user's click as a normal permission-checked navigation action.
	/// An acknowledgement, revocation or account change must not revive a stale row.
	pub fn open_inbox_row(
		&mut self,
		scope: (u64, Id),
		filter: InboxFilter,
		row: InboxRow,
	) -> Result<Option<crate::Command>, &'static str> {
		if self.inbox_scope() != Some(scope) {
			return Err("Inbox is unavailable");
		}
		let channel = self.channel(row.channel).ok_or("Inbox is unavailable")?;
		if self.inbox_candidate(channel, filter).is_none() {
			return Err("Inbox is unavailable");
		}
		let target = row.target.filter(|target| {
			filter == InboxFilter::Mentions
				&& self.inbox_mention_target(row.channel) == Some(*target)
		});
		self.open_chat_link(channel.guild, row.channel, target)
	}
	pub fn unread_directs(&self, call: Option<Id>) -> Vec<Id> {
		let mut rows: Vec<(Id, Id)> = self
			.channels
			.iter()
			.filter(|channel| {
				channel.guild.is_none()
					&& channel.supports_text()
					&& !self.message_request_pending(channel.id)
					&& !self.spam_direct(channel.id)
					&& (Some(channel.id) == call
						|| (self.dm_muted(channel.id) != Some(true)
							&& (self.channel_unread(channel) == Some(true)
								|| self.unread_count(channel.id) > 0)))
			})
			.map(|channel| (self.channel_activity(channel), channel.id))
			.collect();
		rows.sort_unstable_by_key(|&(activity, id)| std::cmp::Reverse((activity, id)));
		if let Some(call) = call
			&& let Some(index) = rows.iter().position(|(_, id)| *id == call)
		{
			rows[..=index].rotate_right(1);
		}
		rows.into_iter().take(15).map(|(_, id)| id).collect()
	}
	/// Service badge count plus bounded activity observed since that count. Incomplete
	/// history can undercount; a partial HTTP read can retain a stale service baseline
	/// until the Gateway count arrives. This is not an exact total unread count.
	pub fn unread_count(&self, channel: Id) -> u32 {
		// Count first so channels with no unread activity skip the permission lookup.
		let count = self.read_state.activity.count(channel, false);
		if count == 0 {
			0
		} else if self.can_view(channel) {
			count
		} else {
			0
		}
	}
	pub fn mention_count(&self, channel: Id) -> u32 {
		// Most channels have no mentions; skip the permission lookup for those.
		let count = self.read_state.activity.count(channel, true);
		if count > 0 && self.can_view(channel) {
			count
		} else {
			0
		}
	}
	pub(crate) fn reconcile_notifications(&mut self) {
		let activity = &self.read_state.activity;
		let revoked: BTreeSet<_> = activity
			.counts
			.keys()
			.chain(activity.observed_counts.keys())
			.copied()
			.chain(
				activity
					.notifications
					.iter()
					.map(|notification| notification.channel),
			)
			.filter(|channel| !self.can_view(*channel))
			.collect();
		for channel in revoked {
			self.read_state.activity.revoke(channel);
		}
	}
	pub fn take_notification(&mut self) -> Option<Notification> {
		while let Some(notification) = self.read_state.activity.notifications.pop_front() {
			let mention = self.mention_matches(
				notification.channel,
				notification.direct,
				notification.everyone,
				&notification.roles,
			);
			if self.notification_allowed_for(notification.channel, mention) {
				return Some(notification);
			}
		}
		None
	}
	pub fn notification_preferences_known(&self) -> bool {
		self.notification_preferences.dnd.is_some()
			&& (self.notification_preferences.complete
				|| !self.notification_preferences.settings.is_empty())
	}
	pub fn notification_allowed(&self, channel: Id) -> bool {
		self.notification_allowed_for(channel, true)
	}
	fn notification_allowed_for(&self, channel: Id, mention: bool) -> bool {
		if !self.gateway_connected
			|| !self.can_view(channel)
			|| !self.notification_preferences_known()
			|| self.notification_preferences.dnd == Some(true)
		{
			return false;
		}
		let Some(channel) = self.channel(channel).filter(|c| c.supports_text()) else {
			return false;
		};
		if channel.guild.is_some() && self.notification_preferences.dnd.is_none() {
			return false;
		}
		if channel.guild.is_none()
			&& (channel
				.recipients
				.iter()
				.any(|user| self.user_blocked(user.id) == Some(true))
				|| self.message_request_pending(channel.id)
				|| self.spam_direct(channel.id)
				|| self.pending_dm_muted(channel.id) == Some(true))
		{
			return false;
		}
		let Some(setting) = self.notification_preferences.setting(channel.guild) else {
			// A missing global DM entry means default delivery, unless a known mute above applies.
			return channel.guild.is_none();
		};
		if channel.guild.is_some() && !setting.overrides_known {
			return false;
		}
		if setting.muted() == Some(true)
			|| (channel.guild.is_some() && setting.muted() != Some(false))
			|| self.muted_for_guild_rail(channel)
		{
			return false;
		}
		let mut level = setting
			.level
			.or_else(|| channel.guild.is_none().then_some(0));
		if level == Some(3) {
			level = match channel.guild {
				Some(guild) => self
					.guild(guild)
					.and_then(|guild| guild.default_message_notifications),
				None => Some(0),
			};
		}
		// Threads follow the category above their channel, as the channel itself does.
		let category = channel
			.parent_id
			.and_then(|parent| self.channel(parent)?.parent_id);
		for id in [category, channel.parent_id, Some(channel.id)]
			.into_iter()
			.flatten()
		{
			if let Some((_, muted, override_level)) =
				setting.channels.iter().find(|(c, ..)| *c == id)
			{
				let pending = if channel.guild.is_none() && id == channel.id {
					self.pending_dm_muted(id)
				} else {
					None
				};
				let muted = pending.or(if setting.mute_expired(id) {
					Some(false)
				} else {
					*muted
				});
				if muted == Some(true) || (channel.guild.is_some() && muted != Some(false)) {
					return false;
				}
				if channel.guild.is_some() && override_level.is_none() {
					return false;
				}
				if override_level.is_some_and(|l| l != 3) {
					level = *override_level;
				}
			}
		}
		level == Some(0) || (mention && level == Some(1))
	}
	pub fn apply_notification_preferences(&mut self, event: Event) -> Result<(), &'static str> {
		self.observe_dm_settings(&event);
		self.read_state.activity.clear_notifications();
		if event.bytes() > MAX_SETTINGS_BYTES {
			self.notification_preferences = Preferences::default();
			return Err("Notification settings exceed safe byte capacity");
		}
		match event {
			Event::Presence(dnd) => {
				self.notification_preferences.dnd = dnd;
				if dnd.is_some() {
					self.startup_warnings.sessions = false;
				}
			}
			Event::Invalidate => self.notification_preferences = Preferences::default(),
			Event::Settings { entries, replace } => {
				let keys: BTreeSet<_> = entries.iter().map(|s| s.guild).collect();
				let old: Vec<_> = self
					.notification_preferences
					.settings
					.iter()
					.filter(|(key, _)| !replace && !keys.contains(key))
					.map(|(_, setting)| setting)
					.collect();
				let overrides = entries.iter().map(|s| s.channels.len()).sum::<usize>();
				let old_overrides: usize = old.iter().map(|s| s.channels.len()).sum();
				if old.len().saturating_add(entries.len()) > MAX_NAV
					|| old
						.iter()
						.map(|setting| setting.bytes() + 64)
						.sum::<usize>()
						+ entries
							.iter()
							.map(|setting| setting.bytes() + 64)
							.sum::<usize>()
						> MAX_SETTINGS_BYTES
					|| overrides.saturating_add(old_overrides) > MAX_NAV
					|| keys.len() != entries.len()
					|| entries.iter().any(|s| {
						let channels: BTreeMap<_, _> = s
							.channels
							.iter()
							.map(|(id, muted, _)| (*id, *muted))
							.collect();
						if s.channel_mute_until.len() > s.channels.len()
							|| s.channel_mute_until
								.iter()
								.map(|(id, _)| *id)
								.collect::<BTreeSet<_>>()
								.len()
								!= s.channel_mute_until.len()
							|| s.channel_mute_until.iter().any(|(id, until)| {
								*until < 0 || channels.get(id) != Some(&Some(true))
							}) {
							return true;
						}
						let flagged: BTreeSet<_> =
							s.channel_flags.iter().map(|(id, _)| *id).collect();
						channels.len() != s.channels.len()
							|| flagged.len() != s.channel_flags.len()
							|| s.channel_flags
								.iter()
								.any(|(id, _)| !channels.contains_key(id))
					}) {
					self.notification_preferences = Preferences::default();
					return Err(
						"Notification settings exceed safe capacity or contain duplicate IDs",
					);
				}
				self.observe_server_notification_settings(&entries);
				self.observe_channel_list_settings(&entries);
				if replace {
					self.notification_preferences.settings.clear();
					self.startup_warnings.notifications = false;
					self.notification_preferences.complete = true;
				}
				for mut setting in entries {
					setting.overrides_known = true;
					setting.channel_flags.sort_unstable_by_key(|(id, _)| *id);
					self.notification_preferences
						.settings
						.insert(setting.guild, setting);
				}
			}
		}
		Ok(())
	}
	/// Only proven contributions are subtracted from an opaque service count. Capture this
	/// while observing the message: later relationship, mute or role changes cannot rewrite it.
	fn service_mention_at_creation(&self, message: &Message) -> bool {
		if self.service_author_excluded(message.author.id) != Some(false)
			|| !self.counts_toward_mention_badge(message)
		{
			return false;
		}
		let Some(channel) = self.channel(message.channel) else {
			return false;
		};
		let direct = self
			.user
			.as_ref()
			.is_some_and(|owner| message.mentions.iter().any(|u| u.id == owner.id));
		if channel.guild.is_none() {
			return direct || self.confirmed_dm_muted(channel.id) == Some(false);
		}
		// Positive ping matches use the admitted guild preferences/member roles. The global
		// MENTION_ON_ALL_MESSAGES switch is not represented by the current settings model;
		// non-ping contributions are therefore unknown, never guessed or subtracted.
		self.mention_matches(
			message.channel,
			direct,
			message.mention_everyone,
			&message.mention_roles,
		)
	}
	/// Classify local badges from current admitted state; service subtraction needs separate evidence.
	pub(crate) fn counts_toward_mention_badge(&self, message: &Message) -> bool {
		// Private recipient-remove rows are not mentions. Discord message type 2.
		if message.kind == 2
			|| self.user_blocked(message.author.id) == Some(true)
			|| self.user_ignored(message.author.id) == Some(true)
			|| !model::valid_mention_roles(&message.mention_roles)
			|| self
				.user
				.as_ref()
				.is_some_and(|owner| message.author.id == owner.id)
		{
			return false;
		}
		let direct = self
			.user
			.as_ref()
			.is_some_and(|owner| message.mentions.iter().any(|user| user.id == owner.id));
		if !direct
			&& self
				.channel(message.channel)
				.is_some_and(|c| c.guild.is_none())
			&& self.dm_muted(message.channel) == Some(true)
		{
			return false;
		}
		self.mention_matches(
			message.channel,
			direct,
			message.mention_everyone,
			&message.mention_roles,
		)
	}
	fn mention_matches(&self, channel: Id, direct: bool, everyone: bool, roles: &[Id]) -> bool {
		let Some(channel) = self.channel(channel) else {
			return false;
		};
		if direct || channel.guild.is_none() {
			return true;
		}
		let Some(guild) = channel.guild else {
			return false;
		};
		let Some(setting) = self.notification_preferences.setting(Some(guild)) else {
			return false;
		};
		(everyone && setting.suppress_everyone == Some(false))
			|| (setting.suppress_roles == Some(false)
				&& self
					.permissions
					.guilds
					.get(&guild)
					.and_then(|g| g.member.as_ref())
					.is_some_and(|member| roles.iter().any(|role| member.roles.contains(role))))
	}
	fn alert_preview(&self, message: &Message, mut text: &str) -> String {
		let guild = self
			.channel(message.channel)
			.and_then(|channel| channel.guild);
		let mut output = String::new();
		let mut count = 0;
		while !text.is_empty() && count < 160 && output.len() < 512 {
			let (prefix, name, len) = if let Some((id, len)) = model::user_mention_prefix(text) {
				let member = self
					.members
					.as_ref()
					.filter(|list| list.guild == guild)
					.and_then(|list| {
						list.slots
							.iter()
							.flatten()
							.filter_map(|slot| match slot {
								model::MemberSlot::Person(m) => Some(m),
								_ => None,
							})
							.find(|member| member.user.id == id)
					});
				let user = message
					.mentions
					.iter()
					.find(|user| user.id == id)
					.or_else(|| self.user.as_ref().filter(|user| user.id == id))
					.or_else(|| self.friend(id));
				let name = member
					.and_then(|member| member.nick.as_deref().filter(|nick| !nick.is_empty()))
					.or_else(|| user.map(|user| self.user_display_name(user)))
					.or_else(|| member.map(|member| member.user.name.as_str()))
					.unwrap_or("Unknown user");
				("@", name, len)
			} else if let Some((id, len)) = model::role_mention_prefix(text) {
				let name = guild
					.and_then(|guild| self.guild_roles(guild))
					.and_then(|roles| roles.iter().find(|role| role.id == id))
					.map_or("Unknown role", |role| role.name.as_str());
				("@", name, len)
			} else if let Some((id, len)) = model::channel_mention_prefix(text) {
				let name = self
					.channel(id)
					.filter(|_| self.can_view(id))
					.map_or("Unknown channel", |channel| channel.name.as_str());
				("#", name, len)
			} else {
				let len = text.chars().next().unwrap().len_utf8();
				("", &text[..len], len)
			};
			for character in prefix.chars().chain(name.chars()) {
				if count == 160 || output.len() + character.len_utf8() > 512 {
					return alert_text(&output, 160, 512);
				}
				output.push(character);
				count += 1;
			}
			text = &text[len..];
		}
		alert_text(&output, 160, 512)
	}

	/// Observe message notifications, updating notification badges and mention tracking.
	pub(crate) fn observe_notification(&mut self, message: &Message) {
		if !model::valid_mention_roles(&message.mention_roles) {
			return;
		}
		if !self
			.channel(message.channel)
			.is_some_and(|channel| channel.supports_text())
		{
			return;
		}
		let activity = &mut self.read_state.activity;
		let previous = activity.high_water.get(&message.channel).copied();
		if previous.is_some_and(|id| message.id <= id) {
			return;
		}
		activity.high_water.insert(message.channel, message.id);
		if !self.can_view(message.channel) {
			return;
		}
		let Some(owner) = self.user.as_ref() else {
			return;
		};
		if message.author.id == owner.id {
			// The unofficial service also implicitly acknowledges our own gateway messages.
			let _ = self.apply_read_state(crate::read_state::Event::Ack {
				channel: message.channel,
				message: Some(message.id),
				manual: false,
				mention_count: Some(0),
				version: None,
			});
			return;
		}
		if self
			.read_marker(message.channel)
			.flatten()
			.is_some_and(|read| message.id <= read)
		{
			return;
		}
		let direct = message.mentions.iter().any(|u| u.id == owner.id);
		let mention = self.counts_toward_mention_badge(message);
		let service_mention = self.service_mention_at_creation(message);
		// Silent messages still contribute to badges, but never enqueue an OS alert.
		let allowed = !message.suppress_notifications
			&& self.user_blocked(message.author.id) != Some(true)
			&& self.user_ignored(message.author.id) != Some(true)
			&& self.notification_allowed_for(message.channel, mention);
		let mut evicted = Vec::new();
		{
			let activity = &mut self.read_state.activity;
			// ponytail: retain 4096 observed messages; counts become a lower bound after eviction.
			while activity.observed.len() >= MAX_OBSERVED
				|| (activity.observed.len() + 1) * size_of::<(Id, Id, bool, bool, bool)>()
					> MAX_OBSERVED_BYTES
			{
				if let Some((channel, _, mention, covered, _)) = activity.observed.pop_front()
					&& !covered
					&& let Some(counts) = activity.observed_counts.get_mut(&channel)
				{
					counts.0 -= 1;
					counts.1 -= u32::from(mention);
					if counts.0 == 0 {
						activity.observed_counts.remove(&channel);
					}
					evicted.push((channel, mention));
				}
			}
			activity.observed.push_back((
				message.channel,
				message.id,
				mention,
				false,
				service_mention,
			));
			let counts = activity.observed_counts.entry(message.channel).or_default();
			counts.0 += 1;
			counts.1 += u32::from(mention);
		}
		// Rail badges count server mentions and unread direct messages, whichever channel this is.
		if evicted.into_iter().any(|(channel, mention)| {
			mention || self.channel(channel).is_none_or(|c| c.guild.is_none())
		}) {
			self.refresh_rail();
		}
		if !allowed {
			return;
		}
		let sender = alert_text(self.message_author_name(message), 80, 256);
		let sender = if sender.is_empty() {
			"Unknown sender".to_owned()
		} else {
			sender
		};
		// Desktop alerts can appear outside the client’s participant visibility controls.
		let display = if message.kind == 69 {
			message.content.as_str().into()
		} else {
			message.display_text()
		};
		let preview = if display.trim().is_empty() {
			if !message.attachments.is_empty() {
				"Sent an attachment".to_owned()
			} else if !message.embeds.is_empty() {
				"Sent an embed".to_owned()
			} else {
				"Sent a message".to_owned()
			}
		} else {
			let text = self.alert_preview(message, &display);
			if text.is_empty() {
				"Sent a message".to_owned()
			} else {
				text
			}
		};
		let notification = Notification {
			channel: message.channel,
			message: message.id,
			sender,
			preview,
			avatar_key: message.author.avatar_key(),
			direct,
			conversation: self
				.channel(message.channel)
				.is_some_and(|channel| channel.guild.is_none()),
			everyone: message.mention_everyone,
			roles: message.mention_roles.clone(),
		};
		let activity = &mut self.read_state.activity;
		while activity.notifications.len() >= MAX_NOTIFICATIONS
			|| activity
                .notifications
                .iter()
                .map(Notification::bytes)
                .sum::<usize>()
                + notification.bytes()
                // Include unused deque slots; capacity never exceeds the 32-item ceiling.
                + (MAX_NOTIFICATIONS - activity.notifications.len() - 1) * size_of::<Notification>()
				> MAX_NOTIFICATION_BYTES
		{
			activity.notifications.pop_front();
		}
		activity.notifications.push_back(notification);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	use model::{Channel, Guild, Patch, User, permissions as p};
	fn notification_state() -> State {
		let owner = User {
			username: None,
			primary_guild: None,
			cosmetics: None,
			id: Id(2),
			name: "Synthetic".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
		};
		let mut state = State {
			user: Some(owner.clone()),
			gateway_connected: true,
			auth: crate::auth::AuthState::Authenticated,
			guilds: vec![Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(1),
				name: "Synthetic".into(),
				icon: None,
				emojis: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			}],
			channels: [20, 21]
				.into_iter()
				.map(|id| Channel {
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					id: Id(id),
					guild: Some(Id(1)),
					kind: 0,
					name: "Synthetic".into(),
					parent_id: None,
					last_message: Some(Id(95)),
					position: 0,
					recipients: vec![],
					icon: None,
					member_list_id: None,
					tags: None,
					message_count: None,
					owner: None,
				})
				.collect(),
			..State::default()
		};
		state
			.permissions
			.replace(p::Snapshot {
				guilds: vec![p::Guild {
					id: Id(1),
					owner: Some(Id(999)),
					roles: Some(vec![
						p::Role {
							id: Id(1),
							bits: p::VIEW_CHANNEL,
							name: String::new(),
							color: 0,
							secondary_color: None,
							tertiary_color: None,
							position: 0,
							hoist: false,
							managed: false,
						},
						p::Role {
							id: Id(10),
							bits: 0,
							name: String::new(),
							color: 0,
							secondary_color: None,
							tertiary_color: None,
							position: 0,
							hoist: false,
							managed: false,
						},
						p::Role {
							id: Id(11),
							bits: 0,
							name: String::new(),
							color: 0,
							secondary_color: None,
							tertiary_color: None,
							position: 0,
							hoist: false,
							managed: false,
						},
					]),
					member: Some(p::Member {
						roles: vec![],
						timeout_until: None,
					}),
				}],
				channels: [20, 21]
					.into_iter()
					.map(|id| p::Channel {
						id: Id(id),
						guild: Id(1),
						overwrites: Some(vec![]),
					})
					.collect(),
			})
			.unwrap();
		state
			.apply_read_state(crate::read_state::Event::Snapshot {
				entries: Some(vec![(Id(20), Some(Id(90)), 0), (Id(21), Some(Id(90)), 0)]),
				version: Some(1),
				partial: false,
			})
			.unwrap();
		state
			.apply_notification_preferences(Event::Settings {
				entries: vec![Setting {
					overrides_known: true,
					guild: Some(Id(1)),
					mute_until: None,
					muted: Some(false),
					level: Some(0),
					suppress_everyone: Some(false),
					suppress_roles: Some(false),
					hide_muted_channels: None,
					channel_mute_until: vec![],
					flags: Some(0),
					channel_flags: vec![],
					channels: vec![],
				}],
				replace: true,
			})
			.unwrap();
		state
			.apply_notification_preferences(Event::Presence(Some(false)))
			.unwrap();
		state
	}
	fn inbox_state() -> State {
		let mut state = notification_state();
		// Existing notification fixtures only need VIEW_CHANNEL. Inbox requires history too.
		state
			.permissions
			.guilds
			.get_mut(&Id(1))
			.unwrap()
			.roles
			.as_mut()
			.unwrap()[0]
			.bits |= p::READ_MESSAGE_HISTORY;
		state.permissions.clear_cache();
		state
	}

	#[test]
	fn inbox_uses_authoritative_badges_and_only_observed_mention_ids() {
		let mut state = inbox_state();
		state.observe_notification(&message(100, 20));
		state
			.apply_read_state(crate::read_state::Event::Ack {
				channel: Id(21),
				message: Some(Id(90)),
				manual: false,
				mention_count: Some(3),
				version: None,
			})
			.unwrap();
		let page = state.inbox_page(InboxFilter::Mentions, None);
		assert_eq!(page.rows.len(), 2);
		assert_eq!(page.rows[0].target, Some(Id(100)));
		assert_eq!(page.rows[1].target, None);
		assert_eq!(page.rows[1].mention_count, 3);
		let row = page.rows[0];
		let scope = state.inbox_scope().unwrap();
		state
			.apply_read_state(crate::read_state::Event::Ack {
				channel: Id(20),
				message: Some(Id(100)),
				manual: false,
				mention_count: Some(0),
				version: None,
			})
			.unwrap();
		assert!(
			state
				.open_inbox_row(scope, InboxFilter::Mentions, row)
				.is_err()
		);
		state.gateway_connected = false;
		assert!(state.inbox_page(InboxFilter::Unread, None).rows.is_empty());
		state.gateway_connected = true;
		state.generation += 1;
		assert!(
			state
				.open_inbox_row(scope, InboxFilter::Mentions, page.rows[1])
				.is_err()
		);
		state.gateway_connected = false;
		assert!(
			state
				.open_inbox_row(scope, InboxFilter::Mentions, page.rows[1])
				.is_err()
		);
	}

	#[test]
	fn inbox_page_ack_is_scoped_and_never_continues_into_other_rows() {
		let mut state = inbox_state();
		let scope = state.inbox_scope().unwrap();
		let page = state.inbox_page(InboxFilter::Unread, None);
		assert_eq!(page.rows.len(), 2);
		let rows = [page.rows[0], page.rows[0]];
		let Some(crate::Command::MarkAllRead { request, channels }) =
			state.prepare_inbox_page_read(scope, InboxFilter::Unread, &rows)
		else {
			panic!("expected scoped bulk acknowledgement")
		};
		assert_eq!(channels, vec![(rows[0].channel, Id(95))]);
		state
			.apply_read_state(crate::read_state::Event::AllAck {
				request,
				acked: 1,
				result: Ok(()),
			})
			.unwrap();
		assert!(state.continue_mark_all_read().is_none());
		assert_eq!(state.inbox_page(InboxFilter::Unread, None).rows.len(), 1);
		let remaining = state.inbox_page(InboxFilter::Unread, None).rows;
		assert!(
			state
				.prepare_inbox_page_read(scope, InboxFilter::Mentions, &remaining)
				.is_none()
		);
		// A disconnect while the limited acknowledgement is in flight must not resume globally.
		assert!(
			state
				.prepare_inbox_page_read(scope, InboxFilter::Unread, &remaining)
				.is_some()
		);
		state.read_state.cancel();
		assert!(state.continue_mark_all_read().is_none());
		state.generation += 1;
		assert!(
			state
				.prepare_inbox_page_read(scope, InboxFilter::Unread, &remaining)
				.is_none()
		);
	}
	#[test]
	fn inbox_ack_observed_dm_without_cursor_requires_known_latest() {
		let mut state = inbox_state();
		let mut channel = state.channels[0].clone();
		channel.id = Id(30);
		channel.guild = None;
		channel.kind = 1;
		channel.recipients = vec![message(100, 30).author];
		channel.last_message = None;
		state.channels.push(channel);
		state.invalidate_navigation();
		state.apply(crate::Envelope {
			generation: state.generation,
			event: crate::Event::Message(message(100, 30)),
		});
		assert_eq!(state.unread(Id(30)), None);
		assert!(
			state
				.inbox_page(InboxFilter::Unread, None)
				.rows
				.iter()
				.any(|row| row.channel == Id(30))
		);
		let scope = state.inbox_scope().unwrap();
		assert!(state.can_mark_inbox_read(InboxFilter::Unread, Id(30)));
		let Some(crate::Command::MarkRead {
			channel,
			message: acknowledged,
			request,
			..
		}) = state.prepare_mark_inbox_read(scope, InboxFilter::Unread, Id(30))
		else {
			panic!("expected acknowledgement of observed latest message")
		};
		assert_eq!((channel, acknowledged), (Id(30), Id(100)));
		state
			.apply_read_state(crate::read_state::Event::Result {
				channel,
				message: acknowledged,
				request,
				result: Ok(()),
			})
			.unwrap();
		assert!(!state.can_mark_inbox_read(InboxFilter::Unread, Id(30)));
		state.apply(crate::Envelope {
			generation: state.generation,
			event: crate::Event::Message(message(101, 30)),
		});
		let rows = state
			.inbox_page(InboxFilter::Unread, None)
			.rows
			.into_iter()
			.filter(|row| row.channel == Id(30))
			.collect::<Vec<_>>();
		assert!(
			matches!(state.prepare_inbox_page_read(scope, InboxFilter::Unread, &rows), Some(crate::Command::MarkAllRead { channels, .. }) if channels == [(Id(30), Id(101))])
		);
		state.read_state.cancel();
		state
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(30))
			.unwrap()
			.last_message = None;
		assert!(!state.can_mark_inbox_read(InboxFilter::Unread, Id(30)));
		assert!(
			state
				.prepare_inbox_page_read(scope, InboxFilter::Unread, &rows)
				.is_none()
		);
	}
	#[test]
	fn inbox_pagination_is_bounded_and_permission_checked() {
		let mut state = inbox_state();
		let template = state.channels[0].clone();
		for n in 100..210 {
			let mut channel = template.clone();
			channel.id = Id(n);
			channel.kind = 1;
			channel.guild = None;
			channel.recipients = vec![message(300, n).author];
			channel.last_message = Some(Id(n + 300));
			state.channels.push(channel);
		}
		state.invalidate_navigation();
		// Service counts are bounded hints; seed them directly without touching a real account.
		for n in 100..210 {
			state.read_state.activity.set_count(Id(n), 1);
		}
		let first = state.inbox_page(InboxFilter::Unread, None);
		assert_eq!(first.rows.len(), INBOX_PAGE_SIZE);
		let loaded: BTreeSet<_> = first.rows.iter().map(|row| row.channel).collect();
		// A channel on a later page gains activity above the original cursor.
		let moved = Id(100);
		assert!(!loaded.contains(&moved));
		state.observe_last_message(moved, Id(30_000));
		let second = state.inbox_page_excluding(InboxFilter::Unread, &loaded);
		assert!(second.rows.iter().any(|row| row.channel == moved));
		let mut loaded = loaded;
		loaded.extend(second.rows.iter().map(|row| row.channel));
		let third = state.inbox_page_excluding(InboxFilter::Unread, &loaded);
		assert_eq!(second.rows.len(), INBOX_PAGE_SIZE);
		assert_eq!(third.rows.len(), 12);
		assert!(third.next.is_none());
		let all: BTreeSet<_> = first
			.rows
			.iter()
			.chain(&second.rows)
			.chain(&third.rows)
			.map(|row| row.channel)
			.collect();
		assert_eq!(all.len(), 112);
		assert!(
			state
				.inbox_page(InboxFilter::Mentions, None)
				.rows
				.is_empty()
		);
		let row = third
			.rows
			.iter()
			.find(|row| row.channel == Id(20))
			.copied()
			.unwrap();
		let scope = state.inbox_scope().unwrap();
		state
			.permissions
			.guilds
			.get_mut(&Id(1))
			.unwrap()
			.roles
			.as_mut()
			.unwrap()[0]
			.bits = p::VIEW_CHANNEL;
		state.permissions.clear_cache();
		assert!(
			state
				.open_inbox_row(scope, InboxFilter::Unread, row)
				.is_err()
		);
		assert!(
			!state
				.inbox_page(InboxFilter::Unread, second.next)
				.rows
				.iter()
				.any(|row| row.channel == Id(20))
		);
	}

	#[test]
	fn thread_alerts_follow_thread_and_category_settings() {
		let mut state = notification_state();
		let mut category = state.channels[0].clone();
		category.id = Id(19);
		category.kind = 4;
		let mut thread = state.channels[0].clone();
		thread.id = Id(30);
		thread.kind = 11;
		thread.parent_id = Some(Id(20));
		state.channels[0].parent_id = Some(Id(19));
		state.channels.extend([category, thread.clone()]);
		state.invalidate_navigation();
		assert!(state.notification_allowed(Id(30)));

		let later = (State::permission_time() + 60) * 1_000;
		for (mute_end, muted) in [(None, true), (Some(later), true), (Some(1), false)] {
			state.thread_info.entry(Id(30)).or_default().member = Some(model::threads::Member {
				joined: 1,
				muted: true,
				mute_end,
			});
			assert_eq!(state.notification_allowed(Id(30)), !muted);
			assert_eq!(state.muted_for_guild_rail(&thread), muted);
			assert_eq!(state.next_mute_expiry().is_some(), mute_end == Some(later));
		}

		// Category mute, then category level "nothing".
		for category in [
			(Id(19), Some(true), Some(3)),
			(Id(19), Some(false), Some(2)),
		] {
			state
				.notification_preferences
				.settings
				.get_mut(&Some(Id(1)))
				.unwrap()
				.channels = vec![category];
			assert!(!state.notification_allowed(Id(20)));
			assert!(!state.notification_allowed(Id(30)));
		}
	}
	#[test]
	fn confirmed_dm_mute_and_block_suppress_notifications() {
		{
			let mut state = notification_state();
			let mut incoming = message(100, 20);
			incoming.author.id = Id(3);
			state.channels[0].guild = None;
			state.channels[0].kind = 1;
			state.channels[0].recipients = vec![incoming.author.clone()];
			state
				.apply_notification_preferences(Event::Settings {
					entries: vec![Setting {
						muted: Some(false),
						level: Some(0),
						..Default::default()
					}],
					replace: false,
				})
				.unwrap();
			state.observe_notification(&incoming);
			assert!(state.take_notification().is_some());
			let mute = state.set_dm_muted(Id(20), true).unwrap();
			assert_eq!(state.dm_muted(Id(20)), Some(true));
			assert!(!state.notification_allowed(Id(20)));
			state.command_rejected(mute);
			assert_eq!(state.dm_muted(Id(20)), Some(false));
			assert!(state.notification_allowed(Id(20)));
			state.confirm_dm_muted(Id(20), true).unwrap();
			let unmute = state.set_dm_muted(Id(20), false).unwrap();
			assert_eq!(state.dm_muted(Id(20)), Some(false));
			assert!(state.notification_allowed(Id(20)));
			state.command_rejected(unmute);
			assert!(!state.notification_allowed(Id(20)));
			incoming.id = Id(101);
			state.observe_notification(&incoming);
			assert!(state.take_notification().is_none());
			state.confirm_dm_muted(Id(20), false).unwrap();
			incoming.id = Id(102);
			state.observe_notification(&incoming);
			assert!(state.take_notification().is_some());
			state
				.apply_user_action(crate::user_actions::Event::Relationship {
					user: Id(3),
					blocked: true,
				})
				.unwrap();
			incoming.id = Id(103);
			state.observe_notification(&incoming);
			assert!(state.take_notification().is_none());
		}
		{
			let mut state = notification_state();
			let mut incoming = message(100, 20);
			incoming.author.name = "A sender\nname".into();
			incoming.author.avatar = Some("0123456789abcdef0123456789abcdef".into());
			incoming.content = "Hello\nfrom the call 🌍".repeat(100);
			state.observe_notification(&incoming);
			let alert = state.take_notification().expect("admitted incoming alert");
			assert_eq!(alert.sender, "A sender name");
			assert!(alert.preview.starts_with("Hello from the call 🌍"));
			assert!(alert.preview.len() <= 512);
			assert_eq!(alert.avatar_key, incoming.author.avatar_key());
			assert!(alert.bytes() <= MAX_NOTIFICATION_BYTES);
			incoming.id = Id(101);
			incoming.kind = 69;
			incoming.extra_content.hub =
				Some(Box::new(model::HubEvent::Song("Private title".into())));
			incoming.content.clear();
			state.observe_notification(&incoming);
			assert_eq!(state.take_notification().unwrap().preview, "Sent a message");
			incoming.id = Id(102);
			incoming.content = "Activity update".into();
			state.observe_notification(&incoming);
			assert_eq!(
				state.take_notification().unwrap().preview,
				"Activity update"
			);
		}
	}
	#[test]
	fn guild_defaults_controls_timers_and_unknown_preferences() {
		let mut state = notification_state();
		state.guilds[0].default_message_notifications = Some(0);
		state
			.notification_preferences
			.settings
			.get_mut(&Some(Id(1)))
			.unwrap()
			.level = Some(3);
		assert!(state.notification_allowed_for(Id(20), false));
		state.guilds[0].default_message_notifications = Some(1);
		assert!(!state.notification_allowed_for(Id(20), false));
		assert!(state.notification_allowed_for(Id(20), true));
		state.guilds[0].default_message_notifications = None;
		assert!(!state.notification_allowed_for(Id(20), true));
		state
			.confirm_server_notifications(
				Id(1),
				crate::server_actions::NotificationOptions {
					level: Some(0),
					..Default::default()
				},
			)
			.unwrap();
		assert!(state.notification_allowed_for(Id(20), false));
		state
			.notification_preferences
			.settings
			.get_mut(&Some(Id(1)))
			.unwrap()
			.channels = vec![(Id(20), Some(false), Some(2))];
		assert!(!state.notification_allowed_for(Id(20), true));
		state
			.confirm_server_notifications(
				Id(1),
				crate::server_actions::NotificationOptions {
					suppress_roles: Some(true),
					..Default::default()
				},
			)
			.unwrap();
		assert_eq!(state.channel_notification_level(Id(20)), Some(2));
		assert_eq!(
			state.server_notification_settings(Id(1)).suppress_roles,
			Some(true)
		);
		state
			.notification_preferences
			.settings
			.get_mut(&Some(Id(1)))
			.unwrap()
			.channels
			.clear();
		state
			.confirm_server_notifications(
				Id(1),
				crate::server_actions::NotificationOptions {
					muted: Some(true),
					..Default::default()
				},
			)
			.unwrap();
		assert!(!state.notification_allowed_for(Id(20), false));
		state
			.notification_preferences
			.settings
			.get_mut(&Some(Id(1)))
			.unwrap()
			.mute_until = Some(1);
		assert_eq!(state.server_notification_settings(Id(1)).muted, Some(false));
		assert!(state.notification_allowed_for(Id(20), false));
		assert!(!state.muted_for_guild_rail(&state.channels[0]));
		state
			.confirm_server_notifications(
				Id(1),
				crate::server_actions::NotificationOptions {
					muted: Some(true),
					..Default::default()
				},
			)
			.unwrap();
		assert!(!state.notification_allowed_for(Id(20), false));
		assert_eq!(
			state.notification_preferences.settings[&Some(Id(1))].mute_until,
			None
		);
		state
			.apply_notification_preferences(Event::Settings {
				entries: vec![],
				replace: true,
			})
			.unwrap();
		state.guilds[0].default_message_notifications = Some(0);
		assert_eq!(state.server_notification_settings(Id(1)).level, Some(3));
		assert!(state.notification_allowed_for(Id(20), false));
		state
			.apply_notification_preferences(Event::Presence(Some(true)))
			.unwrap();
		assert!(!state.notification_allowed_for(Id(20), false));
		state
			.apply_notification_preferences(Event::Presence(Some(false)))
			.unwrap();
		state
			.apply_notification_preferences(Event::Invalidate)
			.unwrap();
		state
			.apply_notification_preferences(Event::Presence(Some(false)))
			.unwrap();
		assert_eq!(state.server_notification_settings(Id(1)).level, None);
		assert!(!state.notification_allowed_for(Id(20), false));
		state
			.apply_notification_preferences(Event::Settings {
				entries: vec![],
				replace: false,
			})
			.unwrap();
		assert!(!state.notification_allowed_for(Id(20), false));
	}

	#[test]
	fn inherited_dm_preferences_keep_default_delivery_and_mute() {
		let mut state = notification_state();
		state.channels[0].guild = None;
		state.channels[0].kind = 1;
		state
			.apply_notification_preferences(Event::Settings {
				entries: vec![Setting {
					muted: Some(false),
					level: Some(3),
					..Default::default()
				}],
				replace: true,
			})
			.unwrap();
		assert!(state.notification_allowed_for(Id(20), false));
		state.confirm_dm_muted(Id(20), true).unwrap();
		assert!(!state.notification_allowed_for(Id(20), false));
	}

	#[test]
	fn existing_channel_controls_preserve_complete_server_defaults() {
		for hide in [false, true] {
			let mut state = notification_state();
			state.guilds[0].default_message_notifications = Some(0);
			state
				.apply_notification_preferences(Event::Settings {
					entries: vec![],
					replace: true,
				})
				.unwrap();
			if hide {
				state.confirm_guild_hides_muted(Id(1), true).unwrap();
			} else {
				state
					.confirm_channel_preferences(Id(1), Id(20), Some(false), Some(3))
					.unwrap();
			}
			assert_eq!(state.server_notification_settings(Id(1)).level, Some(3));
			assert!(state.notification_allowed_for(Id(20), false));
		}
	}

	#[test]
	fn sparse_local_writes_cannot_claim_unknown_overrides_are_empty() {
		let mut state = notification_state();
		state
			.apply_notification_preferences(Event::Invalidate)
			.unwrap();
		state
			.apply_notification_preferences(Event::Presence(Some(false)))
			.unwrap();
		state
			.confirm_server_notifications(
				Id(1),
				crate::server_actions::NotificationOptions {
					muted: Some(false),
					level: Some(0),
					..Default::default()
				},
			)
			.unwrap();
		assert!(!state.notification_allowed_for(Id(20), false));
		state
			.apply_notification_preferences(Event::Settings {
				entries: vec![Setting {
					guild: Some(Id(1)),
					muted: Some(false),
					level: Some(0),
					channels: vec![(Id(20), Some(false), None)],
					..Default::default()
				}],
				replace: false,
			})
			.unwrap();
		assert!(!state.notification_allowed_for(Id(20), true));
		state
			.apply_notification_preferences(Event::Settings {
				entries: vec![Setting {
					guild: Some(Id(1)),
					muted: Some(false),
					level: Some(0),
					..Default::default()
				}],
				replace: false,
			})
			.unwrap();
		state
			.confirm_channel_preferences(Id(1), Id(20), Some(false), None)
			.unwrap();
		assert_eq!(state.channel_notification_level(Id(20)), Some(3));
		assert!(state.notification_allowed_for(Id(20), false));
	}

	fn message(id: u64, channel: u64) -> Message {
		let owner = User {
			username: None,
			primary_guild: None,
			cosmetics: None,
			id: Id(2),
			name: "Synthetic".into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
		};
		Message {
			poll: None,
			sticker_items: Vec::new(),
			kind: 0,
			id: Id(id),
			channel: Id(channel),
			author: User {
				id: Id(3),
				..owner.clone()
			},
			content: "Synthetic".into(),
			mentions: vec![owner.clone()],
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			reactions: Some(vec![]),
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			components: vec![],
			application_id: None,
			flags: 0,
			ephemeral: false,
			extra_content: Default::default(),
			embeds: vec![],
			embeds_suppressed: false,
			attachments: vec![],
		}
	}

	#[test]
	fn supplied_group_mentions_respect_membership_suppression_and_count_once() {
		{
			for (direct, everyone, role, suppress_everyone, suppress_roles, expected) in [
				(false, false, true, Some(false), Some(false), true),
				(false, true, false, Some(false), Some(false), true),
				(true, true, true, Some(false), Some(false), true),
				(false, false, true, Some(false), Some(true), false),
				(false, true, false, Some(true), Some(false), false),
				(false, false, true, Some(false), None, false),
				(false, true, false, None, Some(false), false),
				(true, true, true, Some(true), Some(true), true),
			] {
				let mut state = notification_state();
				state
					.permissions
					.guilds
					.get_mut(&Id(1))
					.unwrap()
					.member
					.as_mut()
					.unwrap()
					.roles = vec![Id(10)];
				let setting = state
					.notification_preferences
					.settings
					.get_mut(&Some(Id(1)))
					.unwrap();
				setting.level = Some(1);
				setting.suppress_everyone = suppress_everyone;
				setting.suppress_roles = suppress_roles;
				let mut message = message(100, 20);
				if !direct {
					message.mentions.clear();
				}
				message.mention_everyone = everyone;
				if role {
					message.mention_roles = vec![Id(10), Id(11)];
				}
				state.observe_notification(&message);
				state.observe_notification(&message); // Replays cannot double-count or alert again.
				assert_eq!(state.unread_count(Id(20)), 1);
				assert_eq!(state.mention_count(Id(20)), u32::from(expected));
				assert_eq!(state.take_notification().is_some(), expected);
				assert!(state.take_notification().is_none());
			}
			for member_roles in [None, Some(vec![]), Some(vec![Id(11)])] {
				let mut state = notification_state();
				// Owner/admin permissions never imply membership in every role.
				let guild = state.permissions.guilds.get_mut(&Id(1)).unwrap();
				guild.owner = Some(Id(2));
				guild.member = member_roles.map(|roles| p::Member {
					roles,
					timeout_until: None,
				});
				let mut message = message(100, 20);
				message.mentions.clear();
				message.mention_roles = vec![Id(10)];
				state.observe_notification(&message);
				assert_eq!(state.mention_count(Id(20)), 0);
			}
		}
		{
			for level in [0, 1] {
				let mut state = notification_state();
				state
					.notification_preferences
					.settings
					.get_mut(&Some(Id(1)))
					.unwrap()
					.level = Some(level);
				let mut message = message(100, 20);
				message.suppress_notifications = true;
				state.observe_notification(&message);
				assert_eq!(state.unread_count(Id(20)), 1);
				assert_eq!(state.mention_count(Id(20)), 1);
				assert!(state.take_notification().is_none());
				// Suppressed group pings are still ordinary messages at all-messages level.
				let setting = state
					.notification_preferences
					.settings
					.get_mut(&Some(Id(1)))
					.unwrap();
				setting.suppress_everyone = Some(true);
				message.id = Id(101);
				message.suppress_notifications = false;
				message.mentions.clear();
				message.mention_everyone = true;
				state.observe_notification(&message);
				assert_eq!(state.mention_count(Id(20)), 1);
				assert_eq!(state.take_notification().is_some(), level == 0);
			}
		}
	}
	#[test]
	fn queued_role_alerts_recheck_membership_and_payload_capacity_at_delivery() {
		{
			let mut state = notification_state();
			state
				.notification_preferences
				.settings
				.get_mut(&Some(Id(1)))
				.unwrap()
				.level = Some(1);
			state
				.permissions
				.guilds
				.get_mut(&Id(1))
				.unwrap()
				.member
				.as_mut()
				.unwrap()
				.roles = vec![Id(10), Id(11)];
			let mut message = message(100, 20);
			message.mentions.clear();
			message.mention_roles = vec![Id(10), Id(11)];
			state.observe_notification(&message);
			state
				.permissions
				.update(crate::permissions::Event::Member {
					guild: Id(1),
					roles: Patch::Value(vec![Id(11)]),
					timeout_until: Patch::Absent,
				})
				.unwrap();
			assert!(
				state.take_notification().is_some(),
				"A second matching role still qualifies"
			);
			message.id = Id(101);
			state.observe_notification(&message);
			state
				.permissions
				.update(crate::permissions::Event::Member {
					guild: Id(1),
					roles: Patch::Value(vec![]),
					timeout_until: Patch::Absent,
				})
				.unwrap();
			assert!(state.take_notification().is_none());
			assert_eq!(
				state.mention_count(Id(20)),
				2,
				"Delivery revalidation does not rewrite observed history"
			);
			state
				.notification_preferences
				.settings
				.get_mut(&Some(Id(1)))
				.unwrap()
				.level = Some(0);
			message.mention_roles = (10..110).map(Id).collect();
			for id in 102..202 {
				message.id = Id(id);
				state.observe_notification(&message);
			}
			let queue = &state.read_state.activity.notifications;
			assert!(
				queue.len() < MAX_NOTIFICATIONS,
				"Payload budget evicts before item ceiling"
			);
			assert!(
				queue.iter().map(Notification::bytes).sum::<usize>()
					+ (queue.capacity() - queue.len()) * size_of::<Notification>()
					<= MAX_NOTIFICATION_BYTES
			);
			state
				.apply_notification_preferences(Event::Invalidate)
				.unwrap();
			assert!(state.take_notification().is_none());
		}
		{
			let mut state = notification_state();
			let access = |view| crate::permissions::Event::Channel {
				channel: Id(20),
				guild: Some(Id(1)),
				overwrites: Patch::Value(vec![p::Overwrite {
					id: Id(1),
					kind: 0,
					allow: 0,
					deny: if view { 0 } else { p::VIEW_CHANNEL },
				}]),
			};
			state.observe_notification(&message(100, 20));
			state.observe_notification(&message(101, 21));
			assert!(!state.can_read_history(Id(20)));
			assert_eq!(
				state.unread_count(Id(20)),
				1,
				"Live activity requires VIEW, not history access"
			);
			assert_eq!(state.mention_count(Id(20)), 1);
			assert_eq!(state.unread(Id(20)), Some(true));
			assert_eq!(state.channel_unread(&state.channels[0]), Some(true));
			state.apply(crate::Envelope {
				generation: state.generation,
				event: crate::Event::Permissions(access(false)),
			});
			assert_eq!(state.unread_count(Id(20)), 0);
			assert_eq!(state.mention_count(Id(20)), 0);
			assert_eq!(state.unread(Id(20)), None);
			assert_eq!(state.channel_unread(&state.channels[0]), None);
			assert_eq!(state.unread_count(Id(21)), 1);
			assert_eq!(
				state.read_state.activity.notifications.len(),
				1,
				"Revocation removes queued alerts before permission can return"
			);
			state.observe_notification(&message(102, 20));
			state.apply(crate::Envelope {
				generation: state.generation,
				event: crate::Event::Permissions(access(true)),
			});
			assert_eq!(state.take_notification().unwrap().channel, Id(21));
			state.observe_notification(&message(100, 20));
			state.observe_notification(&message(102, 20));
			assert_eq!(state.unread_count(Id(20)), 0);
			assert!(state.take_notification().is_none());
			state.observe_notification(&message(103, 20));
			assert_eq!(state.mention_count(Id(20)), 1);
			state.permissions.update(access(false)).unwrap();
			assert!(
				state.take_notification().is_none(),
				"Delivery independently checks current VIEW access"
			);
			state.permissions.update(access(true)).unwrap();
			state
				.apply_read_state(crate::read_state::Event::Ack {
					channel: Id(20),
					message: Some(Id(103)),
					manual: false,
					mention_count: Some(0),
					version: None,
				})
				.unwrap();
			state.observe_notification(&message(103, 20));
			assert_eq!(state.mention_count(Id(20)), 0);
			assert!(state.take_notification().is_none());
		}
	}
	/// Checks pruning and recounting cannot grow channel state for unknown deletions or retain empty observations.
	#[test]
	fn unknown_deletes_and_empty_recounts_never_admit_channel_state() {
		let mut activity = Activity::default();
		for id in 1..=10_000 {
			activity.delete(Id(id), Id(id));
			activity.recount(Id(id));
		}
		assert!(activity.observed_counts.is_empty());
		assert!(activity.high_water.is_empty());
		assert!(activity.counts.is_empty());
		activity
			.observed
			.push_back((Id(1), Id(2), true, false, true));
		activity.recount(Id(1));
		assert_eq!(activity.count(Id(1), true), 1);
		activity.delete(Id(1), Id(2));
		assert!(activity.observed_counts.is_empty());
		assert!(activity.observed.is_empty());
	}
	#[test]
	fn marking_unread_badges_guild_mentions_inside_the_new_range() {
		let mut state = notification_state();
		state.freshness = model::Freshness::Fresh;
		state.selected = Some(Id(20));
		state
			.channels
			.iter_mut()
			.find(|channel| channel.id == Id(20))
			.unwrap()
			.last_message = Some(Id(100));
		state
			.apply_read_state(crate::read_state::Event::Ack {
				channel: Id(20),
				message: Some(Id(100)),
				manual: false,
				mention_count: Some(0),
				version: Some(2),
			})
			.unwrap();
		let mut plain = message(96, 20);
		plain.mentions.clear();
		let ping = message(97, 20);
		let mut mine = message(98, 20);
		mine.author.id = Id(2);
		mine.mentions.clear();
		let mut everyone = message(99, 20);
		everyone.mentions.clear();
		everyone.mention_everyone = true;
		let mut later = message(100, 20);
		later.mentions.clear();
		for row in [plain, ping, mine, everyone, later] {
			state.timeline.insert(row, false, false).unwrap();
		}
		assert_eq!(state.mention_count(Id(20)), 0);
		assert_eq!(state.unread(Id(20)), Some(false));
		let crate::Command::MarkRead {
			channel,
			message,
			request,
			manual: true,
			mention_count,
		} = state.prepare_mark_unread(Id(96)).unwrap()
		else {
			panic!("mark unread");
		};
		assert_eq!(message, Id(95));
		assert_eq!(mention_count, Some(2));
		state
			.apply_read_state(crate::read_state::Event::Result {
				channel,
				message,
				request,
				result: Ok(()),
			})
			.unwrap();
		assert_eq!(state.unread(Id(20)), Some(true));
		assert_eq!(state.mention_count(Id(20)), 2);
		state
			.apply_read_state(crate::read_state::Event::Ack {
				channel,
				message: Some(message),
				manual: true,
				mention_count: None,
				version: Some(3),
			})
			.unwrap();
		assert_eq!(state.mention_count(Id(20)), 2);
		assert_eq!(state.unread(Id(20)), Some(true));
	}
}
