/*
 * Serein's manually reviewed adaptation of EquicordPlus SplitLargeMessages.
 * Upstream: https://github.com/Chaython/EquicordPlus/tree/81419e965380b30c5345c79097a1d9d7d2cbdad5/src/equicordplugins/splitLargeMessages
 * SPDX-License-Identifier: GPL-3.0-or-later
 * Copyright (c) 2025 Vendicated and contributors
 * Copyright (c) 2026 Serein port contributors
 * Licensed under GPL-3.0-or-later.
 */

use serein_extension_sdk::{AppInvocation, AppOutput, Element, HostEffect, Output};

const MAX_PART_BYTES: usize = 4096;
const MAX_PART_UTF16_UNITS: usize = 2000;
const MAX_SOURCE_BYTES: usize = 15_000;
const MAX_PARTS: usize = 15;

fn split_message(mut remaining: &str) -> Option<Vec<String>> {
	if remaining.len() > MAX_SOURCE_BYTES || remaining.contains('\0') {
		return None;
	}
	let mut chunks = Vec::new();
	while !remaining.is_empty() {
		let mut byte_end = 0;
		let mut utf16_units = 0;
		let mut newline = None;
		let mut space = None;

		for (start, character) in remaining.char_indices() {
			let next_end = start + character.len_utf8();
			let next_units = utf16_units + character.len_utf16();
			if next_end > MAX_PART_BYTES || next_units > MAX_PART_UTF16_UNITS {
				break;
			}
			byte_end = next_end;
			utf16_units = next_units;
			match character {
				'\n' => newline = Some(next_end),
				' ' => space = Some(next_end),
				_ => {}
			}
		}
		if byte_end == remaining.len() {
			chunks.push(remaining.to_owned());
			break;
		}
		if byte_end == 0 {
			return None;
		}

		let threshold = byte_end / 2;
		let split_at = newline
			.filter(|index| *index >= threshold)
			.or_else(|| space.filter(|index| *index >= threshold))
			.unwrap_or(byte_end);
		chunks.push(remaining[..split_at].to_owned());
		remaining = &remaining[split_at..];
		if chunks.len() > MAX_PARTS {
			return None;
		}
	}
	(chunks.len() > 1 && chunks.len() <= MAX_PARTS).then_some(chunks)
}

fn split_panel(chunks: &[String], notice: Option<&str>) -> AppOutput {
	let mut panel = vec![
		Element::Heading {
			text: "Manual Message Splitter".into(),
		},
		Element::Text {
			text: "Copy one part at a time, then paste and send each part yourself in order. Nothing is sent automatically.".into(),
		},
	];
	if let Some(notice) = notice {
		panel.push(Element::Text {
			text: notice.to_owned(),
		});
	}
	for (index, chunk) in chunks.iter().enumerate() {
		let part = index + 1;
		panel.push(Element::TextInput {
			id: format!("part-{part}"),
			label: format!("Part {part} of {}", chunks.len()),
			value: chunk.clone(),
		});
		panel.push(Element::Button {
			id: format!("copy-part-{part}"),
			label: format!("Propose copying part {part}"),
		});
	}
	AppOutput {
		output: Output {
			panel,
			..Output::default()
		},
		..AppOutput::default()
	}
}

fn split(input: &AppInvocation) -> AppOutput {
	let Some(draft) = input.invocation.composer.as_deref() else {
		return split_panel(
			&[],
			Some("The current draft is unavailable; nothing was split."),
		);
	};
	if draft.len() > MAX_SOURCE_BYTES {
		return split_panel(
			&[],
			Some("This draft exceeds the 15,000-byte limit; nothing was split."),
		);
	}
	if draft.contains('\0') {
		return split_panel(
			&[],
			Some("This draft contains a null character; nothing was split."),
		);
	}
	if draft.encode_utf16().count() <= MAX_PART_UTF16_UNITS && draft.len() <= MAX_PART_BYTES {
		return split_panel(
			&[],
			Some("This draft already fits in one part; nothing was changed."),
		);
	}
	match split_message(draft) {
		Some(chunks) => split_panel(&chunks, None),
		None => split_panel(
			&[],
			Some("This draft would require more than 15 parts; nothing was split."),
		),
	}
}

fn copy_part(input: &AppInvocation, action: &str) -> AppOutput {
	let Some(part) = action
		.strip_prefix("copy-part-")
		.and_then(|number| number.parse::<usize>().ok())
		.filter(|number| (1..=MAX_PARTS).contains(number))
	else {
		return AppOutput::default();
	};
	let key = format!("part-{part}");
	let Some(text) = input.invocation.values.get(&key) else {
		return split_panel(
			&[],
			Some("That part is no longer available. Split the draft again."),
		);
	};
	if text.is_empty()
		|| text.len() > MAX_PART_BYTES
		|| text.encode_utf16().count() > MAX_PART_UTF16_UNITS
		|| text.contains('\0')
	{
		return split_panel(
			&[],
			Some("This part is empty or exceeds the copy limits; nothing was copied."),
		);
	}
	let mut panel = split_panel_from_values(&input.invocation.values);
	panel.output.panel.insert(
		1,
		Element::Text {
			text: format!(
				"Part {part} is shown below. The clipboard changes only after you Apply."
			),
		},
	);
	panel
		.effects
		.push(HostEffect::CopyText { text: text.clone() });
	panel
}

fn split_panel_from_values(values: &std::collections::BTreeMap<String, String>) -> AppOutput {
	let mut chunks = Vec::new();
	for part in 1..=MAX_PARTS {
		let Some(value) = values.get(&format!("part-{part}")) else {
			break;
		};
		chunks.push(value.clone());
	}
	split_panel(&chunks, None)
}

fn handle(input: AppInvocation) -> AppOutput {
	if input.app_event.is_some() || input.message_event.is_some() {
		return AppOutput::default();
	}
	match input.invocation.action.as_str() {
		"split" => split(&input),
		action if action.starts_with("copy-part-") => copy_part(&input, action),
		_ => AppOutput::default(),
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::{Invocation, dispatch_typed, serde_json};

	fn run(input: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(&serde_json::to_vec(&input).unwrap(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	#[test]
	fn splitting_preserves_unicode_and_respects_both_host_and_message_limits() {
		let draft = format!("{}\n{}", "a".repeat(1999), "🦀".repeat(2500));
		let chunks = split_message(&draft).expect("draft has a bounded split");
		assert_eq!(chunks.concat(), draft);
		assert!(chunks.len() > 1);
		assert!(chunks.iter().all(|chunk| {
			chunk.len() <= MAX_PART_BYTES && chunk.encode_utf16().count() <= MAX_PART_UTF16_UNITS
		}));
	}

	#[test]
	fn panel_copy_proposes_only_the_selected_valid_part() {
		let output = run(serde_json::json!({
			"action": "split",
			"composer": format!("{}tail", "x".repeat(2000))
		}));
		assert!(output.effects.is_empty());
		assert!(output.output.replacement.is_none());
		let copy = run(serde_json::json!({
			"action": "copy-part-2",
			"values": {
				"part-1": "x".repeat(2000),
				"part-2": "tail"
			}
		}));
		assert!(matches!(
			copy.effects.as_slice(),
			[HostEffect::CopyText { text }] if text == "tail"
		));
		assert!(
			copy.output.panel.iter().any(
				|element| matches!(element, Element::Button { id, .. } if id == "copy-part-2")
			)
		);
	}

	#[test]
	fn oversized_or_invalid_parts_never_propose_clipboard_changes() {
		for value in ["x".repeat(MAX_PART_UTF16_UNITS + 1), "\0".to_owned()] {
			let output = run(serde_json::json!({
				"action": "copy-part-1",
				"values": {"part-1": value}
			}));
			assert!(output.effects.is_empty());
		}
		let mut values = std::collections::BTreeMap::new();
		values.insert("part-1".into(), "x".repeat(MAX_PART_BYTES + 1));
		let byte_oversized = copy_part(
			&AppInvocation {
				invocation: Invocation {
					action: "copy-part-1".into(),
					values,
					..Invocation::default()
				},
				..AppInvocation::default()
			},
			"copy-part-1",
		);
		assert!(byte_oversized.effects.is_empty());
		let oversized = run(serde_json::json!({
			"action": "split",
			"composer": "x".repeat(MAX_SOURCE_BYTES + 1)
		}));
		assert!(oversized.effects.is_empty());
		assert!(oversized.output.panel.iter().any(
			|element| matches!(element, Element::Text { text } if text.contains("15,000-byte"))
		));
	}

	#[test]
	fn missing_composer_is_reported_without_persisting_text() {
		let output = handle(AppInvocation {
			invocation: Invocation {
				action: "split".into(),
				..Invocation::default()
			},
			..AppInvocation::default()
		});
		assert!(output.output.storage.is_none());
		assert!(output.output.panel.iter().any(
			|element| matches!(element, Element::Text { text } if text.contains("unavailable"))
		));
	}
}
