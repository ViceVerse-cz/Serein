//! Bounded SGR formatting for Discord's `ansi` fenced code blocks.
//! No terminal, OSC hyperlinks, cursor movement, or other side effects.

const MAX_SEQUENCE: usize = 64;
const MAX_PARAMS: usize = 32;
const MAX_RUNS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Color {
	Classic(u8),
	Bright(u8),
	Rgb([u8; 3]),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Style {
	pub foreground: Option<Color>,
	pub background: Option<Color>,
	pub bold: bool,
	pub italic: bool,
	pub underline: bool,
	pub strike: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Run {
	pub start: u32,
	pub end: u32,
	pub style: Style,
}

/// Discord-compatible preview palettes from the public color generator, with
/// legacy Solarized background colors. Explicit RGB colors are not recolored.
/// Source: https://rebane2001.com/discord-colored-text-generator/ (theme palettes).
pub(super) fn rgb(color: Color, background: bool, dark: bool) -> [u8; 3] {
	const DARK: [[u8; 3]; 8] = [
		[0, 0, 0],
		[236, 99, 97],
		[69, 163, 102],
		[206, 129, 0],
		[69, 145, 236],
		[245, 73, 201],
		[4, 159, 170],
		[182, 183, 188],
	];
	const LIGHT: [[u8; 3]; 8] = [
		[0, 0, 0],
		[231, 88, 88],
		[57, 155, 93],
		[192, 118, 0],
		[55, 137, 234],
		[228, 68, 187],
		[0, 152, 163],
		[182, 183, 188],
	];
	const BACKGROUND: [[u8; 3]; 8] = [
		[0x00, 0x2b, 0x36],
		[0xcb, 0x4b, 0x16],
		[0x58, 0x6e, 0x75],
		[0x65, 0x7b, 0x83],
		[0x83, 0x94, 0x96],
		[0x6c, 0x71, 0xc4],
		[0x93, 0xa1, 0xa1],
		[0xfd, 0xf6, 0xe3],
	];
	const BRIGHT: [[u8; 3]; 8] = [
		[128, 128, 128],
		[255, 0, 0],
		[0, 255, 0],
		[255, 255, 0],
		[0, 0, 255],
		[255, 0, 255],
		[0, 255, 255],
		[255, 255, 255],
	];
	match color {
		Color::Classic(n) if background => BACKGROUND[usize::from(n)],
		Color::Classic(n) if dark => DARK[usize::from(n)],
		Color::Classic(n) => LIGHT[usize::from(n)],
		Color::Bright(n) => BRIGHT[usize::from(n)],
		Color::Rgb(rgb) => rgb,
	}
}

fn indexed(index: u8) -> Color {
	match index {
		0..=7 => Color::Classic(index),
		8..=15 => Color::Bright(index - 8),
		16..=231 => {
			let n = index - 16;
			let level = |n: u8| if n == 0 { 0 } else { 55 + n * 40 };
			Color::Rgb([level(n / 36), level(n / 6 % 6), level(n % 6)])
		}
		232..=255 => Color::Rgb([8 + (index - 232) * 10; 3]),
	}
}

/// Parse one SGR parameter list transactionally. Unsupported style numbers are
/// ignored: Discord's color generator deliberately emits `7;34` and `1;2`.
/// In particular 2 and 7 must not be interpreted as a terminal's dim/reverse.
fn sgr(style: &mut Style, params: &[u8]) -> Option<()> {
	let mut values = [0u16; MAX_PARAMS];
	let mut len = 0;
	for param in params.split(|&byte| byte == b';') {
		let value = param.iter().try_fold(0u16, |n, &byte| {
			byte.is_ascii_digit().then_some(())?;
			n.checked_mul(10)?.checked_add(u16::from(byte - b'0'))
		})?;
		*values.get_mut(len)? = value;
		len += 1;
	}
	let mut next = *style;
	let mut args = values[..len].iter().copied();
	while let Some(code) = args.next() {
		match code {
			0 => next = Style::default(),
			1 => next.bold = true,
			3 => next.italic = true,
			4 => next.underline = true,
			9 => next.strike = true,
			22 => next.bold = false,
			23 => next.italic = false,
			24 => next.underline = false,
			29 => next.strike = false,
			30..=37 => next.foreground = Some(Color::Classic((code - 30) as u8)),
			39 => next.foreground = None,
			40..=47 => next.background = Some(Color::Classic((code - 40) as u8)),
			49 => next.background = None,
			90..=97 => next.foreground = Some(Color::Bright((code - 90) as u8)),
			100..=107 => next.background = Some(Color::Bright((code - 100) as u8)),
			38 | 48 => {
				let mut byte = || u8::try_from(args.next()?).ok();
				let color = match byte()? {
					2 => Color::Rgb([byte()?, byte()?, byte()?]),
					5 => indexed(byte()?),
					_ => return None,
				};
				if code == 38 {
					next.foreground = Some(color);
				} else {
					next.background = Some(color);
				}
			}
			_ => {}
		}
	}
	*style = next;
	Some(())
}

/// Recognize a complete, bounded CSI, returning its terminator and parameters.
/// Other complete CSI sequences are discarded, never performed. Invalid or
/// truncated escapes leave the visible suffix literal (the ESC itself is hidden).
fn csi(bytes: &[u8]) -> Option<(usize, u8)> {
	if bytes.first() != Some(&b'[') {
		return None;
	}
	let mut intermediate = false;
	for (i, &byte) in bytes.iter().enumerate().take(MAX_SEQUENCE).skip(1) {
		match byte {
			0x40..=0x7e => return Some((i, byte)),
			0x30..=0x3f if !intermediate => {}
			0x20..=0x2f => intermediate = true,
			_ => return None,
		}
	}
	None
}

/// Complete ANSI string controls are inert in a code fence. OSC allows BEL or
/// ST; DCS, SOS, PM and APC require ST. Keep the same bounded malformed-input
/// fallback as CSI rather than consuming the rest of the message.
fn string_control_len(bytes: &[u8]) -> Option<usize> {
	let osc = match bytes.first()? {
		b']' => true,
		b'P' | b'X' | b'^' | b'_' => false,
		_ => return None,
	};
	let bytes = &bytes[..bytes.len().min(MAX_SEQUENCE)];
	for i in 1..bytes.len() {
		if osc && bytes[i] == b'\x07' {
			return Some(i + 1);
		}
		if bytes[i] == b'\x1b' && bytes.get(i + 1) == Some(&b'\\') {
			return Some(i + 2);
		}
	}
	None
}

#[derive(Default)]
pub(super) struct Display {
	pub text: String,
	pub runs: Vec<Run>,
}

/// The caller already bounds the Markdown source to 8 KiB. At most 512 style
/// sections are retained; overflow displays the entire sanitized text plainly.
/// Tabs use the existing code block's four-space convention; visible UTF-8 is
/// preserved. Raw source remains separate for the explicit Copy code action.
pub(super) fn parse(source: &str) -> Display {
	let mut out = Display {
		text: String::with_capacity(source.len()),
		runs: Vec::new(),
	};
	let mut style = Style::default();
	let mut overflow = false;
	let mut rest = source;
	while let Some(chr) = rest.chars().next() {
		rest = &rest[chr.len_utf8()..];
		if chr == '\x1b' {
			if let Some((end, final_byte)) = csi(rest.as_bytes()) {
				if final_byte == b'm' {
					// CSI with private parameters/intermediates is not SGR.
					let _ = sgr(&mut style, &rest.as_bytes()[1..end]);
				}
				rest = &rest[end + 1..];
			} else if let Some(len) = string_control_len(rest.as_bytes()) {
				rest = &rest[len..];
			}
			continue;
		}
		if chr.is_control() && !matches!(chr, '\n' | '\t') {
			continue;
		}
		let start = out.text.len() as u32;
		if chr == '\t' {
			out.text.push_str("    ");
		} else {
			out.text.push(chr);
		}
		let end = out.text.len() as u32;
		if overflow {
			continue;
		}
		if let Some(last) = out.runs.last_mut().filter(|last| last.style == style) {
			last.end = end;
		} else if out.runs.len() == MAX_RUNS {
			out.runs.clear();
			overflow = true;
		} else {
			out.runs.push(Run { start, end, style });
		}
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;

	fn parts(display: &Display) -> Vec<(&str, Style)> {
		display
			.runs
			.iter()
			.map(|run| {
				(
					&display.text[run.start as usize..run.end as usize],
					run.style,
				)
			})
			.collect()
	}

	#[test]
	fn combined_log_colors_and_discord_generator_style_codes() {
		let display = parse(
			"\x1b[0;33;1m[12:34:56] \x1b[0;36;1m[Worker pool]\x1b[0m\x1b[1;2mINFO\x1b[7;32m: \x1b[2;3;2mService ready\x1b[0m",
		);
		assert_eq!(display.text, "[12:34:56] [Worker pool]INFO: Service ready");
		let parts = parts(&display);
		assert_eq!(
			parts[0],
			(
				"[12:34:56] ",
				Style {
					foreground: Some(Color::Classic(3)),
					bold: true,
					..Style::default()
				}
			)
		);
		assert_eq!(parts[1].1.foreground, Some(Color::Classic(6)));
		assert!(parts[1].1.bold && parts[2].1.bold);
		assert_eq!(parts[3].1.foreground, Some(Color::Classic(2)));
		assert!(parts[4].1.italic && parts[4].1.bold);
	}

	#[test]
	fn color_and_style_resets_and_utf8_ranges() {
		let display = parse(
			"\x1b[38;2;10;20;30;48;5;196;1;4;9mα\tβ\x1b[22;24;29;39;49m\nplain\x1b[103;91mX\x1b[mZ",
		);
		let parts = parts(&display);
		assert_eq!(
			parts[0],
			(
				"α    β",
				Style {
					foreground: Some(Color::Rgb([10, 20, 30])),
					background: Some(Color::Rgb([255, 0, 0])),
					bold: true,
					underline: true,
					strike: true,
					..Style::default()
				}
			)
		);
		assert_eq!(parts[1], ("\nplain", Style::default()));
		assert_eq!(parts[2].1.background, Some(Color::Bright(3)));
		assert_eq!(parts[3], ("Z", Style::default()));
	}

	#[test]
	fn malformed_and_non_sgr_sequences_are_inert() {
		let display = parse(
			"\x1b[31mred\x1b[0;38;2;999;0;0mstill red\x1b[2J\x1b[?25l\x07\0\x1b[0mplain\x1b[31",
		);
		assert_eq!(display.text, "redstill redplain[31");
		let parts = parts(&display);
		assert_eq!(parts[0].1.foreground, Some(Color::Classic(1)));
		assert_eq!(parts[1].1, Style::default());
	}

	#[test]
	fn complete_string_controls_are_inert_but_unterminated_suffix_remains_literal() {
		let display = parse(
			"\x1b[31mred\x1b]8;;https://example.test\x07link\x1b]8;;\x1b\\\x1bPpayload\x1b\\\x1bXpayload\x1b\\\x1b^payload\x1b\\\x1b_payload\x1b\\\x1b[0m plain",
		);
		assert_eq!(display.text, "redlink plain");
		assert_eq!(parts(&display)[0].1.foreground, Some(Color::Classic(1)));
		assert_eq!(parts(&display)[1], (" plain", Style::default()));

		assert_eq!(parse("a\x1b]8;;unfinished").text, "a]8;;unfinished");
		let long = "x".repeat(MAX_SEQUENCE);
		let source = format!("a\x1b]{long}\x07b");
		assert_eq!(parse(&source).text, format!("a]{long}b"));
	}

	#[test]
	fn run_budget_keeps_all_plain_text_without_controls() {
		let source = "\x1b[31mx\x1b[32my".repeat(MAX_RUNS);
		let display = parse(&source);
		assert!(display.runs.is_empty());
		assert_eq!(display.text, "xy".repeat(MAX_RUNS));
	}
}
