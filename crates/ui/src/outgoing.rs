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
	// (start, end, marker, escaped): a run preceded by an odd number of
	// backslashes cannot open code, but may still close it — inside a span a
	// literal backslash before the closing run is content, not an escape.
	let mut runs: Vec<(usize, usize, u8, bool)> = Vec::new();
	let mut at = 0;
	while at < bytes.len() {
		let marker = bytes[at];
		if marker == b'`' || marker == b'~' {
			let start = at;
			while at < bytes.len() && bytes[at] == marker {
				at += 1;
			}
			if marker == b'`' || at - start >= 3 {
				let mut backslashes = 0;
				let mut before = start;
				while before > 0 && bytes[before - 1] == b'\\' {
					backslashes += 1;
					before -= 1;
				}
				runs.push((start, at, marker, backslashes % 2 == 1));
			}
		} else {
			at += 1;
		}
	}
	let mut ranges = Vec::new();
	let mut index = 0;
	while index < runs.len() {
		let (start, end, marker, escaped) = runs[index];
		// Tildes have no inline spans, so an escaped tilde run is just text.
		if escaped && marker == b'~' {
			index += 1;
			continue;
		}
		// An escape consumes one tick; the remainder of the run can still open.
		let start = if escaped { start + 1 } else { start };
		if start >= end {
			index += 1;
			continue;
		}
		let open = end - start;
		// The fence-line context of an opener of 3+ ticks: its blockquote
		// prefix bounds where its closer may stand, and a tilde opener only
		// counts on a fence line at all (a mid-text run is prose).
		let opener = if open >= 3 {
			fence_line_context(text, start)
		} else {
			None
		};
		if marker == b'~' && open >= 3 && opener.as_ref().is_none_or(|line| line.indent >= 4) {
			index += 1;
			continue;
		}
		// A backtick fence pair on one line (```x```) is a code span, as the
		// renderer treats it, not a block opener: pairing it as a fence would
		// swallow the text after it (and let a later block's opener "close" it).
		// A code span closes only at a run of exactly the opener's length, and
		// only backtick runs spell spans: tildes are valid inside a tilde
		// fence's info string, so pairing them would expose the fence body.
		if open >= 3
			&& marker == b'`'
			&& let Some(next) = (index + 1..runs.len()).find(|&next| {
				let (next_start, next_end, next_marker, _) = runs[next];
				next_marker == marker
					&& next_end - next_start == open
					&& !text[end..next_start].contains('\n')
			}) {
			ranges.push(start..runs[next].1);
			index = next + 1;
			continue;
		}
		// A fence closes only in the same container; a mid-line opener keeps
		// the historical top-level closing line.
		let fallback = FenceLine::top_level();
		let opener_line = opener.as_ref().unwrap_or(&fallback);
		let closing = (index + 1..runs.len()).find(|&next| {
			let (next_start, next_end, next_marker, _) = runs[next];
			next_marker == marker
				&& if open >= 3 {
					next_end - next_start >= open
						&& is_closing_fence_line(text, next_start, next_end, opener_line)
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

/// Where a fence run stands on its line: the blockquote prefix (one `>` per
/// nesting level) and the indent in columns between the last `>` (or the
/// margin) and the run. `None` when other text precedes the run on its line.
struct FenceLine {
	quote: String,
	indent: usize,
	column: usize,
	list_content: Option<usize>,
}

impl FenceLine {
	fn top_level() -> Self {
		Self {
			quote: String::new(),
			indent: 0,
			column: 0,
			list_content: None,
		}
	}
}

fn fence_line_context(text: &str, start: usize) -> Option<FenceLine> {
	let line_start = text[..start].rfind('\n').map_or(0, |n| n + 1);
	let mut quote = String::new();
	let mut indent = 0;
	let mut column = 0;
	let mut list_seen = false;
	let mut list_content = None;
	let prefix: Vec<char> = text[line_start..start].chars().collect();
	let mut at = 0;
	while at < prefix.len() {
		match prefix[at] {
			' ' => {
				indent += 1;
				column += 1;
			}
			'\t' => {
				let width = 4 - (column % 4);
				indent += width;
				column += width;
			}
			'>' => {
				if indent > 3 {
					return None;
				}
				quote.push('>');
				indent = 0;
				column = 0;
				list_seen = false;
				list_content = None;
			}
			'-' | '*' | '+' | '0'..='9' => {
				if list_seen || indent > 3 {
					return None;
				}
				let end = list_marker_end(&prefix, at)?;
				column += end - at;
				list_content = Some(column + 1);
				list_seen = true;
				indent = 0;
				at = end;
				continue;
			}
			_ => return None,
		}
		at += 1;
	}
	Some(FenceLine {
		quote,
		indent,
		column,
		list_content,
	})
}
/// Index just past a list marker at `at` (`-`/`*`/`+`/`1.`/`1)` + whitespace), if any.
fn list_marker_end(chars: &[char], at: usize) -> Option<usize> {
	match chars[at] {
		'-' | '*' | '+' => matches!(chars.get(at + 1), Some(' ' | '\t')).then_some(at + 1),
		'0'..='9' => {
			let mut end = at + 1;
			while end < chars.len() && chars[end].is_ascii_digit() {
				end += 1;
			}
			(end - at <= 9
				&& matches!(chars.get(end), Some('.' | ')'))
				&& matches!(chars.get(end + 1), Some(' ' | '\t')))
			.then_some(end + 1)
		}
		_ => None,
	}
}
/// Whether the run at `start..end` validly closes a fence opened in
/// container `quote`: same blockquote prefix, at most three columns of
/// indent, and only whitespace after the run, as the renderer requires
/// (`~~~not-a-closer` stays inside the block).
fn is_closing_fence_line(text: &str, start: usize, end: usize, opener: &FenceLine) -> bool {
	let Some(line) = fence_line_context(text, start) else {
		return false;
	};
	if line.quote != opener.quote {
		return false;
	}
	// A new list marker never closes; following a list opener, only a
	// continuation line at the list content column (within three) does.
	let container_ok = match opener.list_content {
		None => line.list_content.is_none() && line.indent < 4,
		Some(col) => line.list_content.is_none() && line.column >= col && line.column - col <= 3,
	};
	if !container_ok {
		return false;
	}
	let line_end = text[end..].find('\n').map_or(text.len(), |n| end + n);
	text[end..line_end].trim().is_empty()
}
fn is_word_char(ch: char) -> bool {
	ch.is_alphanumeric() || ch == '_' || is_combining_mark(ch)
}

/// Combining marks, in the Unicode blocks where they cluster (std exposes no
/// general-category check): a whole-word rule must not match the base letters
/// standing before one, as in `cafe\u{301}`.
fn is_combining_mark(ch: char) -> bool {
	matches!(
		ch as u32,
		0x0300..=0x036F
			| 0x0483..=0x0489
			| 0x0591..=0x05C7
			| 0x0610..=0x061A
			| 0x064B..=0x065F
			| 0x0670
			| 0x06D6..=0x06ED
			| 0x0711
			| 0x0730..=0x074A
			| 0x07A6..=0x07B0
			| 0x07EB..=0x07F3
			| 0x0816..=0x082D
			| 0x0859..=0x085B
			| 0x08D4..=0x0903
			| 0x093A..=0x093C
			| 0x0941..=0x0948
			| 0x094D
			| 0x0951..=0x0957
			| 0x0962..=0x0963
			| 0x1AB0..=0x1AFF
			| 0x1DC0..=0x1DFF
			| 0x20D0..=0x20FF
			| 0xFE00..=0xFE0F
			| 0xFE20..=0xFE2F
			| 0xE0100..=0xE01EF
	)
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
		&& stop + 3 <= end
		&& let Some(pm) = word_at(stop + 1)
		&& text[stop + 3..end]
			.chars()
			.next()
			.is_none_or(|ch| !is_word_char(ch))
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
/// daylight-saving change the candidate is tried under every offset probed
/// across the plausible window around the guessed instant (each checked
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
		// Probe hourly across the whole plausible offset window: a rollback
		// can exceed two hours (Antarctica/Casey fell back three), and the
		// offset in effect at the true candidate must be among those tried.
		for delta in -26..=26 {
			let probe = guess + delta * 3600;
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
			if i128::from(candidate) * 1_000_000_000 >= now.unix_timestamp_nanos()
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
/// Whether `at` stands immediately after a markup token (`<@123>`,
/// `<t:…:t>`): such an end is a valid boundary for a following link,
/// unlike a letter inside an ordinary word.
fn is_markup_token_end(text: &str, at: usize) -> bool {
	let before = &text[..at];
	if !before.ends_with('>') {
		return false;
	}
	let Some(open) = before.rfind('<') else {
		return false;
	};
	let token = &before[open..];
	token.len() >= 3
		&& !token.contains(char::is_whitespace)
		&& !token[1..token.len() - 1].contains(['<', '>'])
}

fn link_run_end(text: &str, at: usize, range: &Range<usize>) -> Option<usize> {
	if at > 0 {
		let prev = text[..at].chars().next_back()?;
		if !prev.is_whitespace() && prev != '(' && !is_markup_token_end(text, at) {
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
struct FenceRun {
	marker: u8,
	run: usize,
	list_content: Option<usize>,
	column: usize,
	end: usize,
}

fn fence_run(line: &str) -> Option<FenceRun> {
	let indexed: Vec<(usize, char)> = line.char_indices().collect();
	let chars: Vec<char> = indexed.iter().map(|(_, ch)| *ch).collect();
	let mut indent = 0;
	let mut column = 0;
	let mut list_seen = false;
	let mut list_content = None;
	let mut at = 0;
	while at < chars.len() {
		match chars[at] {
			' ' => {
				indent += 1;
				column += 1;
			}
			'\t' => {
				let width = 4 - (column % 4);
				indent += width;
				column += width;
			}
			'-' | '*' | '+' | '0'..='9' => {
				if list_seen || indent > 3 {
					return None;
				}
				let end = list_marker_end(&chars, at)?;
				column += end - at;
				list_content = Some(column + 1);
				list_seen = true;
				indent = 0;
				at = end;
				continue;
			}
			'`' | '~' => {
				if indent >= 4 {
					return None;
				}
				let mut run = 0;
				while at + run < chars.len() && chars[at + run] == chars[at] {
					run += 1;
				}
				let end = if at + run < indexed.len() {
					indexed[at + run].0
				} else {
					line.len()
				};
				return (run >= 3).then_some(FenceRun {
					marker: chars[at] as u8,
					run,
					list_content,
					column,
					end,
				});
			}
			_ => return None,
		}
		at += 1;
	}
	None
}

fn fence_closes(line: &str, opener: &FenceRun) -> bool {
	let Some(found) = fence_run(line) else {
		return false;
	};
	if found.marker != opener.marker || found.run < opener.run {
		return false;
	}
	let container_ok = match opener.list_content {
		None => found.list_content.is_none(),
		Some(col) => found.list_content.is_none() && found.column >= col && found.column - col <= 3,
	};
	container_ok && line[found.end..].trim().is_empty()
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
		let Some(opener) = fence_run(lines[index]) else {
			out.push(lines[index].to_owned());
			index += 1;
			continue;
		};
		if line_closes_fence(lines[index], opener.marker) {
			out.push(lines[index].to_owned());
			index += 1;
			continue;
		}
		out.push(lines[index].to_owned());
		index += 1;
		let start = out.len();
		while index < lines.len() && !fence_closes(lines[index], &opener) {
			out.push(lines[index].to_owned());
			index += 1;
		}
		unindent_block(&mut out[start..], &opener);
		if index < lines.len() {
			out.push(lines[index].to_owned());
			index += 1;
		}
	}
	out.join("\n")
}

fn unindent_block(lines: &mut [String], opener: &FenceRun) {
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
	// In a list item, keep the container indentation and strip only beyond it.
	let strip = match opener.list_content {
		None => common.clone(),
		Some(keep) => {
			let mut cols = 0;
			let mut remove = String::new();
			for ch in common.chars() {
				let width = if ch == '\t' { 4 - (cols % 4) } else { 1 };
				if cols >= keep {
					remove.push(ch);
				}
				cols += width;
			}
			remove
		}
	};
	if strip.is_empty() {
		return;
	}
	// Stripping must not promote an interior line into a closing fence.
	if lines
		.iter()
		.filter(|line| !line.trim().is_empty())
		.any(|line| {
			!fence_closes(line, opener)
				&& line
					.strip_prefix(&strip)
					.is_some_and(|stripped| fence_closes(stripped, opener))
		}) {
		return;
	}
	for line in lines.iter_mut().filter(|line| !line.trim().is_empty()) {
		if let Some(stripped) = line.strip_prefix(&strip) {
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
		// A spaced meridiem must be a complete token: Amsterdam is a word
		// after a 24-hour time, not am.
		assert_eq!(
			convert_times("14:30 Amsterdam time", now, fixed(UtcOffset::UTC)),
			format!(
				"<t:{}:t> Amsterdam time",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		// A candidate a fraction of a second ago is already past, so the
		// next occurrence is tomorrow; an exact match still stands.
		let half_past = at(2026, 6, 1, 14, 30, UtcOffset::UTC) + time::Duration::milliseconds(500);
		assert_eq!(
			convert_times("14:30", half_past, fixed(UtcOffset::UTC)),
			format!(
				"<t:{}:t>",
				at(2026, 6, 2, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		assert_eq!(
			convert_times(
				"14:30",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC),
				fixed(UtcOffset::UTC)
			),
			format!(
				"<t:{}:t>",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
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

		// A fence opened in a blockquote closes only inside that quote, so
		// the standalone block after it keeps its body out of reach.
		let quoted = "> ~~~\n> x\n> ~~~\n\n~~~\ncat 14:30\n~~~";
		assert_eq!(convert(quoted), quoted);
		let listed = "- ~~~\n  cat 14:30\n  ~~~";
		assert_eq!(convert(listed), listed);
		assert_eq!(
			convert("- ~~~\n  cat 14:30\n  ~~~\n14:30"),
			format!(
				"- ~~~\n  cat 14:30\n  ~~~\n<t:{}:t>",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		// A new list marker does not close a top-level fence.
		let listed_body = "~~~\n- ~~~\ncat 14:30\n~~~";
		assert_eq!(convert(listed_body), listed_body);
		// An escaped tilde run is plain text.
		assert_eq!(
			convert("\\~~~ cat 14:30"),
			format!(
				"\\~~~ cat <t:{}:t>",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		assert_eq!(convert("\\``cat 14:30`"), "\\``cat 14:30`");
		// An escaped backtick cannot open a span, but a literal backslash
		// inside a span does not stop the closing run from closing it.
		assert_eq!(convert("\\` and `cat 14:30`"), "\\` and `cat 14:30`");
		assert_eq!(
			convert("`a\\` 14:30"),
			format!(
				"`a\\` <t:{}:t>",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		// A tilde run in running prose is not a fence opener.
		assert_eq!(
			convert("approx ~~~ maybe 14:30"),
			format!(
				"approx ~~~ maybe <t:{}:t>",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		// A marker indented four spaces is code inside the block, not its
		// closer; three spaces still closes.
		let indented = "~~~\n    a\n    ~~~\n    cat 14:30\n~~~";
		assert_eq!(convert(indented), indented);
		assert_eq!(
			convert("~~~\n   a\n   ~~~\n14:30"),
			format!(
				"~~~\n   a\n   ~~~\n<t:{}:t>",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
		// A link immediately after a mention token is still a link.
		assert_eq!(
			convert("<@123456>https://example.com/at-14:30"),
			"<@123456>https://example.com/at-14:30"
		);
		// A one-line pair before a fenced block: the block stays code.
		assert_eq!(
			convert("```x``` then 14:30\n```\ncat 14:30\n```"),
			format!(
				"```x``` then <t:{}:t>\n```\ncat 14:30\n```",
				at(2026, 6, 1, 14, 30, UtcOffset::UTC).unix_timestamp()
			)
		);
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
		// A three-hour rollback (Antarctica/Casey, March 2023: +11 to +08
		// at 03:00 local): at 00:45+11 the next 00:30 is the +08 occurrence
		// later the same morning, which a two-hour probe window misses.
		let plus_eleven = UtcOffset::from_hms(11, 0, 0).unwrap();
		let plus_eight = UtcOffset::from_hms(8, 0, 0).unwrap();
		let casey_transition = at(2023, 3, 8, 16, 0, UtcOffset::UTC).unix_timestamp();
		let casey_resolver = move |unix: i64| {
			if unix < casey_transition {
				plus_eleven
			} else {
				plus_eight
			}
		};
		let casey_now = at(2023, 3, 9, 0, 45, plus_eleven);
		assert_eq!(
			convert_times("00:30", casey_now, casey_resolver),
			format!(
				"<t:{}:t>",
				at(2023, 3, 9, 0, 30, plus_eight).unix_timestamp()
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
		// A fence opened in a blockquote never closes on the standalone
		// fence after the quote ends.
		let quoted = "> ~~~\n> x\n> ~~~\n\n~~~\ncat\n~~~";
		assert_eq!(
			replace_rules(quoted, &[TextReplaceRule::new("cat".into(), "dog".into())]),
			Some(quoted.into())
		);
		let listed = "- ~~~\n  cat\n  ~~~";
		assert_eq!(
			replace_rules(listed, &[TextReplaceRule::new("cat".into(), "dog".into())]),
			Some(listed.into())
		);
		// A combining mark is part of the word before it.
		let cafe = vec![TextReplaceRule {
			find: "cafe".into(),
			replace: "tea".into(),
			whole_word: true,
		}];
		assert_eq!(
			replace_rules("cafe cafe\u{301}", &cafe),
			Some("tea cafe\u{301}".into())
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
		// A marker indented four-plus spaces is interior code, not a
		// closer, and unindenting must not promote it into one.
		let deep = "~~~\n    a\n    ~~~\n    cat\n~~~";
		assert_eq!(unindent(deep), deep);
		let promoted = "~~~\n      ~~~\n    a\n~~~";
		assert_eq!(unindent(promoted), promoted);
		// Three spaces still close a fence, and the body unindents.
		assert_eq!(unindent("~~~\n   a\n   b\n   ~~~"), "~~~\na\nb\n   ~~~");
		assert_eq!(
			unindent("- ~~~\n    cat\n      dog\n  ~~~"),
			"- ~~~\n  cat\n    dog\n  ~~~"
		);
	}
}
