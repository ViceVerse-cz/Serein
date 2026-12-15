//! Send-time rewriting of outgoing composer text, each behind a device-local
//! opt-in: bare clock times become Discord timestamp references for their next
//! occurrence, literal find/replace rules apply outside code, and fenced code
//! blocks lose the indentation common to all their non-empty lines. Code spans
//! and blocks, links, mentions and existing timestamp references are left
//! exactly as written, and every transform is bounded.
use model::TextReplaceRule;
use std::ops::Range;

/// Most bare clock times converted in one message; the rest stay as written.
pub(crate) const MAX_TIMESTAMPS: usize = 16;

/// Byte ranges of code in `text`: inline spans and fenced blocks. A backtick run
/// opens code; the next run of the same length closes an inline span, and the
/// next run of at least three closes a fence. An unmatched opening run makes the
/// rest of the text code, so transforms err towards leaving text alone.
fn code_ranges(text: &str) -> Vec<Range<usize>> {
	let bytes = text.as_bytes();
	let mut runs: Vec<(usize, usize)> = Vec::new();
	let mut at = 0;
	while at < bytes.len() {
		if bytes[at] == b'`' {
			let start = at;
			while at < bytes.len() && bytes[at] == b'`' {
				at += 1;
			}
			runs.push((start, at));
		} else {
			at += 1;
		}
	}
	let mut ranges = Vec::new();
	let mut index = 0;
	while index < runs.len() {
		let (start, end) = runs[index];
		let open = end - start;
		let closing = (index + 1..runs.len()).find(|&next| {
			let len = runs[next].1 - runs[next].0;
			if open >= 3 { len >= 3 } else { len == open }
		});
		match closing {
			Some(next) => {
				ranges.push(start..runs[next].1);
				index = next + 1;
			}
			None => {
				ranges.push(start..text.len());
				break;
			}
		}
	}
	ranges
}

fn is_word_char(ch: char) -> bool {
	ch.is_alphanumeric() || ch == '_'
}

// ---------------------------------------------------------------------------
// Literal text replacement

/// `text` with every valid rule applied in order, outside code. Each rule scans
/// the output of the previous one left to right; replacements are not rescanned
/// by the rule that produced them, and matches never overlap.
pub(crate) fn replace_rules(text: &str, rules: &[TextReplaceRule]) -> String {
	let mut current = text.to_owned();
	for rule in rules {
		if rule.valid() {
			current = apply_rule(&current, rule);
		}
	}
	current
}

fn apply_rule(text: &str, rule: &TextReplaceRule) -> String {
	let mut out = String::with_capacity(text.len());
	let mut at = 0;
	for range in code_ranges(text) {
		out.push_str(&replace_plain(&text[at..range.start], rule));
		out.push_str(&text[range.clone()]);
		at = range.end;
	}
	out.push_str(&replace_plain(&text[at..], rule));
	out
}

fn replace_plain(text: &str, rule: &TextReplaceRule) -> String {
	let mut out = String::with_capacity(text.len());
	let mut rest = text;
	while let Some(at) = rest.find(&rule.find) {
		let before_ok = !rule.whole_word
			|| rest[..at]
				.chars()
				.next_back()
				.is_none_or(|ch| !is_word_char(ch));
		let after = &rest[at + rule.find.len()..];
		let after_ok = !rule.whole_word || after.chars().next().is_none_or(|ch| !is_word_char(ch));
		out.push_str(&rest[..at]);
		if before_ok && after_ok {
			out.push_str(&rule.replace);
			rest = after;
		} else {
			// Not a match: keep the first character and look again after it, so a
			// rejected candidate cannot hide a later overlapping one.
			let ch = rest[at..].chars().next().unwrap();
			out.push_str(&rest[at..at + ch.len_utf8()]);
			rest = &rest[at + ch.len_utf8()..];
		}
	}
	out.push_str(rest);
	out
}

// ---------------------------------------------------------------------------
// Bare clock times

/// `text` with bare clock times (`14:30`, `2:30pm`) replaced by Discord
/// `<t:unix:t>` references to their next occurrence at or after `now` (today in
/// the local zone, tomorrow once today's has passed). `offset_at` resolves the
/// local UTC offset for a Unix instant, so a day boundary that crosses a
/// daylight-saving change still lands on the typed wall-clock time.
pub(crate) fn convert_times(
	text: &str,
	now: time::OffsetDateTime,
	offset_at: impl Fn(i64) -> time::UtcOffset,
) -> String {
	let ranges = code_ranges(text);
	let mut budget = MAX_TIMESTAMPS;
	let mut out = String::with_capacity(text.len());
	let mut at = 0;
	for range in &ranges {
		if at < range.start {
			out.push_str(&convert_times_plain(
				text,
				at..range.start,
				now,
				&offset_at,
				&mut budget,
			));
		}
		out.push_str(&text[range.clone()]);
		at = range.end;
	}
	if at < text.len() {
		out.push_str(&convert_times_plain(
			text,
			at..text.len(),
			now,
			&offset_at,
			&mut budget,
		));
	}
	out
}

/// [`convert_times`] against the real local zone at send time.
pub(crate) fn convert_times_now(text: &str, now: time::OffsetDateTime) -> String {
	convert_times(text, now, |unix| {
		time::OffsetDateTime::from_unix_timestamp(unix)
			.ok()
			.and_then(|instant| time::UtcOffset::local_offset_at(instant).ok())
			.unwrap_or(time::UtcOffset::UTC)
	})
}

fn word_before(text: &str, at: usize) -> bool {
	text[..at]
		.chars()
		.next_back()
		.is_none_or(|ch| !is_word_char(ch) && !matches!(ch, '.' | ':' | '/' | '='))
}

/// A bare time starting at byte `at` (a digit) within `range`: returns the byte
/// end, the 24-hour clock hour and the minute. `14:30`, `2:30pm` and `2:30 PM`
/// parse; seconds forms, out-of-range hours and glued-on word characters do not.
fn parse_time(text: &str, at: usize, range: &Range<usize>) -> Option<(usize, u32, u32)> {
	let bytes = text.as_bytes();
	let end = range.end;
	let digit = |index: usize| -> Option<u32> {
		bytes
			.get(index)
			.filter(|byte| byte.is_ascii_digit())
			.map(|byte| u32::from(byte - b'0'))
	};
	// One or two hour digits, then the colon.
	let first = digit(at)?;
	let second_at = at + 1;
	let (hour, colon) = match digit(second_at) {
		Some(second) => (first * 10 + second, second_at + 1),
		None => (first, second_at),
	};
	if bytes.get(colon) != Some(&b':') {
		return None;
	}
	// Exactly two minute digits.
	let minute = digit(colon + 1)? * 10 + digit(colon + 2)?;
	if digit(colon + 3).is_some() {
		return None;
	}
	let mut stop = colon + 3;
	let mut meridiem: Option<bool> = None;
	let word_at = |index: usize| -> Option<bool> {
		let pair = bytes.get(index..index + 2)?;
		if pair.eq_ignore_ascii_case(b"am") {
			Some(false)
		} else if pair.eq_ignore_ascii_case(b"pm") {
			Some(true)
		} else {
			None
		}
	};
	if let Some(pm) = word_at(stop) {
		meridiem = Some(pm);
		stop += 2;
	} else if bytes.get(stop) == Some(&b' ')
		&& let Some(pm) = word_at(stop + 1)
	{
		meridiem = Some(pm);
		stop += 3;
	}
	let hour24 = match meridiem {
		Some(pm) => {
			if !(1..=12).contains(&hour) {
				return None;
			}
			match (hour % 12, pm) {
				(_, true) => hour % 12 + 12,
				(0, false) => 0,
				(other, false) => other,
			}
		}
		None => {
			if hour > 23 {
				return None;
			}
			hour
		}
	};
	if minute > 59 {
		return None;
	}
	// Nothing word-like may be glued to the end; a sentence period is fine, a
	// decimal point is not.
	if let Some(ch) = text[stop..end].chars().next() {
		let glued = is_word_char(ch)
			|| ch == ':'
			|| (ch == '.'
				&& text[stop + 1..end]
					.chars()
					.next()
					.is_some_and(|next| next.is_ascii_digit()));
		if glued {
			return None;
		}
	}
	Some((stop, hour24, minute))
}

/// The Unix time of the next `hour:minute` wall-clock occurrence at or after
/// `now`, resolving the offset at the candidate instant itself.
fn next_occurrence(
	now: time::OffsetDateTime,
	hour: u32,
	minute: u32,
	offset_at: &dyn Fn(i64) -> time::UtcOffset,
) -> i64 {
	let time = time::Time::from_hms(hour as u8, minute as u8, 0)
		.expect("parse_time bounds the hour and minute");
	for add in [0, 1] {
		let date = now.date() + time::Duration::days(add);
		let wall = time::PrimitiveDateTime::new(date, time);
		// The offset in effect at the candidate can differ from today's across a
		// daylight-saving change: guess it from today, then resolve it once at the
		// guessed instant. (Inside the skipped or repeated hour itself either
		// answer is a defensible reading of the typed wall time.)
		let guess = wall.assume_offset(now.offset());
		let candidate = wall.assume_offset(offset_at(guess.unix_timestamp()));
		if add == 1 || candidate.unix_timestamp() >= now.unix_timestamp() {
			return candidate.unix_timestamp();
		}
	}
	now.unix_timestamp()
}

/// The end of a bare link starting at `at`, if the whitespace-free run there
/// looks like one: it contains `://`, or a dotted host before its first `/`
/// (such as `youtube.com/watch?v=…`). Only a run at the text edge or after
/// whitespace or `(` counts, so ordinary dotted words are left alone.
fn link_run_end(text: &str, at: usize, range: &Range<usize>) -> Option<usize> {
	if at > 0 {
		let prev = text[..at].chars().next_back()?;
		if !prev.is_whitespace() && prev != '(' {
			return None;
		}
	}
	let end = at
		+ text[at..range.end]
			.find(char::is_whitespace)
			.unwrap_or(range.end - at);
	let run = &text[at..end];
	if run.contains("://") {
		return Some(end);
	}
	let slash = run.find('/')?;
	run[..slash].contains('.').then_some(end)
}

fn convert_times_plain(
	text: &str,
	range: Range<usize>,
	now: time::OffsetDateTime,
	offset_at: &dyn Fn(i64) -> time::UtcOffset,
	budget: &mut usize,
) -> String {
	let bytes = text.as_bytes();
	let mut out = String::new();
	let mut at = range.start;
	while at < range.end {
		let byte = bytes[at];
		// Links and markup tokens (`<t:…>`, mentions, custom emoji) pass through.
		let token_end = if byte == b'<' {
			let raw = &text[at..range.end];
			raw.find('>')
				.filter(|&close| !raw[..close].contains(char::is_whitespace))
				.map(|close| at + close + 1)
		} else {
			link_run_end(text, at, &range)
		};
		if let Some(stop) = token_end {
			out.push_str(&text[at..stop]);
			at = stop;
			continue;
		}
		if byte.is_ascii_digit()
			&& *budget > 0
			&& word_before(text, at)
			&& let Some((stop, hour, minute)) = parse_time(text, at, &range)
		{
			out.push_str(&format!(
				"<t:{}:t>",
				next_occurrence(now, hour, minute, offset_at)
			));
			*budget -= 1;
			at = stop;
			continue;
		}
		let ch = text[at..range.end].chars().next().unwrap();
		out.push_str(&text[at..at + ch.len_utf8()]);
		at += ch.len_utf8();
	}
	out
}

// ---------------------------------------------------------------------------
// Fenced-block unindent

/// Whether `line` opens or closes a fence, and its backtick-run length.
fn fence_run(line: &str) -> Option<usize> {
	let trimmed = line.trim_start_matches([' ', '\t']);
	let run = trimmed.len() - trimmed.trim_start_matches('`').len();
	(run >= 3).then_some(run)
}

/// `text` with the indentation common to all non-empty lines removed from every
/// fenced code block. Fence lines, blank lines and any deeper relative indent
/// are preserved; blocks that share no indentation are unchanged.
pub(crate) fn unindent(text: &str) -> String {
	let lines: Vec<&str> = text.split('\n').collect();
	let mut out: Vec<String> = Vec::with_capacity(lines.len());
	let mut index = 0;
	while index < lines.len() {
		let Some(open) = fence_run(lines[index]) else {
			out.push(lines[index].to_owned());
			index += 1;
			continue;
		};
		out.push(lines[index].to_owned());
		index += 1;
		let start = out.len();
		while index < lines.len() && fence_run(lines[index]).is_none_or(|run| run < open) {
			out.push(lines[index].to_owned());
			index += 1;
		}
		unindent_block(&mut out[start..]);
		if index < lines.len() {
			out.push(lines[index].to_owned());
			index += 1;
		}
	}
	out.join("\n")
}

fn unindent_block(lines: &mut [String]) {
	let mut common: Option<String> = None;
	for line in lines.iter().filter(|line| !line.trim().is_empty()) {
		let indent: String = line
			.chars()
			.take_while(|ch| *ch == ' ' || *ch == '\t')
			.collect();
		common = Some(match common {
			None => indent,
			Some(prefix) => prefix
				.chars()
				.zip(indent.chars())
				.take_while(|(a, b)| a == b)
				.map(|(a, _)| a)
				.collect(),
		});
		if common.as_deref() == Some("") {
			break;
		}
	}
	let Some(common) = common.filter(|prefix| !prefix.is_empty()) else {
		return;
	};
	for line in lines.iter_mut().filter(|line| !line.trim().is_empty()) {
		if let Some(stripped) = line.strip_prefix(&common) {
			*line = stripped.to_owned();
		}
	}
}

#[cfg(test)]
mod tests {
	use super::{convert_times, replace_rules, unindent};
	use model::TextReplaceRule;
	use time::{OffsetDateTime, PrimitiveDateTime, Time, UtcOffset};

	fn at(
		year: i32,
		month: u8,
		day: u8,
		hour: u8,
		minute: u8,
		offset: UtcOffset,
	) -> OffsetDateTime {
		PrimitiveDateTime::new(
			time::Date::from_calendar_date(year, month.try_into().unwrap(), day).unwrap(),
			Time::from_hms(hour, minute, 0).unwrap(),
		)
		.assume_offset(offset)
	}

	fn fixed(offset: UtcOffset) -> impl Fn(i64) -> UtcOffset {
		move |_| offset
	}

	#[test]
	fn bare_times_become_next_occurrence_timestamps() {
		let now = at(2026, 6, 1, 10, 0, UtcOffset::UTC);
		assert_eq!(
			convert_times("meet at 14:30 please", now, fixed(UtcOffset::UTC)),
			format!(
				"meet at <t:{}:t> please",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		// Already passed today: the same wall time tomorrow.
		assert_eq!(
			convert_times("was at 09:15", now, fixed(UtcOffset::UTC)),
			format!(
				"was at <t:{}:t>",
				at(2026, 6, 2, 9, 15, UtcOffset::UTC).unix_timestamp()
			)
		);
		for (typed, expected) in [
			("2:30pm", at(2026, 6, 1, 14, 30, UtcOffset::UTC)),
			("2:30 PM", at(2026, 6, 1, 14, 30, UtcOffset::UTC)),
			("12:05am", at(2026, 6, 2, 0, 5, UtcOffset::UTC)),
			("12:05pm", at(2026, 6, 1, 12, 5, UtcOffset::UTC)),
			("0:05", at(2026, 6, 2, 0, 5, UtcOffset::UTC)),
			("23:59", at(2026, 6, 1, 23, 59, UtcOffset::UTC)),
		] {
			assert_eq!(
				convert_times(typed, now, fixed(UtcOffset::UTC)),
				format!("<t:{}:t>", expected.unix_timestamp()),
				"{typed}"
			);
		}
	}

	#[test]
	fn times_skip_code_links_mentions_and_malformed_forms() {
		let now = at(2026, 6, 1, 10, 0, UtcOffset::UTC);
		let convert = |text: &str| convert_times(text, now, fixed(UtcOffset::UTC));
		assert_eq!(convert("`14:30`"), "`14:30`");
		assert_eq!(convert("```\n14:30\n```"), "```\n14:30\n```");
		assert_eq!(
			convert("see https://example.com/at/14:30 ok"),
			"see https://example.com/at/14:30 ok"
		);
		assert_eq!(convert("<t:1700000000:t>"), "<t:1700000000:t>");
		assert!(convert("<@123456> at 14:30").contains("<t:"));
		assert_eq!(
			convert("meet at 14:30."),
			format!(
				"meet at <t:{}:t>.",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		assert_eq!(
			convert("9:00-17:00"),
			format!(
				"<t:{}:t>-<t:{}:t>",
				at(2026, 6, 2, 9, 0, UtcOffset::UTC).unix_timestamp(),
				at(2026, 6, 1, 17, 0, UtcOffset::UTC).unix_timestamp()
			)
		);
		assert_eq!(
			convert("see youtube.com/watch?v=x&t=14:30 ok"),
			"see youtube.com/watch?v=x&t=14:30 ok"
		);
		for malformed in [
			"24:00", "14:60", "13:30pm", "14:3", "14:300", "14:30:00", "a14:30", "114:30",
		] {
			assert_eq!(convert(malformed), malformed, "{malformed}");
		}
		// An unmatched backtick run leaves the rest alone rather than guessing.
		assert_eq!(convert("a ` b 14:30"), "a ` b 14:30");
	}

	#[test]
	fn time_conversion_is_bounded_and_day_rollover_uses_candidate_offset() {
		let now = at(2026, 6, 1, 10, 0, UtcOffset::UTC);
		let text = "18:00 ".repeat(20);
		let converted = convert_times(&text, now, fixed(UtcOffset::UTC));
		assert_eq!(converted.matches("<t:").count(), 16);

		// Spring-forward night: +01:00 until 01:00 UTC, then +02:00. A 02:30 typed
		// the evening before lands at 00:30 UTC on the next day, not 01:30 UTC.
		let plus_one = UtcOffset::from_hms(1, 0, 0).unwrap();
		let plus_two = UtcOffset::from_hms(2, 0, 0).unwrap();
		let transition = at(2026, 3, 29, 1, 0, UtcOffset::UTC).unix_timestamp();
		let resolver = move |unix: i64| {
			if unix < transition {
				plus_one
			} else {
				plus_two
			}
		};
		let evening = at(2026, 3, 28, 23, 0, plus_one);
		assert_eq!(
			convert_times("02:30", evening, resolver),
			format!(
				"<t:{}:t>",
				at(2026, 3, 29, 0, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
	}

	#[test]
	fn literal_rules_apply_in_order_outside_code_only() {
		let rules = vec![
			TextReplaceRule::new("cat".into(), "dog".into()),
			TextReplaceRule {
				whole_word: true,
				..TextReplaceRule::new("dog".into(), "fox".into())
			},
		];
		assert_eq!(
			replace_rules("cat cats `cat` dog", &rules),
			"fox dogs `cat` fox",
			"literal first, whole-word second; code untouched"
		);
		// A replacement containing its own search text applies once per match.
		assert_eq!(
			replace_rules("banana", &[TextReplaceRule::new("a".into(), "aa".into())]),
			"baanaanaa"
		);
		// Whole-word rejection does not hide a later overlapping match.
		let word = vec![TextReplaceRule {
			find: "aa".into(),
			replace: "b".into(),
			whole_word: true,
		}];
		assert_eq!(replace_rules("aa aaa aa", &word), "b ab b");
		// Empty and oversized rules are skipped, never matched.
		let invalid = vec![
			TextReplaceRule::new(String::new(), "x".into()),
			TextReplaceRule::new("a".repeat(300), "x".into()),
		];
		assert_eq!(replace_rules("aaa", &invalid), "aaa");
	}

	#[test]
	fn unindent_strips_only_the_common_indent_per_block() {
		assert_eq!(
			unindent("```rust\n    fn a() {}\n      fn b() {}\n\n    fn c() {}\n```"),
			"```rust\nfn a() {}\n  fn b() {}\n\nfn c() {}\n```"
		);
		// No common indent, unfenced text and fence lines stay as written.
		let plain = "    indented\n\tmore\n```\na\n  b\n```";
		assert_eq!(unindent(plain), plain);
		assert_eq!(
			unindent("x\n  ```\n\t\tone\n\t\ttwo\n  ```\ny"),
			"x\n  ```\none\ntwo\n  ```\ny"
		);
	}
}
