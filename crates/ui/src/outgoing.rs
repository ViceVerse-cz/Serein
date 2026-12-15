//! Send-time rewriting of outgoing composer text, each behind a device-local
//! opt-in: bare clock times become Discord timestamp references for their next
//! occurrence, literal find/replace rules apply outside code, and fenced code
//! blocks lose the indentation common to all their non-empty lines. Code spans
//! and blocks are always left alone; time conversion also skips links,
//! mentions and existing timestamp references (replacements skip only code, so
//! a rule can match inside a link's text). Every transform is bounded.
use model::TextReplaceRule;
use std::ops::Range;

/// Most bare clock times converted in one message; the rest stay as written.
pub(crate) const MAX_TIMESTAMPS: usize = 16;
/// Most bytes replacement rules may produce while rewriting one message.
/// Rules that would exceed it are not applied at all (the draft is kept), so a
/// self-expanding rule chain cannot grow the text without bound.
pub(crate) const MAX_REPLACED_BYTES: usize = 16 * 1024;

/// Byte ranges of code in `text`: inline spans and fenced blocks. A run opens
/// code; the next run of the same marker and length closes an inline span, and
/// the next run of the same marker at least as long closes a fence. Tilde runs
/// shorter than three are plain text (strikethrough), not code. An unmatched
/// opening run makes the rest of the text code, so transforms err towards
/// leaving text alone.
fn code_ranges(text: &str) -> Vec<Range<usize>> {
	let bytes = text.as_bytes();
	let mut runs: Vec<(usize, usize, u8)> = Vec::new();
	let mut at = 0;
	while at < bytes.len() {
		let marker = bytes[at];
		if marker == b'`' || marker == b'~' {
			let start = at;
			while at < bytes.len() && bytes[at] == marker {
				at += 1;
			}
			if marker == b'`' || at - start >= 3 {
				runs.push((start, at, marker));
			}
		} else {
			at += 1;
		}
	}
	let mut ranges = Vec::new();
	let mut index = 0;
	while index < runs.len() {
		let (start, end, marker) = runs[index];
		let open = end - start;
		// A backtick fence pair on one line (```x```) is a code span, as the
		// renderer treats it, not a block opener: pairing it as a fence would
		// swallow the text after it (and let a later block's opener "close" it).
		// A code span closes only at a run of exactly the opener's length, and
		// only backtick runs spell spans: tildes are valid inside a tilde
		// fence's info string, so pairing them would expose the fence body.
		if open >= 3
			&& marker == b'`'
			&& let Some(next) = (index + 1..runs.len()).find(|&next| {
				let (next_start, next_end, next_marker) = runs[next];
				next_marker == marker
					&& next_end - next_start == open
					&& !text[end..next_start].contains('\n')
			}) {
			ranges.push(start..runs[next].1);
			index = next + 1;
			continue;
		}
		let closing = (index + 1..runs.len()).find(|&next| {
			let (next_start, next_end, next_marker) = runs[next];
			next_marker == marker
				&& if open >= 3 {
					next_end - next_start >= open
						&& is_closing_fence_line(text, next_start, next_end)
				} else {
					next_end - next_start == open
				}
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

/// Whether the run at `start..end` is a valid closing fence line: only
/// whitespace before it on its line and only whitespace after it, as the
/// renderer requires (`~~~not-a-closer` stays inside the block).
fn is_closing_fence_line(text: &str, start: usize, end: usize) -> bool {
	let line_start = text[..start].rfind('\n').map_or(0, |n| n + 1);
	if !text[line_start..start].trim().is_empty() {
		return false;
	}
	let line_end = text[end..].find('\n').map_or(text.len(), |n| end + n);
	text[end..line_end].trim().is_empty()
}

fn is_word_char(ch: char) -> bool {
	ch.is_alphanumeric() || ch == '_'
}

// ---------------------------------------------------------------------------
// Literal text replacement

/// `text` with every valid rule applied in order, outside code, or `None` when
/// the result would exceed [`MAX_REPLACED_BYTES`] (callers then keep the
/// original text). Each rule scans the output of the previous one left to
/// right; replacements are not rescanned by the rule that produced them, and
/// matches never overlap.
pub(crate) fn replace_rules(text: &str, rules: &[TextReplaceRule]) -> Option<String> {
	if text.len() > MAX_REPLACED_BYTES {
		return None;
	}
	let mut current = text.to_owned();
	for rule in rules {
		if rule.valid() {
			current = apply_rule(&current, rule)?;
		}
	}
	Some(current)
}

fn apply_rule(text: &str, rule: &TextReplaceRule) -> Option<String> {
	let mut out = String::with_capacity(text.len().min(MAX_REPLACED_BYTES));
	let mut at = 0;
	for range in code_ranges(text) {
		out = replace_plain(&text[at..range.start], rule, out)?;
		out.push_str(&text[range.clone()]);
		if out.len() > MAX_REPLACED_BYTES {
			return None;
		}
		at = range.end;
	}
	replace_plain(&text[at..], rule, out)
}

/// One plain (non-code) segment rewritten by `rule`, appended to `out`.
/// Whole-word boundaries are always read from this original segment, so a
/// rejected candidate cannot shift the context of the next one. Returns
/// `None` as soon as the output would pass [`MAX_REPLACED_BYTES`].
fn replace_plain(text: &str, rule: &TextReplaceRule, mut out: String) -> Option<String> {
	let fits = |out: &String, extra: usize| out.len() + extra <= MAX_REPLACED_BYTES;
	let mut cursor = 0;
	while let Some(relative) = text[cursor..].find(&rule.find) {
		let at = cursor + relative;
		let before_ok = !rule.whole_word
			|| text[..at]
				.chars()
				.next_back()
				.is_none_or(|ch| !is_word_char(ch));
		let after_at = at + rule.find.len();
		let after_ok = !rule.whole_word
			|| text[after_at..]
				.chars()
				.next()
				.is_none_or(|ch| !is_word_char(ch));
		if before_ok && after_ok {
			if !fits(&out, (at - cursor) + rule.replace.len()) {
				return None;
			}
			out.push_str(&text[cursor..at]);
			out.push_str(&rule.replace);
			cursor = after_at;
		} else {
			// Not a match: copy through the candidate's first character and
			// look again after it, so a rejected candidate cannot hide a
			// later overlapping one.
			let ch_len = text[at..].chars().next().unwrap().len_utf8();
			if !fits(&out, (at - cursor) + ch_len) {
				return None;
			}
			out.push_str(&text[cursor..at + ch_len]);
			cursor = at + ch_len;
		}
	}
	if !fits(&out, text.len() - cursor) {
		return None;
	}
	out.push_str(&text[cursor..]);
	Some(out)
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
/// `now`, resolving the offset at the candidate instant itself. Around a
/// daylight-saving change the candidate is tried under today's offset and the
/// offsets in effect just before and after the guessed instant (each checked
/// against the offset actually in effect there), so the second occurrence of a
/// repeated fall-back hour is found instead of skipping a day. When a local
/// time is skipped entirely (spring-forward gap), the search continues to the
/// following days rather than returning an unchecked guess.
fn next_occurrence(
	now: time::OffsetDateTime,
	hour: u32,
	minute: u32,
	offset_at: &dyn Fn(i64) -> time::UtcOffset,
) -> i64 {
	let time = time::Time::from_hms(hour as u8, minute as u8, 0)
		.expect("parse_time bounds the hour and minute");
	let mut fallback = now.unix_timestamp();
	for add in 0..3i64 {
		let date = now.date() + time::Duration::days(add);
		let wall = time::PrimitiveDateTime::new(date, time);
		let guess = wall.assume_offset(now.offset()).unix_timestamp();
		let mut offsets: Vec<time::UtcOffset> = Vec::with_capacity(3);
		for probe in [guess - 7200, guess, guess + 7200] {
			let offset = offset_at(probe);
			if !offsets.contains(&offset) {
				offsets.push(offset);
			}
		}
		let mut best: Option<i64> = None;
		for offset in offsets {
			let candidate = wall.assume_offset(offset).unix_timestamp();
			// The offset must be the one actually in effect at the candidate:
			// a wall time computed with an expired offset displays as a
			// different local time (the repeated-hour trap).
			if candidate >= now.unix_timestamp()
				&& offset_at(candidate) == offset
				&& best.is_none_or(|b| candidate < b)
			{
				best = Some(candidate);
			}
		}
		if let Some(candidate) = best {
			return candidate;
		}
		fallback = wall.assume_offset(now.offset()).unix_timestamp();
	}
	fallback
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

/// Whether `line` starts a fence, with its marker (backtick or tilde) and run length.
fn fence_run(line: &str) -> Option<(u8, usize)> {
	let trimmed = line.trim_start_matches([' ', '\t']);
	let marker = trimmed.as_bytes().first().copied()?;
	if marker != b'`' && marker != b'~' {
		return None;
	}
	let run = trimmed.len() - trimmed.trim_start_matches(marker as char).len();
	(run >= 3).then_some((marker, run))
}

/// Whether `line` validly closes a `marker` fence opened with `open` ticks:
/// same marker, at least as long, and nothing but whitespace after the run.
fn fence_closes(line: &str, marker: u8, open: usize) -> bool {
	let Some((found, run)) = fence_run(line) else {
		return false;
	};
	if found != marker || run < open {
		return false;
	}
	let trimmed = line.trim_start_matches([' ', '\t']);
	trimmed[run..].trim().is_empty()
}

/// Whether `line` holds a second run of `marker` (at least three long) after
/// its opening run: a one-line backtick pair such as ```inline```, which is a
/// code span for the renderer and never opens a block here. Tilde pairs do
/// not count: tildes are valid inside a tilde fence's info string.
fn line_closes_fence(line: &str, marker: u8) -> bool {
	if marker != b'`' {
		return false;
	}
	let trimmed = line.trim_start_matches([' ', '\t']);
	let open_end = trimmed.bytes().take_while(|byte| *byte == marker).count();
	let mut rest = &trimmed[open_end..];
	while let Some(at) = rest.find(marker as char) {
		let run = rest[at..]
			.bytes()
			.take_while(|byte| *byte == marker)
			.count();
		if run >= 3 {
			return true;
		}
		rest = &rest[at + run..];
	}
	false
}

/// `text` with the indentation common to all non-empty lines removed from every
/// fenced code block. Fence lines, blank lines and any deeper relative indent
/// are preserved; blocks that share no indentation are unchanged. A closing
/// fence must use the opener's marker and be at least as long, so a longer
/// fence can contain shorter fence lines.
pub(crate) fn unindent(text: &str) -> String {
	let lines: Vec<&str> = text.split('\n').collect();
	let mut out: Vec<String> = Vec::with_capacity(lines.len());
	let mut index = 0;
	while index < lines.len() {
		let Some((marker, open)) = fence_run(lines[index]) else {
			out.push(lines[index].to_owned());
			index += 1;
			continue;
		};
		if line_closes_fence(lines[index], marker) {
			out.push(lines[index].to_owned());
			index += 1;
			continue;
		}
		out.push(lines[index].to_owned());
		index += 1;
		let start = out.len();
		while index < lines.len() && !fence_closes(lines[index], marker, open) {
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
		assert_eq!(convert("~~~\n14:30\n~~~"), "~~~\n14:30\n~~~");
		assert_eq!(convert("````\n```\n14:30\n````"), "````\n```\n14:30\n````");
		// A one-line fence pair is a code span; text after it is plain again.
		assert_eq!(
			convert("```x``` then 14:30"),
			format!(
				"```x``` then <t:{}:t>",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		// A same-line tilde pair is not a code span: tildes are valid in a
		// tilde fence's info string, so the body stays code.
		let tilde_info = "~~~lang ~~~\ncat 14:30\n~~~";
		assert_eq!(convert(tilde_info), tilde_info);
		// A code span closes only at a run of exactly the opener's length: the
		// four-backtick run here is content, and the span ends at the final run.
		assert_eq!(
			convert("```x```` cat 14:30 z```"),
			"```x```` cat 14:30 z```"
		);
		// A fence line with text after the marker does not close the block.
		assert_eq!(
			convert("~~~\n  a\n  ~~~not-a-closer\n  14:30\n~~~"),
			"~~~\n  a\n  ~~~not-a-closer\n  14:30\n~~~"
		);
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

		// Spring-forward night: +01:00 until 01:00 UTC, then +02:00. A 03:30 typed
		// the evening before is 01:30 UTC (with the new offset), not 02:30 UTC
		// (which would display as 04:30).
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
			convert_times("03:30", evening, resolver),
			format!(
				"<t:{}:t>",
				at(2026, 3, 29, 1, 30, UtcOffset::UTC).unix_timestamp()
			)
		);

		// 02:30 does not exist on spring-forward day: the search moves on to
		// the next day, where 02:30 exists again under the new offset.
		assert_eq!(
			convert_times("02:30", evening, resolver),
			format!(
				"<t:{}:t>",
				at(2026, 3, 30, 2, 30, plus_two).unix_timestamp()
			)
		);

		// Fall-back night: -04:00 until 06:00 UTC, then -05:00. At 01:45 in the
		// first (daylight) 01:xx hour, the next 01:30 is the standard-time
		// occurrence the same morning, not tomorrow.
		let minus_four = UtcOffset::from_hms(-4, 0, 0).unwrap();
		let minus_five = UtcOffset::from_hms(-5, 0, 0).unwrap();
		let fall_transition = at(2026, 11, 1, 6, 0, UtcOffset::UTC).unix_timestamp();
		let fall_resolver = move |unix: i64| {
			if unix < fall_transition {
				minus_four
			} else {
				minus_five
			}
		};
		let first_0145 = at(2026, 11, 1, 1, 45, minus_four);
		assert_eq!(
			convert_times("01:30", first_0145, fall_resolver),
			format!(
				"<t:{}:t>",
				at(2026, 11, 1, 1, 30, minus_five).unix_timestamp()
			)
		);

		// At local midnight on fall-back day, 02:30 is still ahead in standard
		// time; the daylight reading (06:30 UTC) would display as 01:30 and
		// must be rejected in favour of 07:30 UTC.
		let midnight = at(2026, 11, 1, 0, 0, minus_four);
		assert_eq!(
			convert_times("02:30", midnight, fall_resolver),
			format!(
				"<t:{}:t>",
				at(2026, 11, 1, 2, 30, minus_five).unix_timestamp()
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
			Some("fox dogs `cat` fox".into()),
			"literal first, whole-word second; code untouched"
		);
		// A replacement containing its own search text applies once per match.
		assert_eq!(
			replace_rules("banana", &[TextReplaceRule::new("a".into(), "aa".into())]),
			Some("baanaanaa".into())
		);
		let fenced = "~~~\n  a\n  ~~~not-a-closer\n  b\n~~~";
		assert_eq!(
			replace_rules(fenced, &[TextReplaceRule::new("b".into(), "x".into())]),
			Some(fenced.into()),
			"the invalid closer keeps b inside the code block"
		);
		// The one-line pair before a real block must not let that block's body
		// be treated as plain text.
		let second_block = "```x```\n```\ncode\n```";
		assert_eq!(
			replace_rules(
				second_block,
				&[TextReplaceRule::new("code".into(), "changed".into())]
			),
			Some(second_block.into())
		);
		// Whole-word rejection does not hide a later overlapping match.
		let word = vec![TextReplaceRule {
			find: "aa".into(),
			replace: "b".into(),
			whole_word: true,
		}];
		assert_eq!(replace_rules("aa aaa aa", &word), Some("b aaa b".into()));
		assert_eq!(replace_rules("aaa", &word), Some("aaa".into()));
		// Empty and oversized rules are skipped, never matched.
		let invalid = vec![
			TextReplaceRule::new(String::new(), "x".into()),
			TextReplaceRule::new("a".repeat(300), "x".into()),
		];
		assert_eq!(replace_rules("aaa", &invalid), Some("aaa".into()));
		// Chained self-expanding rules stop at the output budget instead of
		// growing without bound; the caller keeps the original draft.
		let expanding: Vec<TextReplaceRule> = (0..4)
			.map(|_| TextReplaceRule::new("a".into(), "aa".into()))
			.collect();
		assert_eq!(replace_rules(&"a".repeat(2000), &expanding), None);
		assert_eq!(
			replace_rules(
				&"a".repeat(2000),
				&[TextReplaceRule::new("a".into(), "aa".into())]
			)
			.map(|text| text.len()),
			Some(4000)
		);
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
		assert_eq!(unindent("~~~\n  a\n  b\n~~~"), "~~~\na\nb\n~~~");
		assert_eq!(
			unindent("````\n  a\n  ```\n  b\n````"),
			"````\na\n```\nb\n````",
			"a longer fence may contain a shorter fence line"
		);
		assert_eq!(
			unindent("~~~\n  a\n  ~~~not-a-closer\n  b\n~~~"),
			"~~~\na\n~~~not-a-closer\nb\n~~~",
			"both body lines unindent; the invalid closer stays body text"
		);
		// A same-line tilde pair is not a code span: the indented body of a
		// tilde fence whose info string holds tildes still unindents.
		assert_eq!(
			unindent("~~~lang ~~~\n  a\n  b\n~~~"),
			"~~~lang ~~~\na\nb\n~~~"
		);
		// A one-line fence pair is a code span, not a block opener.
		let inline = "```inline```\n  prose\n  more";
		assert_eq!(unindent(inline), inline);
	}
}
