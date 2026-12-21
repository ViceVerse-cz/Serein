#![allow(clippy::items_after_test_module)]
//! Bounded local suggestions plus on-demand guild member search results.
use crate::avatars::Avatars;
use client_core::State;
use model::{Id, User};
use std::{
	hash::{Hash, Hasher},
	ops::Range,
};

/// Rows shown for people and channels, like Discord's short member list.
const SHORT_LIMIT: usize = 8;
/// Emoji show everything that matches, bounded so a two-letter query stays cheap to lay out.
const EMOJI_LIMIT: usize = 256;
const ROW: f32 = 36.0;
const VISIBLE_ROWS: f32 = 8.5;

#[derive(Default)]
pub struct Menu {
	catalog_revision: u64,
	game_status: client_core::game_mentions::Status,
	pub retry_games: bool,
	channel: Option<Id>,
	generation: u64,
	range: Range<usize>,
	query: String,
	kind: Option<Kind>,
	candidates: Vec<Candidate>,
	selected: usize,
	dismissed: bool,
	/// Keyboard moved the highlight; scroll the popout so it stays visible.
	follow: bool,
	/// Leave custom emoji that need Nitro out of `:` suggestions.
	pub hide_nitro_emojis: bool,
	pub editing: bool,
}
pub struct Pick {
	range: Range<usize>,
	candidate: Candidate,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
enum Kind {
	User,
	Game,
	Channel,
	Emoji,
	Time,
}
#[derive(Clone, PartialEq, Eq)]
enum Candidate {
	GameSearch,
	Silent,
	Time,
	Timestamp {
		token: String,
		expected: String,
		fingerprint: u64,
	},
	Game(model::GameMention),
	Role {
		id: Id,
		name: String,
	},
	User {
		user: User,
		name: String,
	},
	Mass {
		name: &'static str,
	},
	Channel {
		id: Id,
		name: String,
	},
	Unicode {
		text: &'static str,
		code: &'static str,
	},
	Custom {
		id: Id,
		name: String,
		animated: bool,
		image_fallback: bool,
		server: String,
	},
}

pub(crate) fn user_mention_token(user: Id) -> String {
	format!("<@{user}> ")
}

impl Candidate {
	#[cfg(test)]
	fn id(&self) -> Id {
		match self {
			Candidate::Game(game) => game.id,
			Candidate::GameSearch
			| Candidate::Silent
			| Candidate::Time
			| Candidate::Timestamp { .. } => Id(0),
			Candidate::User { user, .. } => user.id,
			Candidate::Role { id, .. }
			| Candidate::Channel { id, .. }
			| Candidate::Custom { id, .. } => *id,
			Candidate::Mass { .. } | Candidate::Unicode { .. } => Id(0),
		}
	}
	fn token(&self) -> String {
		match self {
			Candidate::GameSearch => "@game ".into(),
			Candidate::Silent => "@silent ".into(),
			Candidate::Time => "@time".into(),
			Candidate::Timestamp { token, .. } => format!("{token} "),
			Candidate::Game(game) => format!("<@${}> ", game.id),
			Candidate::Role { id, .. } => format!("<@&{id}> "),
			Candidate::User { user, .. } => user_mention_token(user.id),
			Candidate::Mass { name } => format!("@{name} "),
			Candidate::Channel { id, .. } => format!("<#{id}> "),
			Candidate::Unicode { text, .. } => format!("{text} "),
			Candidate::Custom {
				id,
				name,
				animated,
				image_fallback,
				..
			} => {
				if *image_fallback {
					return format!(
						"{} ",
						model::ImageShare::Emoji {
							id: *id,
							animated: *animated
						}
						.markdown(name)
						.unwrap_or_default()
					);
				}
				format!("<{}:{name}:{id}> ", if *animated { "a" } else { "" })
			}
		}
	}
}
impl Pick {
	pub(crate) fn time_range(&self) -> Option<Range<usize>> {
		matches!(self.candidate, Candidate::Time).then(|| self.range.clone())
	}
	pub(crate) fn timestamp(
		range: Range<usize>,
		expected: String,
		fingerprint: u64,
		token: String,
	) -> Self {
		Self {
			range,
			candidate: Candidate::Timestamp {
				token,
				expected,
				fingerprint,
			},
		}
	}
}
pub fn known_roles(state: &State, channel: Id) -> &[model::permissions::Role] {
	state
		.channel(channel)
		.and_then(|c| c.guild)
		.and_then(|guild| state.guild_roles(guild))
		.unwrap_or(&[])
}
pub fn known_users(state: &State, channel: Id) -> Vec<User> {
	known_users_with_search(state, channel, searched_members(state, channel, None))
}

pub(super) fn searched_members<'a>(
	state: &'a State,
	channel: Id,
	query: Option<&str>,
) -> &'a [model::Member] {
	let search = &state.member_search[0];
	if search.request.as_ref().is_some_and(|request| {
		request.channel == channel && query.is_none_or(|query| request.query == query)
	}) && state.can_view(channel)
	{
		&search.rows
	} else {
		&[]
	}
}

pub(super) fn known_users_with_search(
	state: &State,
	channel: Id,
	searched: &[model::Member],
) -> Vec<User> {
	let mut users = Vec::new();
	let mut add = |user: &User| {
		if users.len() < 256 && !users.iter().any(|u: &User| u.id == user.id) {
			users.push(user.clone());
		}
	};
	for member in searched {
		add(&member.user);
	}
	if let Some(owner) = &state.user {
		add(owner);
	}
	if let Some(channel) = state.channels.iter().find(|c| c.id == channel) {
		for user in &channel.recipients {
			add(user);
		}
	}

	if let Some(members) = state.members.as_ref().filter(|m| m.channel == channel) {
		for member in members
			.slots
			.iter()
			.flatten()
			.filter_map(|slot| match slot {
				model::MemberSlot::Person(m) => Some(m),
				_ => None,
			}) {
			add(&member.user);
		}
	}
	for message in state.timeline.iter().rev() {
		if message.channel == channel {
			add(&message.author);
			for user in &message.mentions {
				add(user);
			}
		}
	}

	users
}

// Compute all candidate recencies in one scan of the already-loaded bounded conversation.
fn recent_user_ranks(
	state: &State,
	channel: Id,
	users: &[User],
) -> std::collections::HashMap<Id, u64> {
	let mut ranks: std::collections::HashMap<_, _> = users
		.iter()
		.take(256)
		.map(|user| (user.id, u64::MAX))
		.collect();
	for message in state
		.timeline
		.iter()
		.rev()
		.filter(|message| message.channel == channel)
	{
		for user in
			std::iter::once(message.author.id).chain(message.mentions.iter().map(|user| user.id))
		{
			if let Some(rank) = ranks.get_mut(&user)
				&& *rank == u64::MAX
			{
				*rank = u64::MAX - message.id.0;
			}
		}
	}
	ranks
}

pub struct MentionSource<'a> {
	pub state: &'a State,
	pub channel: Id,
}

fn member_in(list: &model::MemberList, id: Id) -> Option<&model::Member> {
	list.slots
		.iter()
		.flatten()
		.filter_map(|slot| match slot {
			model::MemberSlot::Person(member) => Some(member),
			_ => None,
		})
		.find(|member| member.user.id == id)
}

fn member(state: &State, channel: Id, id: Id) -> Option<&model::Member> {
	let list = state.members.as_ref()?;
	if list.channel == channel {
		return member_in(list, id);
	}
	// The member window is loaded for one channel, but a nickname belongs to the whole guild:
	// a mention in a sibling channel must still resolve it.
	let guild = state.channels.iter().find(|c| c.id == channel)?.guild?;
	if list.guild != Some(guild) {
		return None;
	}
	member_in(list, id)
}

/// Newest server nickname per author in one channel's bounded history.
///
/// The picker resolves every candidate at once, so the timeline is scanned here instead of once
/// per candidate.
struct HistoryNicknames<'a> {
	by_user: std::collections::HashMap<Id, &'a str>,
}

impl<'a> HistoryNicknames<'a> {
	fn new(state: &'a State, channel: Id) -> Self {
		let mut by_user = std::collections::HashMap::new();
		for message in state
			.timeline
			.iter()
			.rev()
			.filter(|message| message.channel == channel)
		{
			if let Some(nick) = message
				.author_nick
				.as_deref()
				.filter(|nick| !nick.is_empty())
			{
				by_user.entry(message.author.id).or_insert(nick);
			}
		}
		Self { by_user }
	}

	fn get(&self, id: Id) -> Option<&'a str> {
		self.by_user.get(&id).copied()
	}
}

/// Server nickname known for this user, independent of which member window is loaded.
///
/// Member data is authoritative: a loaded member without a nickname cleared it, so older history
/// must not resurrect the removed name.
fn nickname_with<'a>(
	state: &'a State,
	channel: Id,
	id: Id,
	history: Option<&HistoryNicknames<'a>>,
) -> Option<&'a str> {
	if let Some(member) = member(state, channel, id) {
		return member.nick.as_deref().filter(|nick| !nick.is_empty());
	}
	let search = &state.member_search[0];
	if state.can_view(channel)
		&& search
			.request
			.as_ref()
			.is_some_and(|request| request.channel == channel)
		&& let Some(member) = search.rows.iter().find(|member| member.user.id == id)
	{
		return member.nick.as_deref().filter(|nick| !nick.is_empty());
	}
	match history {
		Some(history) => history.get(id),
		// The channel's own history carries the author's server nickname with the message.
		None => state
			.timeline
			.iter()
			.rev()
			.filter(|message| message.channel == channel && message.author.id == id)
			// Skip an empty nickname while scanning, so the newest named message wins, matching
			// the picker's index instead of falling back to the display name.
			.find_map(|message| {
				message
					.author_nick
					.as_deref()
					.filter(|nick| !nick.is_empty())
			}),
	}
}

pub fn find_user<'a>(
	id: Id,
	mentions: &'a [User],
	source: Option<&MentionSource<'a>>,
) -> Option<&'a User> {
	if let Some(user) = mentions.iter().find(|user| user.id == id) {
		return Some(user);
	}
	let source = source?;
	let state = source.state;
	if state.user.as_ref().is_some_and(|user| user.id == id) {
		return state.user.as_ref();
	}
	if let Some(user) = state.friend(id) {
		return Some(user);
	}
	if let Some(channel) = state.channel(source.channel)
		&& let Some(user) = channel.recipients.iter().find(|user| user.id == id)
	{
		return Some(user);
	}
	if let Some(member) = member(state, source.channel, id) {
		return Some(&member.user);
	}
	if let Some(request) = &state.member_search[0].request
		&& request.channel == source.channel
		&& state.can_view(source.channel)
		&& let Some(member) = state.member_search[0]
			.rows
			.iter()
			.find(|member| member.user.id == id)
	{
		return Some(&member.user);
	}
	state.timeline.iter().find_map(|message| {
		if message.channel != source.channel {
			return None;
		}
		if message.author.id == id {
			Some(&message.author)
		} else {
			message.mentions.iter().find(|user| user.id == id)
		}
	})
}

pub fn mention_label(id: Id, mentions: &[User], source: Option<&MentionSource<'_>>) -> String {
	mention_label_with(id, mentions, source, None)
}

fn mention_label_with<'a>(
	id: Id,
	mentions: &[User],
	source: Option<&MentionSource<'a>>,
	history: Option<&HistoryNicknames<'a>>,
) -> String {
	if let Some(source) = source
		&& let Some(nick) = nickname_with(source.state, source.channel, id, history)
	{
		return format!("@{nick}");
	}
	match find_user(id, mentions, source) {
		Some(user) => format!(
			"@{}",
			source.map_or(user.name.as_str(), |s| s.state.user_display_name(user))
		),
		None => format!("@{id}"),
	}
}

pub fn presentation_fingerprint(state: &State, message: &model::Message) -> u64 {
	let mut hasher = std::collections::hash_map::DefaultHasher::new();
	let source = MentionSource {
		state,
		channel: message.channel,
	};
	let roles = known_roles(state, message.channel);
	let content = &message.content[..message
		.content
		.floor_char_boundary(crate::markdown::MAX_INPUT)];
	if content.contains("<@$") {
		state.game_mentions.revision.hash(&mut hasher);
	}
	// Reuse the metadata revision: types, parents, guilds and resolved names can all
	// change pill geometry. Message traffic is filtered out; no Markdown parse is needed.
	if content.contains("<#") || content.contains("/channels/") {
		state.channel_labels_revision().hash(&mut hasher);
	}
	let mut rest = content;
	let mut seen = 0usize;
	while seen < model::MAX_MENTIONS {
		let Some(start) = rest.find('<') else {
			break;
		};
		rest = &rest[start..];
		if let Some((id, len)) = model::user_mention_prefix(rest) {
			mention_label(id, &message.mentions, Some(&source)).hash(&mut hasher);
			rest = &rest[len..];
		} else if let Some((id, len)) = model::role_mention_prefix(rest) {
			let name = roles
				.iter()
				.find(|role| role.id == id)
				.map_or_else(|| format!("unknown-role ({id})"), |role| role.name.clone());
			format!("@{name}").hash(&mut hasher);
			rest = &rest[len..];
		} else if let Some((_, len)) = model::channel_mention_prefix(rest) {
			rest = &rest[len..];
		} else {
			let skip = rest.chars().next().map_or(1, char::len_utf8);
			rest = &rest[skip..];
			continue;
		}
		seen += 1;
	}
	hasher.finish()
}

fn query(draft: &str, cursor: usize) -> Option<(Range<usize>, &str, Kind)> {
	let end = draft
		.char_indices()
		.nth(cursor)
		.map_or(draft.len(), |(i, _)| i);
	let prefix = &draft[..end];
	let (start, _) = prefix.rmatch_indices(['@', '#', ':']).find(|(start, _)| {
		prefix[..*start]
			.chars()
			.next_back()
			.is_none_or(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{'))
	})?;
	let mut kind = match prefix.as_bytes()[start] {
		b'#' => Kind::Channel,
		b':' => Kind::Emoji,
		_ => Kind::User,
	};
	let mut query = &prefix[start + 1..];
	if kind == Kind::User
		&& let Some(game) = query.strip_prefix("game ")
	{
		kind = Kind::Game;
		query = game;
	}
	if kind == Kind::User
		&& let Some((shortcut, input)) = query.split_once(' ')
		&& shortcut.eq_ignore_ascii_case("time")
	{
		kind = Kind::Time;
		query = input.trim_start();
	}
	if query.chars().count() > 64 {
		return None;
	}
	match kind {
		// Discord waits for two shortcode characters so `:)` and `10:30` never open a list.
		Kind::Emoji => {
			if query.chars().count() < 2
				|| !query
					.chars()
					.all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '-'))
			{
				return None;
			}
		}
		Kind::User | Kind::Channel | Kind::Game => {
			if query.chars().any(|c| {
				(c.is_whitespace() && !(matches!(kind, Kind::Channel | Kind::Game) && c == ' '))
					|| matches!(c, '<' | '>' | '@' | '`')
					|| (kind == Kind::Channel && c == '#')
			}) {
				return None;
			}
		}
		Kind::Time => {}
	}
	Some((start..end, query, kind))
}

const MAX_DURATION_SECONDS: u64 = 10 * 366 * 24 * 60 * 60;

fn parse_duration(input: &str) -> Option<(i64, bool)> {
	let input = input.trim();
	if input.is_empty() || input.len() > 64 || !input.is_ascii() {
		return None;
	}
	let (negative, input) = match input.as_bytes().first() {
		Some(b'-') => (true, &input[1..]),
		Some(b'+') => (false, &input[1..]),
		_ => (false, input),
	};
	let bytes = input.as_bytes();
	let mut position = 0;
	let mut total = 0u64;
	let mut has_seconds = false;
	let mut found = false;
	while position < bytes.len() {
		while bytes.get(position).is_some_and(u8::is_ascii_whitespace) {
			position += 1;
		}
		if position == bytes.len() {
			break;
		}
		let number_start = position;
		while bytes.get(position).is_some_and(u8::is_ascii_digit) {
			position += 1;
		}
		if bytes.get(position) == Some(&b'.') {
			position += 1;
			let fraction_start = position;
			while bytes.get(position).is_some_and(u8::is_ascii_digit) {
				position += 1;
			}
			if fraction_start == position {
				return None;
			}
		}
		if number_start == position {
			return None;
		}
		let number = &input[number_start..position];
		while bytes.get(position).is_some_and(u8::is_ascii_whitespace) {
			position += 1;
		}
		let unit_start = position;
		while bytes.get(position).is_some_and(u8::is_ascii_alphabetic) {
			position += 1;
		}
		if unit_start == position {
			return None;
		}
		let unit = input[unit_start..position].to_ascii_lowercase();
		let multiplier = match unit.as_str() {
			"s" | "sec" | "secs" | "second" | "seconds" => 1,
			"m" | "min" | "mins" | "minute" | "minutes" => 60,
			"h" | "hr" | "hrs" | "hour" | "hours" => 3_600,
			"d" | "day" | "days" => 86_400,
			"w" | "wk" | "wks" | "week" | "weeks" => 604_800,
			_ => return None,
		};
		let (whole, fraction, denominator) = if let Some((whole, fraction)) = number.split_once('.')
		{
			let denominator = 10u64.checked_pow(u32::try_from(fraction.len()).ok()?)?;
			(whole, fraction.parse::<u64>().ok()?, denominator)
		} else {
			(number, 0, 1)
		};
		if whole.is_empty() {
			return None;
		}
		let numerator = whole
			.parse::<u64>()
			.ok()?
			.checked_mul(denominator)?
			.checked_add(fraction)?;
		let scaled = numerator.checked_mul(multiplier)?;
		let seconds = scaled.checked_add(denominator / 2)? / denominator;
		total = total.checked_add(seconds)?;
		if total > MAX_DURATION_SECONDS {
			return None;
		}
		has_seconds |= multiplier == 1;
		found = true;
	}
	if !found {
		return None;
	}
	let seconds = i64::try_from(total).ok()?;
	Some((if negative { -seconds } else { seconds }, has_seconds))
}

fn parse_utc_offset(zone: &str) -> Option<time::UtcOffset> {
	let zone = zone.to_ascii_lowercase();
	let remainder = zone
		.strip_prefix("utc")
		.or_else(|| zone.strip_prefix("gmt"))?;
	if remainder.is_empty() {
		return Some(time::UtcOffset::UTC);
	}
	let (sign, digits) = match remainder.as_bytes().first() {
		Some(b'+') => (1i8, &remainder[1..]),
		Some(b'-') => (-1i8, &remainder[1..]),
		_ => return None,
	};
	let (hours, minutes) = if let Some((hours, minutes)) = digits.split_once(':') {
		if minutes.len() != 2 {
			return None;
		}
		(hours, minutes)
	} else if digits.len() > 2 {
		let split = digits.len().checked_sub(2)?;
		(&digits[..split], &digits[split..])
	} else {
		(digits, "00")
	};
	if hours.is_empty()
		|| hours.len() > 2
		|| !hours.bytes().all(|byte| byte.is_ascii_digit())
		|| !minutes.bytes().all(|byte| byte.is_ascii_digit())
	{
		return None;
	}
	let hours = hours.parse::<i8>().ok()?;
	let minutes = minutes.parse::<i8>().ok()?;
	if hours > 14 || minutes > 59 || (hours == 14 && minutes != 0) {
		return None;
	}
	time::UtcOffset::from_hms(sign * hours, sign * minutes, 0).ok()
}

fn parse_clock(input: &str) -> Option<time::Time> {
	let input = input.trim().to_ascii_lowercase();
	let (input, meridiem) = if let Some(clock) = input.strip_suffix("am") {
		(clock.trim(), Some(false))
	} else if let Some(clock) = input.strip_suffix("pm") {
		(clock.trim(), Some(true))
	} else {
		(input.as_str(), None)
	};
	let (hours, minutes) = if let Some((hours, minutes)) = input.split_once(':') {
		if minutes.len() != 2 || minutes.contains(':') {
			return None;
		}
		(hours, minutes)
	} else if input.len() > 2 {
		let split = input.len().checked_sub(2)?;
		(&input[..split], &input[split..])
	} else {
		(input, "00")
	};
	if hours.is_empty()
		|| hours.len() > 2
		|| !hours.bytes().all(|byte| byte.is_ascii_digit())
		|| minutes.len() != 2
		|| !minutes.bytes().all(|byte| byte.is_ascii_digit())
	{
		return None;
	}
	let mut hours = hours.parse::<u8>().ok()?;
	let minutes = minutes.parse::<u8>().ok()?;
	if minutes > 59 {
		return None;
	}
	if let Some(pm) = meridiem {
		if !(1..=12).contains(&hours) {
			return None;
		}
		hours = hours % 12 + if pm { 12 } else { 0 };
	} else if hours > 23 {
		return None;
	}
	time::Time::from_hms(hours, minutes, 0).ok()
}

fn parse_fixed_zoned_time(input: &str, now: time::OffsetDateTime) -> Option<i64> {
	if !input.is_ascii() {
		return None;
	}
	let parts = input.split_whitespace().collect::<Vec<_>>();
	let (clock, offset) = match parts.as_slice() {
		[first, second] => {
			if let Some(offset) = parse_utc_offset(first) {
				((*second).to_owned(), offset)
			} else {
				((*first).to_owned(), parse_utc_offset(second)?)
			}
		}
		[first, second, third] => {
			if let Some(offset) = parse_utc_offset(first) {
				(format!("{second} {third}"), offset)
			} else {
				(format!("{first} {second}"), parse_utc_offset(third)?)
			}
		}
		_ => return None,
	};
	let clock = parse_clock(&clock)?;
	let local_date = now.to_offset(offset).date();
	let today = local_date.with_time(clock).assume_offset(offset);
	if today.unix_timestamp() >= now.unix_timestamp() {
		Some(today.unix_timestamp())
	} else {
		Some(
			local_date
				.next_day()?
				.with_time(clock)
				.assume_offset(offset)
				.unix_timestamp(),
		)
	}
}

fn time_suggestion_token(input: &str, now: time::OffsetDateTime) -> Option<String> {
	if let Some((duration, has_seconds)) = parse_duration(input) {
		let timestamp = now.unix_timestamp().checked_add(duration)?;
		return Some(format!(
			"<t:{timestamp}:{}>",
			if has_seconds { 'S' } else { 's' }
		));
	}
	parse_fixed_zoned_time(input, now).map(|timestamp| format!("<t:{timestamp}:t>"))
}

pub fn insert(draft: &mut String, pick: Pick, editing: bool, remaining: usize) -> Option<usize> {
	let replaced = draft.get(pick.range.clone())?;
	if matches!(&pick.candidate, Candidate::Timestamp { expected, fingerprint, .. } if replaced != expected || crate::timestamp_picker::fingerprint(draft) != *fingerprint)
	{
		return None;
	}
	let start = draft[..pick.range.start].chars().count();
	let end = start + replaced.chars().count();
	let range = egui::text::CCursorRange::two(
		egui::text::CCursor::new(start),
		egui::text::CCursor::new(end),
	);
	let leading_silent =
		!editing && pick.range.start == 0 && matches!(pick.candidate, Candidate::Silent);
	let limit = crate::emoji_picker::composer_limit(
		if leading_silent { "@silent " } else { draft },
		editing,
	);
	crate::emoji_picker::insert_with_limit(
		draft,
		&pick.candidate.token(),
		Some(range),
		remaining,
		limit,
	)
}
/// Rank a name against the typed query: prefix hits first, then substrings, then snowflakes.
pub(super) fn rank(query: &str, name: &str, id: Id) -> Option<u8> {
	if query.is_empty() {
		return Some(1);
	}
	// Most names are ASCII; compare those in place instead of allocating a lowercase copy.
	let (prefix, substring) = if name.is_ascii() {
		let (name, query) = (name.as_bytes(), query.as_bytes());
		let prefix = name.len() >= query.len() && name[..query.len()].eq_ignore_ascii_case(query);
		let substring = prefix
			|| name
				.windows(query.len())
				.any(|window| window.eq_ignore_ascii_case(query));
		(prefix, substring)
	} else {
		let name = name.to_lowercase();
		(name.starts_with(query), name.contains(query))
	};
	if prefix {
		Some(0)
	} else if substring {
		Some(1)
	} else if id.0 != 0 && id.to_string().starts_with(query) {
		Some(2)
	} else {
		None
	}
}

/// Keep only the best bounded choices, without cloning every joined server's matching catalog.
type Ranked = ((u8, u8, u64), Candidate);

fn push_emoji(out: &mut Vec<Ranked>, key: (u8, u8, u64), candidate: impl FnOnce() -> Candidate) {
	let index = out.partition_point(|(other, _)| *other <= key);
	if index < EMOJI_LIMIT {
		if out.len() == EMOJI_LIMIT {
			out.pop();
		}
		out.insert(index, (key, candidate()));
	}
}
impl Menu {
	/// Whether [`Self::keys`] accepts Tab, so the composer must keep it from focus navigation.
	pub fn claims_tab(&self) -> bool {
		!self.dismissed
			&& (!self.candidates.is_empty()
				|| (self.kind == Some(Kind::Game)
					&& self.game_status == client_core::game_mentions::Status::Unavailable))
	}
	pub fn needs_games(&self) -> bool {
		self.kind == Some(Kind::Game) && !self.dismissed
	}
	pub fn pointer_interacting(&self, ctx: &egui::Context, channel: Id) -> bool {
		if self.channel != Some(channel)
			|| self.dismissed
			|| (self.candidates.is_empty() && self.kind != Some(Kind::Game))
		{
			return false;
		}
		let layer = egui::LayerId::new(
			egui::Order::Foreground,
			egui::Id::unique(("composer-autocomplete", self.channel)),
		);
		let pointer = ctx.input(|input| {
			(input.pointer.primary_down() || input.pointer.primary_released())
				.then(|| input.pointer.interact_pos())
				.flatten()
		});
		pointer.is_some_and(|pos| ctx.layer_id_at(pos) == Some(layer))
	}

	pub fn member_query(&self) -> &str {
		if self.kind == Some(Kind::User) && !self.dismissed {
			&self.query
		} else {
			""
		}
	}

	pub fn refresh(
		&mut self,
		state: &State,
		channel: Id,
		draft: &str,
		cursor: Option<usize>,
		users: &[User],
	) {
		let Some((range, query, kind)) = cursor.and_then(|cursor| query(draft, cursor)) else {
			*self = Self {
				hide_nitro_emojis: self.hide_nitro_emojis,
				editing: self.editing,
				..Self::default()
			};
			return;
		};
		if kind == Kind::Game
			&& self.kind == Some(kind)
			&& self.channel == Some(channel)
			&& self.generation == state.generation
			&& self.range == range
			&& self.query == query
			&& self.catalog_revision == state.game_mentions.revision
			&& self.game_status == state.game_mentions.status
		{
			return;
		}
		self.catalog_revision = state.game_mentions.revision;
		self.game_status = state.game_mentions.status;
		if self.channel != Some(channel)
			|| self.generation != state.generation
			|| self.range != range
			|| self.query != query
			|| self.kind != Some(kind)
		{
			self.dismissed = false;
			self.selected = 0;
			self.follow = true;
		}
		self.channel = Some(channel);
		self.generation = state.generation;
		self.range = range;
		self.query = query.into();
		self.kind = Some(kind);
		let query = query.to_lowercase();
		let guild = state
			.channels
			.iter()
			.find(|c| c.id == channel)
			.and_then(|c| c.guild);
		let mut ranked: Vec<Ranked> = match kind {
			Kind::Game => {
				let mut out = Vec::with_capacity(EMOJI_LIMIT);
				for game in state.game_mentions.games() {
					if let Some(rank) = rank(&query, &game.name, Id(0)) {
						push_emoji(&mut out, (rank, 0, game.id.0), || {
							Candidate::Game(game.clone())
						});
					}
				}
				out
			}
			Kind::Time => {
				let now = time::OffsetDateTime::now_utc();
				if let Some(token) = time_suggestion_token(&query, now)
					&& let Some(expected) = draft.get(self.range.clone())
				{
					vec![(
						(0, 0, 0),
						Candidate::Timestamp {
							token,
							expected: expected.to_owned(),
							fingerprint: crate::timestamp_picker::fingerprint(draft),
						},
					)]
				} else {
					Vec::new()
				}
			}
			Kind::User => {
				let recency = recent_user_ranks(state, channel, users);
				let history = HistoryNicknames::new(state, channel);
				let source = MentionSource { state, channel };
				let mut ranked = users
					.iter()
					.filter_map(|user| {
						let label = mention_label_with(
							user.id,
							std::slice::from_ref(user),
							Some(&source),
							Some(&history),
						);
						let name = label.strip_prefix('@').unwrap_or(&label);
						rank(&query, name, user.id)
							.or_else(|| rank(&query, &user.name, user.id))
							.or_else(|| {
								let search = &state.member_search[0];
								(search.request.as_ref().is_some_and(|r| {
									r.channel == channel && r.query.to_lowercase() == query
								}) && search.rows.iter().any(|m| m.user.id == user.id))
								.then_some(0)
							})
							.map(|r| {
								(
									(r, 0, recency.get(&user.id).copied().unwrap_or(u64::MAX)),
									Candidate::User {
										user: user.clone(),
										name: name.to_owned(),
									},
								)
							})
					})
					.collect::<Vec<_>>();
				for role in known_roles(state, channel)
					.iter()
					.filter(|role| Some(role.id) != guild)
				{
					if let Some(rank) = rank(&query, &role.name, role.id) {
						ranked.push((
							(rank, 1, role.id.0),
							Candidate::Role {
								id: role.id,
								name: role.name.chars().take(120).collect(),
							},
						));
					}
				}
				if state.permission(channel, model::permissions::MENTION_EVERYONE) == Some(true) {
					for name in ["everyone", "here"] {
						if let Some(rank) = rank(&query, name, Id(0)) {
							ranked.push(((rank, 0, 0), Candidate::Mass { name }));
						}
					}
				}
				if !query.is_empty() && "game".starts_with(&query) {
					ranked.push((
						(0, if query == "game" { 0 } else { 2 }, 0),
						Candidate::GameSearch,
					));
				}
				for (name, candidate) in [("time", Candidate::Time), ("silent", Candidate::Silent)]
				{
					if (name != "silent" || (!self.editing && self.range.start == 0))
						&& let Some(rank) = rank(&query, name, Id(0))
					{
						ranked.push(((rank, if query == name { 0 } else { 2 }, 0), candidate));
					}
				}
				ranked
			}
			Kind::Channel => state
				.channels
				.iter()
				.filter(|c| {
					guild.is_some()
						&& c.guild == guild
						&& matches!(c.kind, 0 | 5 | 10..=12 | 15 | 16)
				})
				.filter_map(|c| {
					rank(&query, &c.name, c.id).map(|r| {
						(
							(r, 0, 0),
							Candidate::Channel {
								id: c.id,
								name: c.name.chars().take(120).collect(),
							},
						)
					})
				})
				.collect(),
			Kind::Emoji => {
				let mut out = Vec::with_capacity(EMOJI_LIMIT);
				for guild in &state.guilds {
					let source_match = rank(&query, &guild.name, Id(0)).map(|_| 2);
					for emoji in guild.emojis.iter().flatten() {
						if let Some(rank) = rank(&query, &emoji.name, Id(0)).or(source_match)
							&& emoji.valid()
							&& (state.can_send(channel)
								|| state
									.custom_emoji_unavailable_reason(channel, guild.id, emoji)
									.is_none())
							&& !(self.hide_nitro_emojis
								&& state.custom_emoji_requires_nitro(channel, guild.id, emoji))
						{
							push_emoji(&mut out, (rank, 0, emoji.id.0), || Candidate::Custom {
								id: emoji.id,
								name: emoji.name.clone(),
								animated: emoji.animated,
								image_fallback: !state
									.can_send_custom_emoji(channel, guild.id, emoji),
								server: guild.name.chars().take(120).collect(),
							});
						}
					}
				}
				for (index, ((text, _), code)) in crate::emoji_picker::standard()
					.iter()
					.zip(crate::emoji_picker::shortcodes())
					.enumerate()
				{
					let rank = crate::emoji_picker::discord_names()[index]
						.2
						.split(',')
						.filter_map(|alias| rank(&query, alias, Id(0)))
						.min();
					if let Some(rank) = rank {
						push_emoji(&mut out, (rank, 1, index as u64), || Candidate::Unicode {
							text,
							code,
						});
					}
				}
				out
			}
		};
		// An explicit snowflake can be referenced before its thread metadata is loaded.
		if kind == Kind::Channel
			&& guild.is_some()
			&& let Ok(id) = query.parse::<Id>()
			&& !state.channels.iter().any(|c| c.id == id)
		{
			ranked.push((
				(0, 0, 0),
				Candidate::Channel {
					id,
					name: format!("Unknown channel ({id})"),
				},
			));
		}
		ranked.sort_by_key(|(r, _)| *r);
		let limit = if matches!(kind, Kind::Emoji | Kind::Game) {
			EMOJI_LIMIT
		} else {
			SHORT_LIMIT
		};
		let candidates: Vec<Candidate> = ranked.into_iter().map(|(_, c)| c).take(limit).collect();
		if candidates != self.candidates {
			self.follow = true;
		}
		self.candidates = candidates;
		self.selected = self.selected.min(self.candidates.len().saturating_sub(1));
	}
	fn pick(&self, index: usize) -> Option<Pick> {
		self.candidates.get(index).cloned().map(|candidate| Pick {
			range: self.range.clone(),
			candidate,
		})
	}
	pub fn keys(&mut self, ctx: &egui::Context) -> Option<Pick> {
		if self.dismissed || egui::Popup::is_any_open(ctx) {
			return None;
		}
		// The text menu owns this frame when its opener is pressed. Leaving Escape for it
		// also means ignoring the remaining selection keys below, so a batched Enter cannot
		// accept a mention (or retry the game search) out from under the menu.
		let menu_key = crate::text_menu::menu_opening(ctx);
		if self.candidates.is_empty() {
			if self.kind == Some(Kind::Game) {
				ctx.input_mut(|i| {
					if menu_key {
						return;
					}
					if i.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
						self.dismissed = true;
					}
					if self.game_status == client_core::game_mentions::Status::Unavailable
						&& (i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
							|| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
					{
						self.retry_games = true;
					}
				});
			}
			return None;
		}
		ctx.input_mut(|input| {
			if menu_key {
				return None;
			}
			if input.consume_key(egui::Modifiers::NONE, egui::Key::Escape) {
				self.dismissed = true;
				return None;
			}
			if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
				self.selected = (self.selected + 1) % self.candidates.len();
				self.follow = true;
			}
			if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
				self.selected = (self.selected + self.candidates.len() - 1) % self.candidates.len();
				self.follow = true;
			}
			if input.consume_key(egui::Modifiers::NONE, egui::Key::Tab)
				|| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
			{
				return self.pick(self.selected);
			}
			None
		})
	}
	/// Float the suggestions above `anchor` (the composer frame) so the input never grows.
	pub fn show(
		&mut self,
		ui: &mut egui::Ui,
		anchor: egui::Rect,
		avatars: &mut Avatars,
		demo: bool,
	) -> Option<Pick> {
		if self.dismissed || (self.candidates.is_empty() && self.kind != Some(Kind::Game)) {
			return None;
		}
		let colors = crate::design::palette(ui);
		let bounds = ui.ctx().content_rect().shrink(8.0);
		let width = anchor.width().min(bounds.width());
		const HEADER: f32 = 34.0;
		const PADDING: f32 = 8.0;
		let rows = (self.candidates.len().max(1) as f32)
			.min(VISIBLE_ROWS)
			.min(((bounds.height() - HEADER - PADDING) / ROW).max(1.0));
		let height = (HEADER + rows * ROW + PADDING).min(bounds.height());
		let x = anchor
			.left()
			.clamp(bounds.left(), (bounds.right() - width).max(bounds.left()));
		let y = (anchor.top() - 8.0 - height).max(bounds.top());
		let header = match self.kind {
			Some(Kind::Game) => {
				crate::i18n::translate_args("game-mentions-header", &[("query", &self.query)])
			}
			Some(Kind::Channel) => "TEXT CHANNELS".to_owned(),
			Some(Kind::Emoji) => format!("EMOJI MATCHING :{}", self.query),
			_ => "MENTIONS".to_owned(),
		};
		let mut picked = None;
		let follow = std::mem::take(&mut self.follow);
		let selected = self.selected;
		egui::Area::new(egui::Id::unique(("composer-autocomplete", self.channel)))
			.kind(egui::UiKind::Popup)
			.order(egui::Order::Foreground)
			.fixed_pos(egui::pos2(x, y))
			.constrain_to(bounds)
			.interactable(true)
			.show(ui.ctx(), |ui| {
				egui::Frame::new()
					.fill(colors.sidebar)
					.stroke(egui::Stroke::new(1.0, colors.border))
					.corner_radius(8)
					.shadow(egui::epaint::Shadow {
						offset: [0, 8],
						blur: 24,
						spread: 0,
						color: egui::Color32::from_black_alpha(96),
					})
					.show(ui, |ui| {
						ui.set_width(width - 2.0);
						ui.style_mut().interaction.selectable_labels = false;
						ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
						ui.allocate_ui_with_layout(
							egui::vec2(width - 2.0, HEADER),
							egui::Layout::left_to_right(egui::Align::Center),
							|ui| {
								ui.add_space(12.0);
								ui.add(
									egui::Label::new(crate::design::eyebrow(
										ui,
										header,
										colors.muted,
									))
									.truncate(),
								);
								if self.kind != Some(Kind::Game) {
									ui.with_layout(
										egui::Layout::right_to_left(egui::Align::Center),
										|ui| {
											ui.add_space(12.0);
											ui.label(
												egui::RichText::new(crate::i18n::translate(
													"mentions-show-choose-tab-enter-insert-esc",
												))
												.size(11.0)
												.color(colors.muted),
											);
										},
									);
								}
							},
						);
						egui::ScrollArea::vertical()
							.id_salt(("composer-autocomplete", self.kind, &self.query))
							.max_height(rows * ROW)
							.auto_shrink([false, false])
							.show(ui, |ui| {
								ui.set_width(width - 2.0);
								if self.candidates.is_empty() {
									ui.horizontal_wrapped(|ui| {
										ui.add_space(12.0);
										let key = match self.game_status {
											client_core::game_mentions::Status::Idle
											| client_core::game_mentions::Status::Loading => "game-mentions-loading",
											client_core::game_mentions::Status::Unavailable => {
												"game-mentions-unavailable"
											}
											client_core::game_mentions::Status::Ready => {
												"game-mentions-empty"
											}
										};
										ui.label(crate::i18n::translate(key));
										if self.game_status
											== client_core::game_mentions::Status::Unavailable
											&& ui
												.button(crate::i18n::translate(
													"game-mentions-retry",
												))
												.clicked()
										{
											self.retry_games = true;
										}
									});
								}
								for (index, candidate) in self.candidates.iter().enumerate() {
									let response = row(
										ui,
										candidate,
										index == selected,
										avatars,
										demo,
										&colors,
										width - 2.0,
									);
									if index == selected && follow {
										response.scroll_to_me(None);
									}
									if response.clicked() {
										picked = Some(index);
									}
								}
							});
						ui.add_space(PADDING);
					});
			});
		picked.and_then(|index| self.pick(index))
	}
}
fn row(
	ui: &mut egui::Ui,
	candidate: &Candidate,
	selected: bool,
	avatars: &mut Avatars,
	demo: bool,
	colors: &crate::design::Palette,
	width: f32,
) -> egui::Response {
	let (rect, response) = ui.allocate_exact_size(egui::vec2(width, ROW), egui::Sense::click());
	if !ui.is_rect_visible(rect) {
		return response;
	}
	if selected || response.hovered() {
		ui.painter().rect_filled(
			rect.shrink2(egui::vec2(8.0, 1.0)),
			6,
			if selected {
				colors.selected
			} else {
				colors.hover
			},
		);
	}
	let icon = egui::Rect::from_center_size(
		egui::pos2(rect.left() + 12.0 + 8.0 + 12.0, rect.center().y),
		egui::Vec2::splat(24.0),
	);
	let text_left = icon.right() + 10.0;
	let source = match candidate {
		Candidate::Custom { server, .. } => Some(server.as_str()),
		Candidate::Role { .. } => Some("Role"),
		_ => None,
	};
	let primary = match candidate {
		Candidate::Silent | Candidate::Time | Candidate::Timestamp { .. } => {
			let (icon_kind, label) = if matches!(candidate, Candidate::Silent) {
				(crate::icons::Icon::Bell, "mention-shortcut-silent")
			} else {
				(crate::icons::Icon::Calendar, "mention-shortcut-time")
			};
			crate::icons::paint(ui.painter(), icon_kind, icon.shrink(2.0), colors.muted);
			crate::i18n::translate(label)
		}
		Candidate::GameSearch => {
			crate::icons::paint(
				ui.painter(),
				crate::icons::Icon::GameController,
				icon.shrink(2.0),
				colors.muted,
			);
			"@game".into()
		}
		Candidate::Game(game) => {
			let mut child = ui.new_child(egui::UiBuilder::new().max_rect(icon));
			avatars.show_icon(&mut child, Some(game.icon_key()), 24.0, demo, &game.name);
			game.name.clone()
		}
		Candidate::User { user, name } => {
			let mut child = ui.new_child(egui::UiBuilder::new().max_rect(icon));
			avatars.show(&mut child, user, 24.0, demo);
			name.clone()
		}
		Candidate::Mass { .. } | Candidate::Role { .. } => {
			let name = match candidate {
				Candidate::Mass { name } => *name,
				Candidate::Role { name, .. } => name.as_str(),
				_ => unreachable!(),
			};
			ui.painter()
				.circle_filled(icon.center(), 12.0, colors.accent);
			ui.painter().text(
				icon.center(),
				egui::Align2::CENTER_CENTER,
				"@",
				egui::FontId::new(
					16.0,
					crate::design::ink_family(
						ui,
						crate::design::Weight::Regular,
						colors.accent_text,
						colors.accent,
					),
				),
				colors.accent_text,
			);
			format!("@{name}")
		}
		Candidate::Channel { name, .. } => {
			crate::icons::paint(
				ui.painter(),
				crate::icons::Icon::Hash,
				icon.shrink(2.0),
				colors.muted,
			);
			name.clone()
		}
		Candidate::Unicode { text, code } => {
			match crate::emoji::image(ui.ctx(), text, 24.0) {
				Some(image) => image.paint_at(ui, icon),
				None => {
					ui.painter().text(
						icon.center(),
						egui::Align2::CENTER_CENTER,
						*text,
						egui::FontId::proportional(18.0),
						colors.text,
					);
				}
			}
			(*code).to_owned()
		}
		Candidate::Custom { id, name, .. } => {
			match avatars.custom_image(ui.ctx(), *id, 24.0, demo) {
				Some(image) => image.paint_at(ui, icon),
				None => {
					ui.painter().rect_filled(icon, 4, colors.hover);
				}
			}
			format!(":{name}:")
		}
	};
	let font = egui::FontId::new(15.0, crate::design::medium_family(ui.ctx()));
	let galley = ui.painter().layout_no_wrap(
		primary,
		font,
		if selected {
			colors.text_strong
		} else {
			colors.text
		},
	);
	let max_text = rect.right() - 12.0 - text_left;
	let clip = egui::Rect::from_min_max(
		egui::pos2(text_left, rect.top()),
		egui::pos2(text_left + max_text.max(0.0), rect.bottom()),
	);
	ui.painter().with_clip_rect(clip).galley(
		egui::pos2(
			text_left,
			if source.is_some() {
				rect.top() + 1.0
			} else {
				rect.center().y - galley.size().y / 2.0
			},
		),
		galley,
		colors.text,
	);
	if let Some(source) = source {
		ui.painter().with_clip_rect(clip).text(
			egui::pos2(text_left, rect.bottom() - 2.0),
			egui::Align2::LEFT_BOTTOM,
			source,
			egui::FontId::proportional(11.0),
			colors.muted,
		);
	}
	response.widget_info(|| {
		egui::WidgetInfo::selected(
			egui::Role::Button,
			true,
			selected,
			match candidate {
				Candidate::GameSearch => "@game, search games".into(),
				Candidate::Silent => crate::i18n::translate("mention-shortcut-silent"),
				Candidate::Time | Candidate::Timestamp { .. } => {
					crate::i18n::translate("mention-shortcut-time")
				}
				Candidate::Game(game) => format!("{}, game", game.name),
				Candidate::User { name, .. } => name.clone(),
				Candidate::Mass { name } => format!("@{name}"),
				Candidate::Role { name, .. } => format!("@{name}, role"),
				Candidate::Channel { name, .. } => name.clone(),
				Candidate::Unicode { code, .. } => (*code).to_owned(),
				Candidate::Custom { name, server, .. } => format!("{name} from {server}"),
			},
		)
	});
	response
}

#[cfg(test)]
mod tests {
	use super::*;
	use model::Channel;

	fn fixed_now() -> time::OffsetDateTime {
		time::Date::from_calendar_date(2026, time::Month::March, 8)
			.unwrap()
			.with_time(time::Time::from_hms(5, 30, 0).unwrap())
			.assume_utc()
	}

	#[test]
	fn duration_time_queries_parse_units_and_reject_invalid_or_unbounded_values() {
		for (input, expected, has_seconds) in [
			("24m", 1_440, false),
			("1h 30m", 5_400, false),
			("1.5 hours", 5_400, false),
			("2 weeks", 1_209_600, false),
			("-30s", -30, true),
		] {
			assert_eq!(
				parse_duration(input),
				Some((expected, has_seconds)),
				"{input}"
			);
		}
		let too_long = "1".repeat(65);
		for input in [
			"",
			"1m trailing",
			"1.",
			".5h",
			"1fortnight",
			"999999d",
			too_long.as_str(),
		] {
			assert_eq!(parse_duration(input), None, "{input}");
		}
	}

	#[test]
	fn fixed_utc_times_resolve_to_the_next_occurrence() {
		let now = fixed_now();
		let utc = time::UtcOffset::UTC;
		let plus_two = time::UtcOffset::from_hms(2, 0, 0).unwrap();
		let march_eighth = time::Date::from_calendar_date(2026, time::Month::March, 8).unwrap();
		let march_ninth = march_eighth.next_day().unwrap();
		let expected =
			|date, clock, offset| date.with_time(clock).assume_offset(offset).unix_timestamp();
		assert_eq!(
			parse_fixed_zoned_time("UTC 02:45", now),
			Some(expected(
				march_ninth,
				time::Time::from_hms(2, 45, 0).unwrap(),
				utc
			))
		);
		assert_eq!(
			parse_fixed_zoned_time("0300 GMT+2", now),
			Some(expected(
				march_ninth,
				time::Time::from_hms(3, 0, 0).unwrap(),
				plus_two
			))
		);
		assert_eq!(
			parse_fixed_zoned_time("GMT+2 3:00 PM", now),
			Some(expected(
				march_eighth,
				time::Time::from_hms(15, 0, 0).unwrap(),
				plus_two
			))
		);
		assert!(parse_fixed_zoned_time("UTC+14:30 02:45", now).is_none());
		assert!(parse_fixed_zoned_time("Europe/Berlin 15:00", now).is_none());
	}

	#[test]
	fn time_autocomplete_preserves_exact_range_and_rejects_stale_drafts() {
		let state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let draft = "hello @time 24m!";
		assert_eq!(
			query(draft, draft.chars().count() - 1),
			Some((6..15, "24m", Kind::Time))
		);
		assert_eq!(query("@time", 5), Some((0..5, "time", Kind::User)));
		let mut menu = Menu::default();
		menu.refresh(&state, channel, draft, Some(draft.chars().count() - 1), &[]);
		let index = menu
			.candidates
			.iter()
			.position(|candidate| matches!(candidate, Candidate::Timestamp { .. }))
			.unwrap();
		let pick = menu.pick(index).unwrap();
		let mut unchanged = draft.to_owned();
		assert!(insert(&mut unchanged, pick.clone(), false, 4096).is_some());
		assert!(unchanged.starts_with("hello <t:"));
		assert!(unchanged.ends_with(":s> !"));
		let mut changed_elsewhere = "world @time 24m!".to_owned();
		assert_eq!(insert(&mut changed_elsewhere, pick, false, 4096), None);
	}

	#[test]
	fn composer_shortcuts_respect_position_edits_and_conversation_identity() {
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let mut menu = Menu::default();
		for (draft, editing, offered) in [
			("@si", false, true),
			("hi @si", false, false),
			("@si", true, false),
		] {
			menu.editing = editing;
			menu.refresh(&state, channel, draft, Some(draft.chars().count()), &[]);
			assert_eq!(
				menu.candidates
					.iter()
					.any(|c| matches!(c, Candidate::Silent)),
				offered
			);
		}
		let draft = "hi @ti";
		menu.refresh(&state, channel, draft, Some(draft.chars().count()), &[]);
		let at = menu
			.candidates
			.iter()
			.position(|c| matches!(c, Candidate::Time))
			.unwrap();
		let mut picker = crate::timestamp_picker::Picker::default();
		let target = crate::timestamp_picker::Target {
			generation: state.generation,
			channel,
			editing: None,
		};
		let mut draft = draft.to_owned();
		assert!(
			picker
				.accept(&mut draft, menu.pick(at).unwrap(), target, 64)
				.is_none()
		);
		assert_eq!(draft, "hi @ti");
		assert!(picker.is_open());
		let ctx = egui::Context::default();
		assert!(
			picker
				.show(
					&ctx,
					crate::timestamp_picker::Target {
						generation: target.generation + 1,
						..target
					}
				)
				.is_none()
		);
		assert!(!picker.is_open());
		let mut view = crate::MessagingUi {
			navigation_channel: Some(channel),
			..Default::default()
		};
		view.timestamp_picker
			.accept(&mut draft, menu.pick(at).unwrap(), target, 64);
		state.drafts.insert(channel, draft.clone());
		state.open_home();
		ctx.run_ui(Default::default(), |ui| {
			let _ = view.show(ui, &mut state);
		})
		.drop_without_applying_deltas();
		assert!(!view.timestamp_picker.is_open());
		let _ = state.select(channel);
		ctx.run_ui(Default::default(), |ui| {
			let _ = view.show(ui, &mut state);
		})
		.drop_without_applying_deltas();
		assert!(!view.timestamp_picker.is_open());
		assert_eq!(state.drafts[&channel], draft);
	}

	#[test]
	fn self_sent_messages_never_mention_viewer() {
		let state = test_support::demo_state();
		let viewer = state.user.as_ref().unwrap();
		let mut message = test_support::message(1, model::Id(20));
		message.author = viewer.clone();
		message.mentions = vec![viewer.clone()];
		message.mention_everyone = true;
		message.mention_roles = vec![Id(1548470397144666162)];
		assert!(!crate::timeline::mentions_viewer(&message, &state));
	}

	#[test]
	fn game_empty_search_keeps_editor_keys_unless_retrying() {
		use client_core::game_mentions::Status;
		for status in [
			Status::Idle,
			Status::Loading,
			Status::Ready,
			Status::Unavailable,
		] {
			for key in [egui::Key::Enter, egui::Key::Tab, egui::Key::Escape] {
				let mut menu = Menu {
					kind: Some(Kind::Game),
					game_status: status,
					..Default::default()
				};
				let ctx = egui::Context::default();
				let output = ctx.run_ui(
					egui::RawInput {
						events: vec![egui::Event::Key {
							key,
							physical_key: None,
							pressed: true,
							repeat: false,
							modifiers: egui::Modifiers::NONE,
						}],
						..Default::default()
					},
					|_| {
						assert!(menu.keys(&ctx).is_none());
						let retry = key != egui::Key::Escape && status == Status::Unavailable;
						assert_eq!(menu.retry_games, retry);
						assert_eq!(menu.dismissed, key == egui::Key::Escape);
						assert_eq!(
							ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, key)),
							key != egui::Key::Escape && !retry
						);
					},
				);
				output.drop_without_applying_deltas();
			}
		}
	}

	#[test]
	fn menu_key_frame_keeps_selection_keys_out_of_mentions() {
		use client_core::game_mentions::Status;
		let key = |key| egui::Event::Key {
			key,
			physical_key: None,
			pressed: true,
			repeat: false,
			modifiers: egui::Modifiers::NONE,
		};
		// Menu, Escape, ArrowDown, and Enter in one frame: the text menu owns the
		// frame, so nothing is accepted or moved and Escape is left for the menu.
		let mut menu = Menu::default();
		let users = vec![user(1, "Zoe"), user(2, "Zoë")];
		menu.refresh(&State::default(), Id(1), "čau @Zo", Some(7), &users);
		assert!(!menu.candidates.is_empty());
		let selected = menu.selected;
		let ctx = egui::Context::default();
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![
					key(egui::Key::Menu),
					key(egui::Key::Escape),
					key(egui::Key::ArrowDown),
					key(egui::Key::Enter),
				],
				..Default::default()
			},
			|_| {
				assert!(menu.keys(&ctx).is_none());
				assert!(!menu.dismissed);
				assert_eq!(menu.selected, selected);
				assert!(ctx.input(|i| i.key_pressed(egui::Key::Escape)));
				assert!(ctx.input(|i| i.key_pressed(egui::Key::Enter)));
			},
		);
		output.textures_delta.clear();
		// The first case left its keys held; clear them so this case's Menu press is
		// not rewritten as a repeat.
		ctx.input_mut(|input| input.keys_down.clear());
		// The empty Game branch likewise leaves its Enter retry alone that frame.
		let mut game_menu = Menu {
			kind: Some(Kind::Game),
			game_status: Status::Unavailable,
			..Default::default()
		};
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![
					key(egui::Key::Menu),
					key(egui::Key::Escape),
					key(egui::Key::Enter),
				],
				..Default::default()
			},
			|_| {
				assert!(game_menu.keys(&ctx).is_none());
				assert!(!game_menu.dismissed);
				assert!(!game_menu.retry_games);
				assert!(ctx.input(|i| i.key_pressed(egui::Key::Enter)));
			},
		);
		output.textures_delta.clear();
	}

	#[test]
	fn game_pointer_selection_uses_the_composer_without_sending() {
		let mut state = test_support::demo_state();
		debug_pointer_check(&mut state, Id(20));
	}

	#[test]
	fn game_search_bounds_large_catalog_and_reuses_results() {
		let mut state = test_support::demo_state();
		state.game_mentions.finish(Ok((1..=24_000)
			.map(|id| model::GameMention {
				id: Id(id),
				name: format!("Many Game {id}"),
				icon: None,
			})
			.collect()));
		let mut menu = Menu::default();
		menu.refresh(&state, Id(20), "@game many", Some(10), &[]);
		assert_eq!(menu.candidates.len(), EMOJI_LIMIT);
		let candidates = menu.candidates.as_ptr();
		menu.refresh(&state, Id(20), "@game many", Some(10), &[]);
		assert_eq!(candidates, menu.candidates.as_ptr());
	}

	#[test]
	fn game_search_inserts_a_wire_token_and_keeps_other_draft_text() {
		let mut state = test_support::demo_state();
		state.game_mentions.finish(Ok(vec![
			model::GameMention {
				id: Id(42),
				name: "Deadlock".into(),
				icon: None,
			},
			model::GameMention {
				id: Id(43),
				name: "Red Dead Redemption 2".into(),
				icon: None,
			},
		]));
		let mut menu = Menu::default();
		let channel = Id(20);
		let mut draft = "Play @game".to_owned();
		menu.refresh(&state, channel, &draft, Some(draft.chars().count()), &[]);
		assert!(matches!(menu.candidates[0], Candidate::GameSearch));
		let cursor = insert(&mut draft, menu.pick(0).unwrap(), false, 4096).unwrap();
		assert_eq!(draft, "Play @game ");
		menu.refresh(&state, channel, &draft, Some(cursor), &[]);
		assert!(menu.needs_games());
		assert_eq!(menu.member_query(), "");
		draft = "Play @game dea tonight".into();
		menu.refresh(&state, channel, &draft, Some("Play @game dea".len()), &[]);
		assert_eq!(menu.candidates[0].id(), Id(42));
		insert(&mut draft, menu.pick(0).unwrap(), false, 4096).unwrap();
		assert_eq!(draft, "Play <@$42>  tonight");
		assert!(model::mentioned_role_ids(&draft).is_empty());
	}

	#[test]
	fn game_queries_allow_spaces_and_unicode_but_stay_bounded() {
		assert!(matches!(
			query("@game Dead Space", 16),
			Some((_, "Dead Space", Kind::Game))
		));
		assert!(matches!(
			query("hi @game 界", 10),
			Some((_, "界", Kind::Game))
		));
		for draft in ["mail@game dea", "@game bad\nname", "@game <@42>"] {
			assert!(query(draft, draft.chars().count()).is_none());
		}
		let long = format!("@game {}", "x".repeat(65));
		assert!(query(&long, long.len()).is_none());
	}

	#[test]
	fn game_keyboard_selection_and_catalog_arrival_refresh_the_picker() {
		let mut state = test_support::demo_state();
		let mut menu = Menu::default();
		menu.refresh(&state, Id(20), "@game dea", Some(9), &[]);
		assert!(menu.candidates.is_empty());
		state.game_mentions.finish(Ok(vec![model::GameMention {
			id: Id(42),
			name: "Deadlock".into(),
			icon: None,
		}]));
		menu.refresh(&state, Id(20), "@game dea", Some(9), &[]);
		let ctx = egui::Context::default();
		let output = ctx.run_ui(
			egui::RawInput {
				events: vec![egui::Event::Key {
					key: egui::Key::Enter,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}],
				..Default::default()
			},
			|_| {
				let pick = menu.keys(&ctx).unwrap();
				assert_eq!(pick.candidate.token(), "<@$42> ");
				assert!(!ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)));
			},
		);
		output.drop_without_applying_deltas();
	}

	#[test]
	fn pill_fingerprints_follow_navigation_metadata_without_message_churn() {
		let mut state = test_support::demo_state();
		let messages = [
			("<#28>", Id(20)),
			("https://discord.com/channels/10/27/501", Id(20)),
			("https://discord.com/channels/10/27/501", Id(999)),
			("Plain text", Id(20)),
		]
		.map(|(content, channel)| {
			let mut message = test_support::message(600, channel);
			message.content = content.into();
			message
		});
		let fingerprints = |state: &State| {
			messages
				.each_ref()
				.map(|message| presentation_fingerprint(state, message))
		};
		let before = fingerprints(&state);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::Message(test_support::message(601, Id(20))),
		});
		assert_eq!(fingerprints(&state), before);
		for (id, name, kind, parent) in [
			(28, "Renamed thread", 11, 20),
			(28, "Renamed thread", 12, 20),
			(28, "Renamed thread", 11, 26),
			(26, "Longer forum parent name", 15, 24),
		] {
			let before = fingerprints(&state);
			let mut updated = state.channel(Id(id)).unwrap().clone();
			updated.name = name.into();
			updated.kind = kind;
			updated.parent_id = Some(Id(parent));
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::ChannelCreated(updated),
			});
			let after = fingerprints(&state);
			assert!(before[..3].iter().zip(&after[..3]).all(|(a, b)| a != b));
			assert_eq!(before[3], after[3]);
		}
		let before = fingerprints(&state);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::GuildChanged(model::GuildPatch {
				banner: model::Patch::Absent,
				id: Id(10),
				name: model::Patch::Value("Longer foreign server name".into()),
				icon: model::Patch::Value("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
				default_message_notifications: model::Patch::Absent,
				premium_tier: model::Patch::Absent,
				premium_subscription_count: model::Patch::Absent,
				premium_progress_bar_enabled: model::Patch::Absent,
			}),
		});
		assert_ne!(fingerprints(&state)[2], before[2]);
		let before = fingerprints(&state);
		let mut source = state.channel(Id(20)).unwrap().clone();
		source.id = Id(999);
		state.apply(client_core::Envelope {
			generation: state.generation,
			event: client_core::Event::ChannelCreated(source),
		});
		assert_ne!(fingerprints(&state)[2], before[2]);
	}

	#[test]
	fn pill_fingerprints_cover_retained_reference_names_and_bound_source_scanning() {
		let mut state = test_support::demo_state();
		let mut message = test_support::message(600, Id(20));
		message.content = "<#77> <#78>".into();
		for id in [77, 78] {
			let before = presentation_fingerprint(&state, &message);
			let Some(client_core::Command::ChannelAction { request, .. }) =
				state.request_channel_reference(Id(10), Id(id))
			else {
				panic!("synthetic reference request");
			};
			let mut thread = state.channel(Id(28)).unwrap().clone();
			thread.id = Id(id);
			thread.name = format!("Resolved thread {id}");
			state.apply(client_core::Envelope {
				generation: state.generation,
				event: client_core::Event::ChannelAction(
					client_core::channel_actions::Event::Finished {
						guild: Id(10),
						channel: Id(id),
						request,
						result: Ok(client_core::channel_actions::Outcome::Channel {
							channel: Box::new(thread),
							permissions: None,
						}),
					},
				),
			});
			assert_ne!(presentation_fingerprint(&state, &message), before);
		}
		assert!(state.channel(Id(77)).is_none());
		assert_eq!(
			state.channel_reference_name(Id(77)),
			Some("Resolved thread 77")
		);
		message.content = format!(
			"{}é<#28> https://discord.com/channels/10/27/501",
			"a".repeat(crate::markdown::MAX_INPUT - 1)
		);
		let before = presentation_fingerprint(&state, &message);
		state.invalidate_navigation();
		assert_eq!(presentation_fingerprint(&state, &message), before);
	}

	#[test]
	fn loaded_members_remain_suggested_and_admitted_beyond_the_candidate_cap() {
		let mut state = test_support::demo_state();
		// Synthetic authenticated reducer state; no transport consumes these commands.
		state.demo = false;
		state.auth = client_core::auth::AuthState::Authenticated;
		state.gateway_connected = true;
		let channel = state.selected.unwrap();
		let guild = state.channel(channel).unwrap().guild;
		let make_member = |id| model::Member {
			user: user(id, &format!("Member{id}")),
			roles: vec![],
			nick: None,
			status: None,
			custom_status: None,
			activities: vec![],
			clients: Default::default(),
		};
		let target = Id(20199);
		state.members = Some(model::MemberList {
			guild,
			channel,
			request: 1,
			start: 0,
			total: 200,
			lazy: false,
			freshness: model::Freshness::Fresh,
			groups: vec![],
			ranges: vec![],
			slots: (20000..20200)
				.map(|id| Some(model::MemberSlot::Person(make_member(id))))
				.collect(),
		});
		for id in 30000..30256 {
			let mut message = test_support::message(id, channel);
			message.author = user(id, "Synthetic recent speaker");
			state.timeline.insert(message, false, false).unwrap();
		}
		let users = known_users(&state, channel);
		assert!(
			users.iter().any(|user| user.id == target),
			"recent authors cannot displace loaded members"
		);
		let mut menu = Menu::default();
		menu.refresh(&state, channel, "@Member20199", Some(12), &users);
		assert!(
			menu.candidates
				.iter()
				.any(|candidate| candidate.id() == target)
		);
		// Search results and the member window together can exceed the candidate cap.
		state.member_search[0].request = Some(client_core::member_search::Request {
			guild: guild.unwrap(),
			channel,
			query: "Member".into(),
			users: vec![],
			nonce: 1,
			slot: 0,
		});
		state.member_search[0].rows = (40000..40100).map(make_member).collect();
		assert_eq!(known_users(&state, channel).len(), 256);
		assert!(
			!known_users(&state, channel)
				.iter()
				.any(|user| user.id == target)
		);
		let mut view = crate::MessagingUi::default();
		let mut commands = vec![];
		view.apply_extension_app_action(
			&mut state,
			extensions::AppAction::RequestProfile {
				user_id: target.to_string(),
				guild_id: None,
			},
			&mut commands,
		)
		.unwrap();
		assert!(!commands.is_empty());
		commands.clear();
		view.apply_extension_account_action(
			&mut state,
			extensions::AppAction::SetUserBlocked {
				user_id: target.to_string(),
				blocked: true,
			},
			&mut commands,
		)
		.unwrap();
		assert!(
			matches!(&commands[..], [client_core::Command::UserAction { action: client_core::user_actions::Action::Block { user, blocked: true }, .. }] if *user == target)
		);
	}

	#[test]
	fn mention_matches_prefer_recent_conversation_users_after_match_quality() {
		let mut state = test_support::demo_state();
		let channel = state.selected.unwrap();
		let old = user(40001, "AlexOlder");
		let recent = user(40002, "BAlexRecent");
		for (id, author) in [(40001, old.clone()), (40002, recent.clone())] {
			let mut message = test_support::message(id, channel);
			message.author = author;
			state.timeline.insert(message, false, false).unwrap();
		}
		let mut menu = Menu::default();
		menu.refresh(
			&state,
			channel,
			"@lex",
			Some(4),
			&[old.clone(), recent.clone()],
		);
		assert_eq!(menu.candidates[0].id(), recent.id);
		menu.refresh(&state, channel, "@Al", Some(3), &[recent, old.clone()]);
		assert_eq!(menu.candidates[0].id(), old.id);
	}

	#[test]
	fn cross_server_emoji_search_names_sources_bounds_and_account_reset() {
		let mut state = State {
			channels: vec![channel(1, None, 1, "DM"), channel(2, None, 3, "Group DM")],
			guilds: [20, 10]
				.into_iter()
				.map(|id| model::Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: Id(id),
					name: format!("Source{id}"),
					icon: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
					emojis: Some(
						(1..=300)
							.map(|index| model::CustomEmoji {
								id: Id(id * 1000 + index),
								name: "same_wave".into(),
								animated: id == 10,
								available: true,
								managed: false,
								roles: Some(vec![]),
							})
							.collect(),
					),
				})
				.collect(),
			..State::default()
		};
		let mut menu = Menu::default();
		menu.refresh(&state, Id(1), ":same", Some(5), &[]);
		assert_eq!(menu.candidates.len(), EMOJI_LIMIT);
		assert_eq!(menu.candidates[0].id(), Id(10001));
		assert!(
			matches!(&menu.candidates[0], Candidate::Custom { server, .. } if server == "Source10")
		);
		let ids = menu
			.candidates
			.iter()
			.map(Candidate::id)
			.collect::<Vec<_>>();
		state.guilds.reverse();
		for guild in &mut state.guilds {
			guild.emojis.as_mut().unwrap().reverse();
		}
		state.invalidate_navigation();
		menu.refresh(&state, Id(1), ":same", Some(5), &[]);
		assert_eq!(
			menu.candidates
				.iter()
				.map(Candidate::id)
				.collect::<Vec<_>>(),
			ids
		);
		let mut draft = ":same".into();
		insert(&mut draft, menu.pick(0).unwrap(), true, 4096).unwrap();
		assert_eq!(
			draft,
			r"[same\_wave](https://cdn.discordapp.com/emojis/10001.gif?size=48) "
		);
		menu.refresh(&state, Id(2), ":source20", Some(9), &[]);
		assert_eq!(menu.candidates[0].id(), Id(20001));
		assert!(menu.candidates.iter().all(
			|candidate| matches!(candidate, Candidate::Custom { server, .. } if server == "Source20")
		));
		menu.selected = 10;
		menu.dismissed = true;
		state.generation += 1;
		menu.refresh(&state, Id(2), ":source20", Some(9), &[]);
		assert_eq!(menu.selected, 0);
		assert!(!menu.dismissed);
		state
			.guilds
			.iter_mut()
			.find(|g| g.id == Id(20))
			.unwrap()
			.emojis = None;
		menu.refresh(&state, Id(2), ":source20", Some(9), &[]);
		assert!(menu.candidates.is_empty());
	}
	#[test]
	fn composer_enter_accepts_profile_channel_and_mass_mentions() {
		for (draft, expected, guild, kind) in [
			("@Zo", "<@42> ", None, 1),
			("#Zo", "<#42> ", Some(Id(9)), 0),
			("@eve", "@everyone ", Some(Id(9)), 0),
			("@si", "@silent ", None, 1),
			("@time", "@time", None, 1),
		] {
			let ctx = egui::Context::default();
			let mut state = State {
				selected: Some(Id(1)),
				user: Some(user(7, "Synthetic owner")),
				freshness: model::Freshness::Fresh,
				gateway_connected: true,
				auth: client_core::auth::AuthState::Authenticated,
				..State::default()
			};
			state.channels.push(model::Channel {
				user_limit: None,
				bitrate: None,
				slowmode: 0,
				last_message: None,
				id: Id(1),
				guild,
				parent_id: None,
				position: 0,
				name: "Synthetic DM".into(),
				kind,
				recipients: vec![user(42, "Zoe")],
				member_list_id: None,
				tags: None,
				message_count: None,
				icon: None,
				owner: None,
			});
			if let Some(guild) = guild {
				use model::permissions as p;
				state.channels.push(channel(42, Some(guild), 0, "Zoe"));
				state.guilds.push(model::Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: guild,
					name: "Synthetic guild".into(),
					icon: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
					emojis: None,
				});
				state
					.permissions
					.replace(p::Snapshot {
						guilds: vec![p::Guild {
							id: guild,
							owner: Some(Id(8)),
							roles: Some(vec![p::Role {
								id: guild,
								name: String::new(),
								color: 0,
								secondary_color: None,
								tertiary_color: None,
								position: 0,
								hoist: false,
								managed: false,
								bits: p::VIEW_CHANNEL | p::SEND_MESSAGES | p::MENTION_EVERYONE,
							}]),
							member: Some(p::Member {
								roles: vec![],
								timeout_until: None,
							}),
						}],
						channels: vec![p::Channel {
							id: Id(1),
							guild,
							overwrites: Some(vec![]),
						}],
					})
					.unwrap();
			}
			assert!(state.can_compose(Id(1)));
			state.drafts.insert(Id(1), draft.into());
			let mut view = crate::MessagingUi::default();
			let mut commands = Vec::new();
			let mut editor = egui::Id::NULL;
			let mut output = ctx.run_ui(Default::default(), |ui| {
				editor = ui.make_persistent_id("message-input");
				view.composer(ui, &mut state, Id(1), &ctx, &mut commands);
			});
			output.textures_delta.clear();
			ctx.memory_mut(|m| m.request_focus(editor));
			let mut edit_state = egui::text_edit::TextEditState::load(&ctx, editor).unwrap();
			edit_state
				.cursor
				.set_char_range(Some(egui::text::CCursorRange::one(
					egui::text::CCursor::end_of_str(draft),
				)));
			edit_state.store(&ctx, editor);
			let mut output = ctx.run_ui(
				egui::RawInput {
					events: vec![egui::Event::Key {
						key: egui::Key::Enter,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					}],
					..Default::default()
				},
				|ui| view.composer(ui, &mut state, Id(1), &ctx, &mut commands),
			);
			output.textures_delta.clear();
			assert!(commands.is_empty());
			assert_eq!(state.drafts[&Id(1)], expected);
			if draft == "@time" {
				assert!(view.timestamp_picker.is_open());
				for key in [egui::Key::Enter, egui::Key::Escape] {
					ctx.run_ui(
						egui::RawInput {
							events: vec![egui::Event::Key {
								key,
								physical_key: None,
								pressed: true,
								repeat: false,
								modifiers: egui::Modifiers::NONE,
							}],
							..Default::default()
						},
						|ui| view.composer(ui, &mut state, Id(1), &ctx, &mut commands),
					)
					.drop_without_applying_deltas();
					assert!(commands.is_empty());
					assert_eq!(state.drafts[&Id(1)], draft);
				}
				assert!(!view.timestamp_picker.is_open());
				// Reopen and activate the actual Insert button, exercising the modal-to-composer handoff.
				let mut menu = Menu::default();
				menu.refresh(&state, Id(1), draft, Some(draft.chars().count()), &[]);
				let index = menu
					.candidates
					.iter()
					.position(|c| matches!(c, Candidate::Time))
					.unwrap();
				view.timestamp_picker.accept(
					state.drafts.get_mut(&Id(1)).unwrap(),
					menu.pick(index).unwrap(),
					crate::timestamp_picker::Target {
						generation: state.generation,
						channel: Id(1),
						editing: None,
					},
					4096,
				);
				view.draft_changes.clear();
				let mut button = None;
				let screen = Some(egui::Rect::from_min_size(
					egui::Pos2::ZERO,
					egui::vec2(1000.0, 700.0),
				));
				for _ in 0..3 {
					let output = ctx.run_ui(
						egui::RawInput {
							screen_rect: screen,
							..Default::default()
						},
						|ui| view.composer(ui, &mut state, Id(1), &ctx, &mut commands),
					);
					button = output.shapes.iter().find_map(|shape| match &shape.shape {
						egui::Shape::Text(text)
							if text.galley.text()
								== crate::i18n::translate("timestamp-picker-insert") =>
						{
							Some(text.visual_bounding_rect().center())
						}
						_ => None,
					});
					output.drop_without_applying_deltas();
				}
				let button = button.expect("timestamp Insert control");
				for pressed in [true, false] {
					ctx.run_ui(
						egui::RawInput {
							screen_rect: screen,
							events: vec![
								egui::Event::PointerMoved(button),
								egui::Event::PointerButton {
									pos: button,
									button: egui::PointerButton::Primary,
									pressed,
									modifiers: egui::Modifiers::NONE,
								},
							],
							..Default::default()
						},
						|ui| view.composer(ui, &mut state, Id(1), &ctx, &mut commands),
					)
					.drop_without_applying_deltas();
				}
				assert!(!view.timestamp_picker.is_open());
				let inserted = &state.drafts[&Id(1)];
				let (_, style, len) =
					model::timestamp_prefix(inserted).expect("inserted timestamp syntax");
				assert_eq!(style, b'f');
				assert_eq!(&inserted[len..], " ");
				let cursor = egui::text_edit::TextEditState::load(&ctx, editor)
					.unwrap()
					.cursor
					.char_range()
					.unwrap();
				assert_eq!(cursor.primary.index.0, inserted.chars().count());
				assert!(view.draft_changes.contains(&Id(1)));
				assert!(!commands.iter().any(|c| matches!(
					c,
					client_core::Command::Send { .. } | client_core::Command::Edit { .. }
				)));
			} else {
				assert!(view.draft_changes.contains(&Id(1)));
			}
		}
	}
	#[test]
	fn quiet_mention_replacement_uses_effective_budget_and_edits_remain_literal() {
		let mut draft = format!("@si{}", "x".repeat(client_core::MAX_CONTENT - 3));
		let completion = Pick {
			range: 0..3,
			candidate: Candidate::Silent,
		};
		assert!(insert(&mut draft, completion, false, 64).is_some());
		assert!(model::message_options::valid(
			&draft,
			client_core::MAX_CONTENT,
			false
		));
		for editing in [false, true] {
			let mut draft = format!("@silent {}@s", "x".repeat(client_core::MAX_CONTENT - 5));
			let original = draft.clone();
			let start = draft.len() - 2;
			let pick = Pick {
				range: start..draft.len(),
				candidate: Candidate::User {
					user: user(7, "Sam"),
					name: "Sam".into(),
				},
			};
			assert_eq!(insert(&mut draft, pick, editing, 4096).is_some(), !editing);
			if editing {
				assert_eq!(draft, original);
			} else {
				assert!(draft.ends_with("<@7> "));
				assert!(model::message_options::valid(
					&draft,
					client_core::MAX_CONTENT,
					false
				));
			}
		}
	}

	fn user(id: u64, name: &str) -> User {
		User {
			id: Id(id),
			name: name.into(),
			avatar: None,
			webhook: false,
			kind: Default::default(),
			discriminator: 0,
			username: None,
			primary_guild: None,
			cosmetics: None,
		}
	}
	#[test]
	fn unicode_cursor_exact_insertion_bounded_choices_and_keyboard() {
		assert!(query("email@example", 13).is_none());
		assert!(query("<@42>", 5).is_none());
		assert_eq!(
			query("@name#1234", 10),
			Some((0..10, "name#1234", Kind::User))
		);
		assert_eq!(query("čau @Zo", 7), Some((5..8, "Zo", Kind::User)));
		let mut menu = Menu::default();
		let users = vec![user(1, "Zoe"), user(2, "Zoë")];
		menu.refresh(&State::default(), Id(1), "čau @Zo", Some(7), &users);
		let ctx = egui::Context::default();
		let mut chosen = None;
		let mut output = ctx.run_ui(
			egui::RawInput {
				events: vec![
					egui::Event::Key {
						key: egui::Key::ArrowDown,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					},
					egui::Event::Key {
						key: egui::Key::Enter,
						physical_key: None,
						pressed: true,
						repeat: false,
						modifiers: egui::Modifiers::NONE,
					},
				],
				..Default::default()
			},
			|_| {
				chosen = menu.keys(&ctx);
				assert!(!ctx.input(|i| i.key_pressed(egui::Key::Enter)));
			},
		);
		output.textures_delta.clear();
		let mut draft = "čau @Zo".into();
		assert_eq!(insert(&mut draft, chosen.unwrap(), true, 4096), Some(9));
		assert_eq!(draft, "čau <@2> ");
		let users = (1..=1000).map(|id| user(id, "User")).collect::<Vec<_>>();
		menu.refresh(&State::default(), Id(1), "@", Some(1), &users);
		assert_eq!(menu.candidates.len(), 8);
		menu.refresh(&State::default(), Id(1), "no query", Some(8), &users);
		assert!(menu.candidates.is_empty());
	}

	fn channel(id: u64, guild: Option<Id>, kind: u8, name: &str) -> Channel {
		Channel {
			user_limit: None,
			bitrate: None,
			slowmode: 0,
			id: Id(id),
			guild,
			kind,
			name: name.into(),
			last_message: None,
			parent_id: None,
			position: 0,
			recipients: vec![],
			member_list_id: None,
			tags: None,
			message_count: None,
			icon: None,
			owner: None,
		}
	}
	#[test]
	fn channel_references_scope_bound_and_insert_unicode_without_user_mentions() {
		let mut menu = Menu::default();
		let mut state = State {
			channels: vec![
				channel(1, Some(Id(9)), 0, "Home"),
				channel(2, Some(Id(8)), 0, "Žlutá other guild"),
				channel(3, None, 1, "Žlutá DM"),
				channel(4, Some(Id(9)), 2, "Žlutá voice"),
				channel(5, Some(Id(9)), 4, "Žlutá category"),
				channel(6, Some(Id(9)), 5, "Žlutá announcements"),
				channel(7, Some(Id(9)), 11, "Žlutá thread"),
				channel(8, Some(Id(9)), 15, "Žlutá forum container"),
			],
			..State::default()
		};
		assert_eq!(query("čau #Žl", 7), Some((5..9, "Žl", Kind::Channel)));
		for text in ["https://host/#name", "abc#name", "<#6>"] {
			assert!(query(text, text.chars().count()).is_none());
		}
		menu.refresh(&state, Id(1), "čau #Žl", Some(7), &[]);
		assert_eq!(
			menu.candidates.iter().map(|c| c.id()).collect::<Vec<_>>(),
			[Id(6), Id(7), Id(8)]
		);
		let ctx = egui::Context::default();
		let mut pick = None;
		ctx.run_ui(
			egui::RawInput {
				events: vec![egui::Event::Key {
					key: egui::Key::Enter,
					physical_key: None,
					pressed: true,
					repeat: false,
					modifiers: egui::Modifiers::NONE,
				}],
				..Default::default()
			},
			|_| {
				pick = menu.keys(&ctx);
				assert!(!ctx.input(|input| input.key_pressed(egui::Key::Enter)));
			},
		)
		.drop_without_applying_deltas();
		let mut draft = "čau #Žl".into();
		assert_eq!(insert(&mut draft, pick.unwrap(), true, 4096), Some(9));
		assert_eq!(draft, "čau <#6> ");
		menu.refresh(&state, Id(3), "#", Some(1), &[]);
		assert!(menu.candidates.is_empty());
		state
			.channels
			.extend((20..40).map(|id| channel(id, Some(Id(9)), 0, &"é".repeat(300))));
		menu.refresh(&state, Id(1), "#é", Some(2), &[]);
		assert_eq!(menu.candidates.len(), 8);
		assert!(menu.candidates.iter().all(|c| c.token().len() <= 40));
		let mut full = format!("{} #", "x".repeat(client_core::MAX_CONTENT - 2));
		menu.refresh(&state, Id(1), &full, Some(client_core::MAX_CONTENT), &[]);
		assert!(insert(&mut full, menu.pick(0).unwrap(), true, 4096).is_none());
	}
	#[test]
	fn emoji_shortcodes_need_two_characters_and_include_usable_server_emoji() {
		assert!(query(":h", 2).is_none());
		assert!(query(":", 1).is_none());
		assert!(query(":)", 2).is_none());
		assert!(query("10:30", 5).is_none());
		assert!(query("<:wave:9001>", 12).is_none());
		assert_eq!(query("hi :he", 6), Some((3..6, "he", Kind::Emoji)));
		assert_eq!(query(":+1", 3), Some((0..3, "+1", Kind::Emoji)));
		assert_eq!(query(":-1", 3), Some((0..3, "-1", Kind::Emoji)));
		let guilds = vec![model::Guild {
			banner: None,
			default_message_notifications: None,
			stickers: None,
			id: Id(9),
			name: "Guild".into(),
			icon: None,
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
			emojis: Some(vec![
				model::CustomEmoji {
					id: Id(9001),
					name: "heart_hands_custom".into(),
					animated: true,
					available: true,
					managed: false,
					roles: Some(vec![]),
				},
				model::CustomEmoji {
					id: Id(9002),
					name: "hello_locked".into(),
					animated: false,
					available: true,
					managed: false,
					roles: Some(vec![Id(1)]),
				},
			]),
		}];
		let mut state = State {
			guilds,
			channels: vec![channel(1, None, 1, "DM")],
			user: Some(user(7, "Owner")),
			..State::default()
		};
		let mut menu = Menu::default();
		menu.refresh(&state, Id(1), "hi :he", Some(6), &[]);
		assert!(menu.candidates.len() > 8, "all matching emoji are listed");
		assert!(menu.candidates.len() <= EMOJI_LIMIT);
		assert!(matches!(
			&menu.candidates[0],
			Candidate::Custom {
				id: Id(9001),
				animated: true,
				..
			}
		));
		assert!(!menu.candidates.iter().any(|c| c.id() == Id(9002)));
		assert!(
			menu.candidates
				.iter()
				.any(|c| matches!(c, Candidate::Unicode { code, .. } if *code == ":heart:"))
		);
		let mut draft = "hi :he".to_owned();
		let expected =
			r"hi [heart\_hands\_custom](https://cdn.discordapp.com/emojis/9001.gif?size=48) ";
		assert_eq!(
			insert(&mut draft, menu.pick(0).unwrap(), true, 4096),
			Some(expected.chars().count())
		);
		assert_eq!(draft, expected);
		let unicode = menu
			.candidates
			.iter()
			.position(|c| matches!(c, Candidate::Unicode { code, .. } if *code == ":heart:"))
			.unwrap();
		let mut draft = "hi :he".to_owned();
		insert(&mut draft, menu.pick(unicode).unwrap(), true, 4096).unwrap();
		assert_eq!(draft, "hi ❤️ ");
		// Opting out of Nitro-only suggestions drops the animated, other-server emoji only.
		menu.hide_nitro_emojis = true;
		menu.refresh(&state, Id(1), "x", None, &[]);
		menu.refresh(&state, Id(1), "hi :he", Some(6), &[]);
		assert!(
			menu.hide_nitro_emojis,
			"the preference survives a closed menu"
		);
		assert!(!menu.candidates.iter().any(|c| c.id() == Id(9001)));
		assert!(
			menu.candidates
				.iter()
				.any(|c| matches!(c, Candidate::Unicode { code, .. } if *code == ":heart:"))
		);
		state.premium_type = 2;
		menu.refresh(&state, Id(1), "hi :he", Some(6), &[]);
		assert!(menu.candidates.iter().any(|c| c.id() == Id(9001)));
		menu.hide_nitro_emojis = false;
		menu.refresh(&state, Id(1), ":+1", Some(3), &[]);
		assert!(menu.candidates.iter().any(|candidate| matches!(
			candidate,
			Candidate::Unicode {
				text: "👍",
				code: ":thumbsup:"
			}
		)));
	}

	#[test]
	fn mentions_use_the_guild_nickname_beyond_the_loaded_member_window() {
		let mut state = test_support::demo_state();
		state.demo = false;
		let channel = state.selected.unwrap();
		let guild = state.channel(channel).unwrap().guild;
		let other = state
			.channels
			.iter()
			.find(|c| c.guild == guild && c.id != channel)
			.map(|c| c.id)
			.expect("a sibling guild channel");
		let person = |id: Id, name: &str| {
			let mut user = test_support::message(1, Id(1)).author;
			user.id = id;
			user.name = name.to_owned();
			user
		};
		let member = |id: Id, nick: Option<&str>| model::Member {
			user: person(id, &format!("Display{id}")),
			roles: vec![],
			nick: nick.map(str::to_owned),
			status: None,
			custom_status: None,
			activities: vec![],
			clients: Default::default(),
		};
		let nicknamed = Id(30101);
		// The window loaded for a sibling channel still names this guild's members.
		state.members = Some(model::MemberList {
			guild,
			channel: other,
			request: 1,
			start: 0,
			total: 1,
			lazy: false,
			freshness: model::Freshness::Fresh,
			groups: vec![],
			ranges: vec![],
			slots: vec![Some(model::MemberSlot::Person(member(
				nicknamed,
				Some("Server Nick"),
			)))],
		});
		let source = MentionSource {
			state: &state,
			channel,
		};
		assert_eq!(mention_label(nicknamed, &[], Some(&source)), "@Server Nick");
		// A user in no loaded window keeps the nickname carried by its own message.
		let author = Id(30202);
		let mut message = test_support::message(700, channel);
		message.author = person(author, "DisplayAuthor");
		message.author_nick = Some("History Nick".into());
		state.timeline.insert(message, false, false).unwrap();
		let source = MentionSource {
			state: &state,
			channel,
		};
		assert_eq!(mention_label(author, &[], Some(&source)), "@History Nick");
	}

	#[test]
	fn an_empty_nickname_keeps_the_newest_named_message() {
		let mut state = test_support::demo_state();
		state.demo = false;
		let channel = state.selected.unwrap();
		let id = Id(30404);
		let mut author = test_support::message(1, channel).author;
		author.id = id;
		author.name = "Display".into();
		let mut older = test_support::message(50001, channel);
		older.author = author.clone();
		older.author_nick = Some("Server Nick".into());
		state.timeline.insert(older, false, false).unwrap();
		// A later message carrying an empty nickname must not hide the one before it.
		let mut newer = test_support::message(50002, channel);
		newer.author = author;
		newer.author_nick = Some(String::new());
		state.timeline.insert(newer, false, false).unwrap();
		let source = MentionSource {
			state: &state,
			channel,
		};
		assert_eq!(mention_label(id, &[], Some(&source)), "@Server Nick");
	}

	#[test]
	fn a_removed_server_nickname_is_not_resurrected_from_history() {
		let mut state = test_support::demo_state();
		state.demo = false;
		let channel = state.selected.unwrap();
		let guild = state.channel(channel).unwrap().guild;
		let id = Id(30303);
		let mut author = test_support::message(1, channel).author;
		author.id = id;
		author.name = "Display".into();
		let mut message = test_support::message(40003, channel);
		message.author = author.clone();
		message.author_nick = Some("Old Nick".into());
		state.timeline.insert(message, false, false).unwrap();
		// The loaded member cleared the nickname; older messages still carry the old one.
		state.members = Some(model::MemberList {
			guild,
			channel,
			request: 1,
			start: 0,
			total: 1,
			lazy: false,
			freshness: model::Freshness::Fresh,
			groups: vec![],
			ranges: vec![],
			slots: vec![Some(model::MemberSlot::Person(model::Member {
				user: author.clone(),
				roles: vec![],
				nick: None,
				status: None,
				custom_status: None,
				activities: vec![],
				clients: Default::default(),
			}))],
		});
		let source = MentionSource {
			state: &state,
			channel,
		};
		assert_eq!(mention_label(id, &[], Some(&source)), "@Display");
	}
}

#[cfg(all(debug_assertions, feature = "demo"))]
pub(crate) fn debug_image_completion(state: &mut State) -> String {
	let channel = state.selected.unwrap();
	let premium = state.premium_type;
	let mut fallback = String::new();
	for entitlement in 0..=3 {
		state.premium_type = entitlement;
		for target in [channel, Id(22)] {
			for (query, id, name, animated) in [
				(":serein_pa", Id(9002), "serein_party", true),
				(":serein_wa", Id(9001), "serein_wave", false),
			] {
				let mut menu = Menu::default();
				menu.refresh(state, target, query, Some(query.chars().count()), &[]);
				let image = entitlement == 0 && (animated || target != channel);
				let expected = if image {
					format!(
						"{} ",
						model::ImageShare::Emoji { id, animated }
							.markdown(name)
							.unwrap()
					)
				} else {
					format!("<{}:{name}:{id}> ", if animated { "a" } else { "" })
				};
				for key in [egui::Key::Tab, egui::Key::Enter] {
					let ctx = egui::Context::default();
					let output = ctx.run_ui(
						egui::RawInput {
							events: vec![egui::Event::Key {
								key,
								physical_key: None,
								pressed: true,
								repeat: false,
								modifiers: Default::default(),
							}],
							..Default::default()
						},
						|_| {
							let mut draft = query.to_owned();
							let pick = menu.keys(&ctx).expect("emoji completion");
							assert_eq!(
								insert(&mut draft, pick, false, 4096),
								Some(expected.chars().count())
							);
							assert_eq!(draft, expected);
						},
					);
					output.drop_without_applying_deltas();
				}
				if entitlement == 0 && target == channel && animated {
					fallback = expected.trim_end().into();
				}
			}
		}
	}
	state.premium_type = premium;
	fallback
}

#[cfg(debug_assertions)]
pub(crate) fn debug_member_search_check(state: &State, channel: Id) {
	let mut menu = Menu::default();
	let users = known_users(state, channel);
	menu.refresh(state, channel, "@Outside", Some(8), &users);
	let pick = menu
		.pick(0)
		.expect("remote nickname must appear in mentions");
	let mut draft = "@Outside".to_owned();
	insert(&mut draft, pick, true, 4096).unwrap();
	assert_eq!(draft, "<@987654321> ");
}

#[cfg(any(test, debug_assertions))]
pub(crate) fn debug_pointer_check(state: &mut State, channel: Id) {
	state.game_mentions.finish(Ok(vec![model::GameMention {
		id: Id(42),
		name: "Deadlock".into(),
		icon: None,
	}]));
	for draft in ["@You", ":he", "#", "@game", "@game dea"] {
		let ctx = egui::Context::default();
		crate::design::apply(&ctx);
		let mut view = crate::MessagingUi::default();
		state.drafts.insert(channel, draft.into());
		let mut initialized = false;
		let mut frame = |view: &mut crate::MessagingUi, state: &mut State, events| {
			let mut commands = Vec::new();
			ctx.run_ui(
				egui::RawInput {
					screen_rect: Some(egui::Rect::from_min_size(
						egui::Pos2::ZERO,
						egui::vec2(900.0, 700.0),
					)),
					events,
					..Default::default()
				},
				|ui| {
					ui.add_space(500.0);
					let editor = ui.make_persistent_id("message-input");
					if !initialized {
						ctx.memory_mut(|memory| memory.request_focus(editor));
					}
					let mut edit =
						egui::text_edit::TextEditState::load(&ctx, editor).unwrap_or_default();
					// Initialize once, then leave focus and cursor handling to the real composer.
					if !initialized {
						initialized = true;
						edit.cursor
							.set_char_range(Some(egui::text::CCursorRange::one(
								egui::text::CCursor::end_of_str(draft),
							)));
						edit.store(&ctx, editor);
					}
					view.composer(ui, state, channel, &ctx, &mut commands);
				},
			)
			.drop_without_applying_deltas();
			assert!(
				!commands
					.iter()
					.any(|command| matches!(command, client_core::Command::Send { .. }))
			);
		};
		for _ in 0..3 {
			frame(&mut view, state, vec![]);
		}
		let expected = view
			.mention_menu
			.pick(0)
			.expect("synthetic suggestion")
			.candidate
			.token();
		let area = ctx
			.memory(|memory| {
				memory.area_rect(egui::Id::unique(("composer-autocomplete", Some(channel))))
			})
			.unwrap();
		let point = egui::pos2(area.center().x, area.top() + 34.0 + ROW / 2.0 + 1.0);
		frame(&mut view, state, vec![egui::Event::PointerMoved(point)]);
		for pressed in [true, false] {
			frame(
				&mut view,
				state,
				vec![egui::Event::PointerButton {
					pos: point,
					button: egui::PointerButton::Primary,
					pressed,
					modifiers: egui::Modifiers::NONE,
				}],
			);
		}
		assert_eq!(
			state.drafts[&channel], expected,
			"clicking {draft} must insert a suggestion"
		);
	}
}

#[cfg(debug_assertions)]
pub fn debug_role_mentions_check(state: &mut State) {
	{
		let user = state.user.as_ref().unwrap().clone();
		let channel = Id(1);
		let mut names = State::default();
		names.apply(client_core::Envelope {
			generation: names.generation,
			event: client_core::Event::UserAction(client_core::user_actions::Event::Friends(Some(
				vec![(user.clone(), "synthetic.username".into())],
			))),
		});
		let mut author = user.clone();
		author.id = Id(user.id.0.wrapping_add(1));
		author.name = "Other".into();
		let message = model::Message {
			poll: None,
			sticker_items: vec![],
			id: Id(2),
			channel,
			author,
			content: format!("<@{}>", user.id),
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			extra_content: Default::default(),
			components: vec![],
			application_id: None,
			ephemeral: false,
			flags: 0,
			embeds: vec![],
			attachments: vec![],
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			mentions: vec![user.clone()],
			reactions: Some(vec![]),
			embeds_suppressed: false,
		};
		for nickname in ["Private name", "Changed name", ""] {
			let before = presentation_fingerprint(&names, &message);
			names.apply(client_core::Envelope {
				generation: names.generation,
				event: client_core::Event::UserAction(client_core::user_actions::Event::Nickname {
					user: user.id,
					text: nickname.into(),
				}),
			});
			let expected = if nickname.is_empty() {
				user.name.as_str()
			} else {
				nickname
			};
			assert_ne!(presentation_fingerprint(&names, &message), before);
			assert_eq!(
				mention_label(
					user.id,
					std::slice::from_ref(&user),
					Some(&MentionSource {
						state: &names,
						channel
					})
				),
				format!("@{expected}")
			);
			let mut menu = Menu::default();
			let mut draft = format!("@{}", expected.split_whitespace().next().unwrap());
			menu.refresh(
				&names,
				channel,
				&draft,
				Some(draft.chars().count()),
				std::slice::from_ref(&user),
			);
			assert!(
				matches!(&menu.candidates[0], Candidate::User { name, .. } if name == expected)
			);
			insert(&mut draft, menu.pick(0).unwrap(), true, 4096).unwrap();
			assert_eq!(draft, user_mention_token(user.id));
			let original = format!("@{}", user.name.split_whitespace().next().unwrap());
			menu.refresh(
				&names,
				channel,
				&original,
				Some(original.chars().count()),
				std::slice::from_ref(&user),
			);
			assert!(!menu.candidates.is_empty());
		}
	}
	let channel = state
		.channels
		.iter()
		.find(|c| c.guild.is_some() && c.kind == 0)
		.unwrap()
		.id;
	let guild = state.channel(channel).unwrap().guild.unwrap();
	let roles = state
		.permissions
		.guilds
		.get_mut(&guild)
		.unwrap()
		.roles
		.as_mut()
		.unwrap();
	roles.push(model::permissions::Role {
		id: Id(1548470397144666162),
		name: "Role check".into(),
		bits: 0,
		color: 0xe67e22,
		secondary_color: None,
		tertiary_color: None,
		position: 1,
		hoist: false,
		managed: false,
	});
	let mut message = state.timeline.iter().next().unwrap().clone();
	message.channel = channel;
	message.mentions.clear();
	message.mention_everyone = false;
	message.mention_roles = vec![Id(1548470397144666162)];
	assert!(!crate::timeline::mentions_viewer(&message, state));
	state
		.permissions
		.guilds
		.get_mut(&guild)
		.unwrap()
		.member
		.as_mut()
		.unwrap()
		.roles
		.push(Id(1548470397144666162));
	assert!(crate::timeline::mentions_viewer(&message, state));
	message.mention_roles = vec![Id(999999)];
	assert!(!crate::timeline::mentions_viewer(&message, state));
	let viewer = state.user.as_ref().unwrap();
	let mut self_message = message.clone();
	self_message.author = viewer.clone();
	self_message.mentions = vec![viewer.clone()];
	self_message.mention_everyone = true;
	self_message.mention_roles = vec![Id(1548470397144666162)];
	assert!(!crate::timeline::mentions_viewer(&self_message, state));
	let mut menu = Menu::default();
	let mut draft = "@Role".to_owned();
	menu.refresh(state, channel, &draft, Some(5), &[]);
	let ctx = egui::Context::default();
	ctx.run_ui(
		egui::RawInput {
			events: vec![egui::Event::Key {
				key: egui::Key::Tab,
				physical_key: None,
				pressed: true,
				repeat: false,
				modifiers: egui::Modifiers::NONE,
			}],
			..Default::default()
		},
		|_| {
			insert(
				&mut draft,
				menu.keys(&ctx).expect("role completion"),
				true,
				4096,
			)
			.unwrap();
		},
	)
	.drop_without_applying_deltas();
	assert_eq!(draft, "<@&1548470397144666162> ");
	assert_eq!(model::mentioned_role_ids(&draft), [Id(1548470397144666162)]);
	assert!(model::mentioned_user_ids(&draft).is_empty());
	for invalid in [
		"<@&0>",
		"<@&+2>",
		"<@&18446744073709551616>",
		"<@&2",
		"<@2>",
	] {
		assert!(model::role_mention_prefix(invalid).is_none());
	}
	let mut thread = state.channel(channel).unwrap().clone();
	thread.id = Id(1549042875830898709);
	thread.name = "Thread with spaces".into();
	thread.kind = 11;
	thread.parent_id = Some(channel);
	state.channels.push(thread);
	state.invalidate_navigation();
	let mut thread_draft = "#Thread with".to_owned();
	menu.refresh(
		state,
		channel,
		&thread_draft,
		Some(thread_draft.chars().count()),
		&[],
	);
	insert(
		&mut thread_draft,
		menu.pick(0).expect("thread with spaces"),
		true,
		4096,
	)
	.unwrap();
	assert_eq!(thread_draft, "<#1549042875830898709> ");
	menu.refresh(state, channel, "#1549042875830898710", Some(20), &[]);
	assert_eq!(
		menu.pick(0).expect("unloaded exact ID").candidate.token(),
		"<#1549042875830898710> "
	);
	let mut forum = state.channel(channel).unwrap().clone();
	forum.id = Id(1549042875830898711);
	forum.name = "Forum check".into();
	forum.kind = 15;
	state.channels.push(forum);
	state.invalidate_navigation();
	menu.refresh(state, channel, "#Forum", Some(6), &[]);
	assert_eq!(
		menu.pick(0).expect("forum completion").candidate.token(),
		"<#1549042875830898711> "
	);
	let source = format!(
		"<#1549042875830898711> {thread_draft}{draft}Hey guys 🙂 hope you are well. `<@&1548470397144666162>` ||<@&1548470397144666162>||"
	);
	let parsed = crate::markdown::Formatted::parse(&source);
	crate::fonts::install(&ctx);
	crate::design::apply(&ctx);
	let mut avatars = Avatars::default();
	let mut composer = crate::composer_text::Layout::default();
	for dark in [true, false] {
		ctx.set_visuals(if dark {
			egui::Visuals::dark()
		} else {
			egui::Visuals::light()
		});
		let mut role_color = egui::Color32::TRANSPARENT;
		let output = ctx.run_ui(Default::default(), |ui| {
			let colors = crate::design::palette(ui);
			let (_, surface) = crate::design::role_mention_fill(0xe67e22, ui.visuals().panel_fill);
			role_color = crate::design::role_name_color(0xe67e22, surface, colors.mention_text);
			assert_ne!(role_color, colors.mention_text);
			let roles = known_roles(state, channel);
			let mut preview = egui::text::LayoutJob::default();
			let _ = crate::markdown::Formatted::parse(&draft).append_inline_preview(
				&mut preview,
				ui,
				&[],
				None,
				roles,
				&state.channels,
			);
			assert_eq!(preview.text, "@Role check");
			assert_eq!(preview.sections[0].format.color, role_color);
			let mut profile = crate::profiles::ProfileSession::default();
			let mut surface = crate::select::Surface::new(ui, "mention-test");
			parsed.show_references(
				ui,
				&mut None,
				&[],
				None,
				&mut profile,
				(&state.channels, &mut None, &state.guilds, roles),
				(&mut avatars, true, &mut 0),
				&mut surface,
				crate::design::MessageCardSurface::Opaque,
			);
			surface.finish(ui);
			assert!(profile.open_user().is_none());
			let galley = composer.galley(
				ui,
				&thread_draft,
				120.0,
				&[],
				roles,
				&state.channels,
				false,
				&mut avatars,
				true,
			);
			assert_eq!(galley.job.text, thread_draft);
		});
		fn count(shape: &egui::Shape, role_color: egui::Color32) -> usize {
			match shape {
				egui::Shape::Text(text) => {
					let value = &text.galley.job.text;
					if value.contains("@Role check") {
						assert!(
							value.contains("Hey guys"),
							"role and body must share a galley"
						);
						assert!(
							text.galley.rows.iter().any(|row| row
								.visuals
								.mesh
								.vertices
								.iter()
								.any(|vertex| vertex.color == role_color)),
							"role color must reach the painted text"
						);
						let row = &text.galley.rows[0];
						let baseline = row.glyphs.iter().find(|g| g.chr == '@').unwrap().pos.y;
						let body = row.glyphs.iter().find(|g| g.chr == 'H').unwrap().pos.y;
						assert!(
							(baseline - body).abs() <= 1.0,
							"role and body baselines must match"
						);
						return 1;
					}
					usize::from(matches!(value.trim(), "Thread with spaces" | "Forum check"))
				}
				egui::Shape::Vec(shapes) => {
					shapes.iter().map(|shape| count(shape, role_color)).sum()
				}
				_ => 0,
			}
		}
		assert_eq!(
			output
				.shapes
				.iter()
				.map(|shape| count(&shape.shape, role_color))
				.sum::<usize>(),
			3,
			"only the plain role mention should resolve; code stays literal and spoilers stay hidden"
		);
		output.drop_without_applying_deltas();
	}
	if let Some(dm) = state.channels.iter().find(|c| c.guild.is_none()) {
		menu.refresh(state, dm.id, "@Role", Some(5), &[]);
		assert!(menu.candidates.is_empty(), "roles must not leak into DMs");
	}
}
