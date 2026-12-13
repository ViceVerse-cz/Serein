/*
 * Media Favorites
 * Copyright (c) 2026 Serein contributors.
 *
 * Saves attachment links, embed media links and media links from message text. Serein
 * exposes signed attachment and embed media URLs only with the `attachment_urls` grant;
 * media bytes never reach the plugin.
 *
 * This program is free software: you can redistribute it and/or modify it under the
 * terms of the MIT License or the Apache License, Version 2.0, at your option.
 */
use serde::{Deserialize, Serialize};
use serein_extension_sdk::{
	AppAction, AppInvocation, AppOutput, AttachmentMark, AttachmentSnapshot, Element, EmbedMark,
	EmbedMediaSlot, HostEffect, Invocation, MediaPicker, MediaPickerItem, MediaPickerKind,
	MessageActionInvocation, MessageDetailSnapshot, Output, SelectedMessageRef, serde_json,
};
use std::{
	collections::BTreeSet,
	hash::{DefaultHasher, Hash, Hasher},
};

// The store lives inside one invocation, whose serialized size the host caps
// at 256 KiB; the snapshot and refs riding along need the remaining headroom.
// When embedded in the next request, punctuation in stored JSON is escaped.
const MAX_ESCAPED_STORAGE: usize = 224 * 1024;
const MAX_STORAGE_BYTES: usize = 192 * 1024;
// Mirrors the host's serialized input/output cap; write outputs must fit it.
const MAX_IO_BYTES: usize = 256 * 1024;
// Mirrors the host's per-response mark cap.
const MAX_MARKS: usize = 1_000;
const MAX_ATTACHMENTS: usize = 10;
const MAX_EMBEDS: usize = 10;
const MAX_EMBED_INDEX: u16 = 64;
const MAX_LINKS: usize = 10;
const MAX_OPTION_BYTES: usize = 128;
const MAX_PANEL_ITEMS: usize = 32;
const MAX_PICKER_ITEMS: usize = 200;

const MAX_SEND_CHARS: usize = 2_000;
const CORRUPT: &str = "Saved favorites are invalid or too large. Nothing was changed; the original store was preserved.";
const STORAGE_LIMIT: &str = "Favorites are full. Remove an item to make room.";
const ATTACHMENTS_LIMIT: &str =
	"This message already has 10 saved attachments. Remove one to save another.";
const EMBEDS_LIMIT: &str = "This message already has 10 saved embeds. Remove one to save another.";

// Compact storage keys: the serialized store repeats them per item and the
// invocation size budget is the capacity limit. The long legacy names stay
// as read aliases, so older stores and backups migrate on the next save.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
	#[serde(rename = "f", alias = "favorites")]
	favorites: Vec<Favorite>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Favorite {
	#[serde(rename = "c", alias = "channel_id")]
	channel_id: String,
	#[serde(rename = "m", alias = "message_id")]
	message_id: String,
	#[serde(rename = "a", alias = "attachments")]
	attachments: Vec<Attachment>,
	#[serde(rename = "e", alias = "embeds")]
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	embeds: Vec<SavedEmbed>,
	#[serde(rename = "l", alias = "links")]
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	links: Vec<Link>,
	#[serde(rename = "t", alias = "attachments_truncated")]
	#[serde(default, skip_serializing_if = "is_false")]
	attachments_truncated: bool,
}

impl Favorite {
	fn is_empty(&self) -> bool {
		self.attachments.is_empty() && self.embeds.is_empty() && self.links.is_empty()
	}
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct SavedEmbed {
	#[serde(rename = "i", alias = "embed_index")]
	embed_index: u16,
	#[serde(rename = "s", alias = "slot")]
	slot: EmbedMediaSlot,
	#[serde(rename = "u", alias = "url")]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Attachment {
	// Older backups lack spoiler metadata. Only preview explicitly safe images.
	#[serde(rename = "s", alias = "spoiler")]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	spoiler: Option<bool>,
	#[serde(rename = "i", alias = "id")]
	#[serde(default, skip_serializing_if = "String::is_empty")]
	id: String,
	#[serde(rename = "f", alias = "filename")]
	filename: String,
	#[serde(rename = "z", alias = "size")]
	size: u64,
	// Keep the MIME type when the filename alone cannot identify the media.
	#[serde(rename = "t", alias = "content_type")]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	content_type: Option<String>,
	#[serde(rename = "u", alias = "url")]
	#[serde(default, skip_serializing_if = "Option::is_none")]
	url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Link {
	#[serde(rename = "l", alias = "label")]
	label: String,
	#[serde(rename = "u", alias = "url")]
	url: String,
}

fn is_false(value: &bool) -> bool {
	!value
}

fn valid_id(value: &str) -> bool {
	// Fingerprint-sized digit strings; fold by hand instead of the generic
	// integer parser, which dominates validation cost on large stores.
	if value.is_empty() || value.len() > 20 {
		return false;
	}
	let mut id: u64 = 0;
	for byte in value.bytes() {
		if !byte.is_ascii_digit() {
			return false;
		}
		match id
			.checked_mul(10)
			.and_then(|value| value.checked_add(u64::from(byte - b'0')))
		{
			Some(value) => id = value,
			None => return false,
		}
	}
	id != 0
}

fn valid_label(value: &str, max: usize) -> bool {
	!value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn valid_url(value: &str) -> bool {
	if value.len() > 2048
		|| value
			.bytes()
			.any(|b| b <= b' ' || matches!(b, b'\\' | b'<' | b'>' | b'"' | 127))
		|| (!value.is_ascii() && value.chars().any(|c| c.is_whitespace() || c.is_control()))
	{
		return false;
	}
	let Some(rest) = value.strip_prefix("https://") else {
		return false;
	};
	let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
	let host = authority.strip_suffix(":443").unwrap_or(authority);
	// A numeric last label triggers IPv4 parsing in the host URL parser.
	let last = host.rsplit('.').next().unwrap_or_default();
	if last.bytes().all(|b| b.is_ascii_digit())
		|| last
			.strip_prefix("0x")
			.or_else(|| last.strip_prefix("0X"))
			.is_some_and(|hex| hex.bytes().all(|b| b.is_ascii_hexdigit()))
	{
		return host.parse::<std::net::Ipv4Addr>().is_ok();
	}
	!host.is_empty()
		&& host.split('.').all(|label| {
			!label.is_empty()
				&& label
					.bytes()
					.all(|b| b.is_ascii_alphanumeric() || b == b'-')
		})
}

fn clean_label(value: &str, max: usize) -> String {
	let clean: String = value
		.chars()
		.filter(|character| !character.is_control())
		.collect();
	truncate_utf8(&clean, max).to_owned()
}

fn truncate_utf8(value: &str, max: usize) -> &str {
	if value.len() <= max {
		return value;
	}
	let mut end = max;
	while !value.is_char_boundary(end) {
		end -= 1;
	}
	&value[..end]
}

impl Saved {
	fn count(&self) -> usize {
		self.favorites
			.iter()
			.map(|f| f.attachments.len() + f.embeds.len() + f.links.len())
			.sum()
	}

	fn validate(&self) -> bool {
		let mut seen = BTreeSet::new();
		for favorite in &self.favorites {
			if !valid_id(&favorite.channel_id) || !valid_id(&favorite.message_id) {
				return false;
			}
			if !seen.insert((favorite.channel_id.as_str(), favorite.message_id.as_str())) {
				return false;
			}
			if favorite.attachments.len() > MAX_ATTACHMENTS
				|| favorite.embeds.len() > MAX_EMBEDS
				|| favorite.links.len() > MAX_LINKS
			{
				return false;
			}
			if favorite.is_empty() {
				return false;
			}
			let mut embed_keys = BTreeSet::new();
			for embed in &favorite.embeds {
				if embed.embed_index > MAX_EMBED_INDEX
					|| !embed_keys.insert((embed.embed_index, embed.slot))
				{
					return false;
				}
				if let Some(url) = &embed.url
					&& !valid_url(url)
				{
					return false;
				}
			}
			let mut attachment_ids = BTreeSet::new();
			for attachment in &favorite.attachments {
				if !attachment.id.is_empty()
					&& (!valid_id(&attachment.id) || !attachment_ids.insert(attachment.id.as_str()))
				{
					return false;
				}
				if !valid_label(&attachment.filename, 256) {
					return false;
				}
				if let Some(content_type) = &attachment.content_type
					&& !valid_label(content_type, 128)
				{
					return false;
				}
				if let Some(url) = &attachment.url
					&& !valid_url(url)
				{
					return false;
				}
			}
			for link in &favorite.links {
				// Stored links fail loading only when structurally unusable.
				// A link the host picker would reject (saved before the URL
				// contract tightened) stays removable in the panel; the
				// picker filters it out instead of failing wholesale.
				if !valid_label(&link.label, MAX_OPTION_BYTES) || !storable_link_url(&link.url) {
					return false;
				}
			}
		}
		true
	}
}

fn storable_link_url(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 2048
		&& !value
			.bytes()
			.any(|byte| byte <= b' ' || byte == b'\\' || byte == 127)
		&& (value.is_ascii() || !value.chars().any(|c| c.is_whitespace() || c.is_control()))
}

fn load(storage: Option<&str>) -> Result<Saved, &'static str> {
	let Some(raw) = storage.filter(|value| !value.is_empty()) else {
		return Ok(Saved::default());
	};
	if raw.len() > MAX_STORAGE_BYTES {
		return Err(CORRUPT);
	}
	let saved: Saved = serde_json::from_str(raw).map_err(|_| CORRUPT)?;
	saved.validate().then_some(saved).ok_or(CORRUPT)
}

fn handle(input: MessageActionInvocation) -> AppOutput {
	let action = input.invocation.invocation.action.clone();
	match action.as_str() {
		"activate" => activate(input),
		"toggle" | "toggle-menu" => toggle(input),
		"toggle-attachment" => {
			if input.selected_embed_ref.is_some() {
				toggle_embed(input)
			} else {
				toggle_attachment(input)
			}
		}
		"pick" => open_panel(input.invocation.invocation.storage.as_deref(), ""),
		"open-picker" | "open"
			if action == "open-picker"
				|| input.invocation.invocation.value("media-cursor").is_some() =>
		{
			let invocation = &input.invocation.invocation;
			let offset = invocation
				.value("media-cursor")
				.and_then(|cursor| cursor.parse().ok())
				.unwrap_or(0);
			match load(invocation.storage.as_deref()) {
				Ok(saved) => open_media_picker(&saved, offset),
				Err(message) => app(error(message)),
			}
		}
		"open" | "filter" | "send-selected" | "copy-selected" | "open-selected"
		| "remove-selected" => panel_action(action.as_str(), &input.invocation),
		_ => AppOutput::default(),
	}
}

fn activate(input: MessageActionInvocation) -> AppOutput {
	// On corrupt storage omit the marks entirely: the host keeps its previous
	// state instead of force-clearing stars for a store it cannot read.
	let saved = match load(input.invocation.invocation.storage.as_deref()) {
		Ok(saved) => saved,
		Err(_) => return AppOutput::default(),
	};
	mark_output(&saved)
}

// A bounded mark snapshot may omit an older favorite. Refresh the clicked
// message first without changing the saved order or silently removing it.
fn mark_output(saved: &Saved) -> AppOutput {
	let (attachments, embeds) = marks(saved);
	AppOutput {
		output: Output {
			attachment_marks: Some(attachments),
			embed_marks: Some(embeds),
			..Default::default()
		},
		..Default::default()
	}
}

fn toggle_embed(input: MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let mut saved = match load(invocation.storage.as_deref()) {
		Ok(saved) => saved,
		Err(message) => return app(error(message)),
	};
	let Some(reference) = input.selected_embed_ref.as_ref() else {
		return app(error(
			"This host did not provide the embed identity. Nothing was saved.",
		));
	};
	let stored = SavedEmbed {
		embed_index: reference.embed_index,
		slot: reference.slot,
		url: reference
			.url
			.as_deref()
			.filter(|url| valid_url(url))
			.map(str::to_owned),
	};

	if let Some(favorite_index) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) {
		if let Some(index) = saved.favorites[favorite_index]
			.embeds
			.iter()
			.position(|embed| embed.embed_index == stored.embed_index && embed.slot == stored.slot)
		{
			if invocation.value("marked") == Some("false") {
				saved.favorites[..=favorite_index].rotate_right(1);
				return mark_output(&saved);
			}
			saved.favorites[favorite_index].embeds.remove(index);
			if saved.favorites[favorite_index].is_empty() {
				saved.favorites.remove(favorite_index);
			}
			return save(saved, "", "", true);
		}
		if invocation.value("marked") == Some("true") {
			return mark_output(&saved);
		}
		if saved.favorites[favorite_index].embeds.len() >= MAX_EMBEDS {
			return app(panel(&saved, EMBEDS_LIMIT, ""));
		}
		saved.favorites[favorite_index].embeds.insert(0, stored);
		saved.favorites[..=favorite_index].rotate_right(1);
		return save(saved, "", "", false);
	}
	if invocation.value("marked") == Some("true") {
		return mark_output(&saved);
	}
	saved.favorites.insert(
		0,
		Favorite {
			channel_id: reference.channel_id.clone(),
			message_id: reference.message_id.clone(),
			attachments: Vec::new(),
			embeds: vec![stored],
			links: Vec::new(),
			attachments_truncated: false,
		},
	);
	save(saved, "", "", false)
}

fn toggle_attachment(input: MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let mut saved = match load(invocation.storage.as_deref()) {
		Ok(saved) => saved,
		Err(message) => return app(error(message)),
	};
	let Some(reference) = input.selected_attachment_ref.as_ref() else {
		return app(error(
			"This host did not provide the attachment identity. Nothing was saved.",
		));
	};
	let attachment = stored_attachment(&reference.attachment);
	if attachment.id.is_empty() {
		return app(error(
			"The attachment has no public ID. Scroll the message into view and try again.",
		));
	}

	if let Some(favorite_index) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) && let Some(attachment_index) = saved.favorites[favorite_index]
		.attachments
		.iter()
		.position(|stored| stored.id == attachment.id)
	{
		if invocation.value("marked") == Some("false") {
			saved.favorites[..=favorite_index].rotate_right(1);
			return mark_output(&saved);
		}
		saved.favorites[favorite_index]
			.attachments
			.remove(attachment_index);
		if saved.favorites[favorite_index].is_empty() {
			saved.favorites.remove(favorite_index);
		}
		return save(saved, "", "", true);
	}
	if invocation.value("marked") == Some("true") {
		return mark_output(&saved);
	}
	if let Some(favorite_index) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) {
		if saved.favorites[favorite_index].attachments.len() >= MAX_ATTACHMENTS {
			return app(panel(&saved, ATTACHMENTS_LIMIT, ""));
		}
		saved.favorites[favorite_index]
			.attachments
			.insert(0, attachment);
		saved.favorites[..=favorite_index].rotate_right(1);
	} else {
		saved.favorites.insert(
			0,
			Favorite {
				channel_id: reference.channel_id.clone(),
				message_id: reference.message_id.clone(),
				attachments: vec![attachment],
				embeds: Vec::new(),
				links: Vec::new(),
				attachments_truncated: false,
			},
		);
	}
	save(saved, "", "", false)
}

fn stored_attachment(snapshot: &AttachmentSnapshot) -> Attachment {
	let filename = clean_label(&snapshot.filename, 256);
	let content_type = snapshot
		.content_type
		.as_deref()
		.filter(|mime| attachment_kind(&filename, None) != attachment_kind(&filename, Some(mime)))
		.map(|mime| clean_label(mime, 128))
		.filter(|mime| !mime.trim().is_empty());
	Attachment {
		spoiler: Some(snapshot.spoiler),
		id: snapshot.id.clone(),
		filename: if filename.trim().is_empty() {
			"Attachment".into()
		} else {
			filename
		},
		size: snapshot.size,
		content_type,
		url: snapshot
			.url
			.as_deref()
			.filter(|url| valid_url(url))
			.map(str::to_owned),
	}
}

fn decimal_len(value: u16) -> usize {
	let mut len = 1;
	let mut rest = value;
	while rest >= 10 {
		rest /= 10;
		len += 1;
	}
	len
}

// Serialized mark sizes, padded past the exact field punctuation so budgets
// built on them stay conservative.
fn attachment_mark_bytes(channel_id: &str, message_id: &str, attachment_id: &str) -> usize {
	56 + channel_id.len() + message_id.len() + attachment_id.len()
}

fn embed_mark_bytes(channel_id: &str, message_id: &str, embed: &SavedEmbed) -> usize {
	62 + channel_id.len()
		+ message_id.len()
		+ decimal_len(embed.embed_index)
		+ embed.slot.as_str().len()
}

/// Newest-first marks bounded by the host's per-response count cap and by a
/// caller-supplied serialized-size budget. Hitting either bound drops the
/// oldest stars first; the saved items themselves stay in the store.
fn marks_within(saved: &Saved, budget: usize) -> (Vec<AttachmentMark>, Vec<EmbedMark>) {
	let mut attachments = Vec::new();
	let mut embeds = Vec::new();
	let mut used = 0usize;
	'outer: for favorite in &saved.favorites {
		for attachment in &favorite.attachments {
			if attachments.len() >= MAX_MARKS {
				break;
			}
			if !valid_id(&attachment.id) {
				continue;
			}
			let est =
				attachment_mark_bytes(&favorite.channel_id, &favorite.message_id, &attachment.id);
			if used + est > budget {
				break 'outer;
			}
			used += est;
			attachments.push(AttachmentMark {
				channel_id: favorite.channel_id.clone(),
				message_id: favorite.message_id.clone(),
				attachment_id: attachment.id.clone(),
			});
		}
		for embed in &favorite.embeds {
			if embeds.len() >= MAX_MARKS {
				break;
			}
			let est = embed_mark_bytes(&favorite.channel_id, &favorite.message_id, embed);
			if used + est > budget {
				break 'outer;
			}
			used += est;
			embeds.push(EmbedMark {
				channel_id: favorite.channel_id.clone(),
				message_id: favorite.message_id.clone(),
				embed_index: embed.embed_index,
				slot: embed.slot,
			});
		}
	}
	(attachments, embeds)
}

fn marks(saved: &Saved) -> (Vec<AttachmentMark>, Vec<EmbedMark>) {
	marks_within(saved, MAX_IO_BYTES)
}

fn open_media_picker(saved: &Saved, offset: usize) -> AppOutput {
	// `truncated` counts only picker-eligible items: URL-bearing and
	// passing the host's URL contract, the same set `picker_items` enumerates.
	let eligible: usize = saved
		.favorites
		.iter()
		.map(|favorite| {
			favorite
				.attachments
				.iter()
				.filter(|attachment| attachment.url.as_deref().is_some_and(valid_url))
				.count()
				+ favorite
					.embeds
					.iter()
					.filter(|embed| embed.url.as_deref().is_some_and(valid_url))
					.count()
				+ favorite
					.links
					.iter()
					.filter(|link| valid_url(&link.url))
					.count()
		})
		.sum();
	let items = picker_items(saved, offset);
	let next_offset = offset + items.len();
	// The cursor is the eligible-item offset of the next page; the host only
	// ever hands it back through `open`.
	let next_cursor = (eligible > next_offset).then(|| next_offset.to_string());
	// Always declared, even on the last page: that response still arrives
	// through the panel load-more action, and only `next_cursor` gates
	// whether the host may ask for another page.
	let load_more_action = Some("open".to_string());
	AppOutput {
		output: Output {
			media_picker: Some(MediaPicker {
				truncated: next_cursor.is_some(),
				items,
				send_action: "send-selected".into(),
				copy_action: "copy-selected".into(),
				open_action: Some("open-selected".into()),
				remove_action: Some("remove-selected".into()),
				load_more_action,
				next_cursor,
			}),
			..Default::default()
		},
		..Default::default()
	}
}

fn open_panel(storage: Option<&str>, filter: &str) -> AppOutput {
	match load(storage) {
		Ok(saved) => app(panel(&saved, "", filter)),
		Err(message) => app(error(message)),
	}
}

fn toggle(input: MessageActionInvocation) -> AppOutput {
	let invocation = &input.invocation.invocation;
	let mut saved = match load(invocation.storage.as_deref()) {
		Ok(saved) => saved,
		Err(message) => return app(error(message)),
	};
	let Some(reference) = input.selected_message_ref.as_ref() else {
		return app(error(
			"This host did not provide the message identity. Nothing was saved.",
		));
	};

	if let Some(position) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) {
		saved.favorites.remove(position);
		return save(
			saved,
			"Removed this message's media from favorites.",
			"",
			true,
		);
	}
	let message = message_details(&input, reference);
	let attachments = message.map(attachments_from).unwrap_or_default();
	let attachment_urls: BTreeSet<&str> = attachments
		.iter()
		.filter_map(|attachment| attachment.url.as_deref())
		.collect();
	let links = media_links(
		invocation.selected_message.as_deref().unwrap_or_default(),
		&attachment_urls,
	);
	if attachments.is_empty() && links.is_empty() {
		let notice = if message.is_some() {
			"This message has no attachments or media links to save."
		} else {
			"Attachment details are not loaded. Scroll the conversation to this message and try again."
		};
		return app(panel(&saved, notice, ""));
	}
	let attachments_truncated = message.is_some_and(|message| {
		message.attachments_truncated || message.attachments.len() > MAX_ATTACHMENTS
	});
	let count = attachments.len() + links.len();
	saved.favorites.insert(
		0,
		Favorite {
			channel_id: reference.channel_id.clone(),
			message_id: reference.message_id.clone(),
			attachments,
			embeds: Vec::new(),
			links,
			attachments_truncated,
		},
	);
	let notice = format!(
		"Saved {count} media item{}. Open saved media from the message menu or plugin settings.",
		if count == 1 { "" } else { "s" }
	);
	save(saved, &notice, "", false)
}

fn attachments_from(message: &MessageDetailSnapshot) -> Vec<Attachment> {
	message
		.attachments
		.iter()
		.take(MAX_ATTACHMENTS)
		.map(stored_attachment)
		.collect()
}

fn message_details<'a>(
	input: &'a MessageActionInvocation,
	reference: &SelectedMessageRef,
) -> Option<&'a MessageDetailSnapshot> {
	let details = input.invocation.app.as_ref()?.message_details.as_ref()?;
	if details.channel_id != reference.channel_id {
		return None;
	}
	details
		.items
		.iter()
		.find(|message| message.id == reference.message_id)
}

/// Finds bounded HTTPS media links in the selected message text. A GIF sent from the
/// native picker is usually a provider link in the text, not an attachment.
fn media_links(text: &str, excluded: &BTreeSet<&str>) -> Vec<Link> {
	let mut links: Vec<Link> = Vec::new();
	let mut rest = text;
	while let Some(start) = rest.find("https://") {
		let candidate = &rest[start..];
		let mut depth = 0;
		let end = candidate
			.find(|character: char| {
				match character {
					'(' => depth += 1,
					')' if depth == 0 => return true,
					')' => depth -= 1,
					_ => {}
				}
				character.is_whitespace() || matches!(character, '<' | '>' | '"' | '\'' | ']' | '|')
			})
			.unwrap_or(candidate.len());
		let url = candidate[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
		if !excluded.contains(url)
			&& valid_url(url)
			&& media_link(url)
			&& !links.iter().any(|link| link.url == url)
		{
			links.push(Link {
				label: link_label(url),
				url: url.into(),
			});
			if links.len() == MAX_LINKS {
				break;
			}
		}
		rest = &candidate[end..];
	}
	links
}

fn host_matches(url: &str, domains: &[&str]) -> bool {
	let host = url
		.trim_start_matches("https://")
		.split(['/', '?', '#'])
		.next()
		.unwrap_or_default()
		.trim_end_matches(":443")
		.to_ascii_lowercase();
	domains.iter().any(|known| {
		host == *known
			|| host
				.strip_suffix(known)
				.is_some_and(|prefix| prefix.ends_with('.'))
	})
}

fn provider(url: &str) -> bool {
	host_matches(url, &["tenor.com", "giphy.com", "klipy.com"])
}

fn media_link(url: &str) -> bool {
	link_kind(url) != MediaPickerKind::File
		|| host_matches(
			url,
			&[
				"cdn.discordapp.com",
				"media.discordapp.net",
				"images-ext-1.discordapp.net",
				"images-ext-2.discordapp.net",
			],
		)
}

fn link_label(url: &str) -> String {
	let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
	let host = rest.split(['/', '?', '#']).next().unwrap_or("link");
	let file = rest
		.split('?')
		.next()
		.unwrap_or(rest)
		.rsplit('/')
		.next()
		.unwrap_or_default();
	let file = if file.is_empty() || file == host {
		"link"
	} else {
		file
	};
	let label = clean_label(&format!("{host}/{file}"), MAX_OPTION_BYTES);
	if label.is_empty() {
		"link".into()
	} else {
		label
	}
}

fn panel_action(action: &str, input: &AppInvocation) -> AppOutput {
	let mut saved = match load(input.invocation.storage.as_deref()) {
		Ok(saved) => saved,
		Err(message) => return app(error(message)),
	};
	let filter = input.invocation.value("filter-text").unwrap_or_default();
	match action {
		"open" | "filter" => app(panel(&saved, "", filter)),
		"send-selected" => {
			let Some(selected) = resolve_selected(&saved, &input.invocation) else {
				return app(panel(&saved, "No saved media is selected.", filter));
			};
			let Some(url) = selected.url.filter(|url| valid_url(url)) else {
				return app(panel(
					&saved,
					"This saved item has no usable link. Open the original message instead.",
					filter,
				));
			};
			let Some(channel_id) = current_channel(input) else {
				return app(panel(
					&saved,
					"Open a conversation before sending a saved link.",
					filter,
				));
			};
			if url.chars().count() > MAX_SEND_CHARS {
				return app(panel(
					&saved,
					"This link is too long to send as a message.",
					filter,
				));
			}
			AppOutput {
				output: panel(
					&saved,
					"Review the link and destination, then Apply to send it.",
					filter,
				),
				effects: vec![HostEffect::AppAction {
					action: AppAction::SendMessage {
						channel_id,
						content: url.into(),
					},
				}],
			}
		}
		"copy-selected" => {
			let Some(selected) = resolve_selected(&saved, &input.invocation) else {
				return app(panel(&saved, "No saved media is selected.", filter));
			};
			let Some(url) = selected.url.filter(|url| valid_url(url)) else {
				return app(panel(
					&saved,
					"This saved item has no usable link. Open the original message instead.",
					filter,
				));
			};
			AppOutput {
				output: panel(
					&saved,
					"The selected link replaces the clipboard after Apply.",
					filter,
				),
				effects: vec![HostEffect::CopyText { text: url.into() }],
			}
		}
		"open-selected" => {
			let Some(selected) = resolve_selected(&saved, &input.invocation) else {
				return app(panel(&saved, "No saved media is selected.", filter));
			};
			AppOutput {
				output: panel(&saved, "The original message opens after Apply.", filter),
				effects: vec![HostEffect::JumpToMessage {
					channel_id: selected.favorite.channel_id.clone(),
					message_id: selected.favorite.message_id.clone(),
				}],
			}
		}
		"remove-selected" => {
			let Some(selected) = resolve_selected(&saved, &input.invocation) else {
				return app(panel(&saved, "No saved media is selected.", filter));
			};
			let favorite_index = selected.favorite_index;
			let media_index = selected.media_index;

			match selected.kind {
				SelectedKind::Attachment => {
					saved.favorites[favorite_index]
						.attachments
						.remove(media_index);
				}
				SelectedKind::Embed => {
					saved.favorites[favorite_index].embeds.remove(media_index);
				}
				SelectedKind::Link => {
					saved.favorites[favorite_index].links.remove(media_index);
				}
			}
			if saved.favorites[favorite_index].is_empty() {
				saved.favorites.remove(favorite_index);
			}
			save(saved, "Removed the selected media item.", filter, true)
		}
		_ => AppOutput::default(),
	}
}

struct Selected<'a> {
	favorite_index: usize,
	media_index: usize,
	kind: SelectedKind,
	favorite: &'a Favorite,
	url: Option<&'a str>,
	label: String,
	content_type: Option<&'a str>,
	size: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SelectedKind {
	Attachment,
	Embed,
	Link,
}

fn current_channel(input: &AppInvocation) -> Option<String> {
	input
		.app
		.as_ref()?
		.context
		.as_ref()?
		.channel
		.as_ref()
		.map(|channel| channel.id.clone())
}

// The SDK already bounds serialized responses. Encode the store once and
// avoid serializing the entire result twice inside the Wasm instruction budget.
fn save(next: Saved, notice: &str, filter: &str, removing: bool) -> AppOutput {
	let Ok(encoded) = serde_json::to_string(&next) else {
		return app(error(CORRUPT));
	};
	if encoded.len() > MAX_STORAGE_BYTES {
		return app(error(STORAGE_LIMIT));
	}
	// The write response echoes the whole store plus marks (and maybe a
	// panel), all inside the host's serialized-size cap. Escape growth is
	// paid by every `"` and `\` in the encoded store; marks then get what
	// room remains, dropping oldest stars instead of failing the save.
	let escaped = encoded.len()
		+ encoded
			.bytes()
			.filter(|byte| matches!(byte, b'"' | b'\\'))
			.count();
	// Reserve 32 KiB for the next invocation's app snapshot, message or
	// composer, and host data. Larger legacy stores can still shrink.
	if !removing && escaped > MAX_ESCAPED_STORAGE {
		return app(error(STORAGE_LIMIT));
	}
	let mut output = if notice.is_empty() {
		Output::default()
	} else {
		panel(&next, notice, filter)
	};
	// A flat panel reservation needlessly hid older stars after removals.
	// Charge the actual escaped panel, leaving room for the response envelope.
	let Ok(panel_bytes) = serde_json::to_vec(&output.panel) else {
		return app(error(CORRUPT));
	};
	let Some(mark_budget) = MAX_IO_BYTES.checked_sub(escaped + panel_bytes.len() + 1024) else {
		return app(error(STORAGE_LIMIT));
	};
	let (attachments, embeds) = marks_within(&next, mark_budget);
	output.storage = Some(encoded);
	output.attachment_marks = Some(attachments);
	output.embed_marks = Some(embeds);
	app(output)
}

fn panel(saved: &Saved, notice: &str, filter: &str) -> Output {
	let mut elements = vec![
		Element::Heading {
			text: "Media Favorites".into(),
		},
		Element::Text {
			text: "Links can expire. Export a private JSON backup before disabling the plugin or signing out. Both clear your favorites.".into(),
		},
	];
	if !notice.is_empty() {
		elements.push(Element::Text {
			text: notice.into(),
		});
	}
	let total = saved.count();
	if total == 0 {
		elements.push(Element::Text {
			text: "No saved media yet. Click a media star on an attachment or embed, or right-click a message and choose Favorite message media.".into(),
		});
	} else {
		elements.push(Element::Text {
			text: format!(
				"{total} saved item{} in {} message{}.",
				if total == 1 { "" } else { "s" },
				saved.favorites.len(),
				if saved.favorites.len() == 1 { "" } else { "s" }
			),
		});
		elements.push(Element::TextInput {
			id: "filter-text".into(),
			label: "Filter saved media".into(),
			value: filter.into(),
		});
		elements.push(button("filter", "Apply filter"));
		let options = media_options(saved, filter);
		if options.is_empty() {
			elements.push(Element::Text {
				text: "No saved media matches this filter.".into(),
			});
		} else {
			elements.push(Element::Select {
				id: "media".into(),
				label: "Saved media".into(),
				value: options.first().cloned().unwrap_or_default(),
				options,
			});
			elements.push(Element::Row {
				children: vec![
					button("send-selected", "Send link"),
					button("copy-selected", "Copy link"),
				],
			});
			elements.push(Element::Row {
				children: vec![
					button("open-selected", "Open message"),
					button("remove-selected", "Remove"),
				],
			});
		}
		if saved
			.favorites
			.iter()
			.any(|favorite| favorite.attachments_truncated)
		{
			elements.push(Element::Text {
				text: "Some attachments were unavailable or exceeded the message limit. Star them individually."
					.into(),
			});
		}
		if total > MAX_PANEL_ITEMS {
			elements.push(Element::Text {
				text: format!(
					"Showing up to {MAX_PANEL_ITEMS} matches. Filter by name, type or message ID to find older items."
				),
			});
		}
	}
	Output {
		panel: elements,
		..Default::default()
	}
}

fn media_options(saved: &Saved, filter: &str) -> Vec<String> {
	let filter = filter.trim().to_lowercase();
	media(saved)
		.filter(|item| {
			filter.is_empty()
				|| format!(
					"{} {} {} {} {:?}",
					item.label,
					item.content_type.unwrap_or(""),
					item.url.unwrap_or(""),
					item.favorite.message_id,
					item.media_kind()
				)
				.to_lowercase()
				.contains(&filter)
		})
		.take(MAX_PANEL_ITEMS)
		.map(|item| item.option())
		.collect()
}

// A pending action can outlive a filter edit or a second star click. The
// select control only returns its displayed text, so keep the identity suffix
// outside the truncated label. Reject stale or ambiguous targets.
impl<'a> Selected<'a> {
	fn media_kind(&self) -> MediaPickerKind {
		match self.kind {
			SelectedKind::Attachment => attachment_kind(&self.label, self.content_type),
			SelectedKind::Embed => embed_kind(self.favorite.embeds[self.media_index].slot),
			SelectedKind::Link => link_kind(self.url.unwrap_or_default()),
		}
	}

	fn attachment(
		favorite: &'a Favorite,
		favorite_index: usize,
		media_index: usize,
		attachment: &'a Attachment,
	) -> Self {
		Selected {
			favorite_index,
			media_index,
			kind: SelectedKind::Attachment,
			favorite,
			url: attachment.url.as_deref(),
			label: attachment.filename.clone(),
			content_type: attachment.content_type.as_deref(),
			size: Some(attachment.size),
		}
	}

	fn embed(
		favorite: &'a Favorite,
		favorite_index: usize,
		media_index: usize,
		embed: &'a SavedEmbed,
	) -> Self {
		Selected {
			favorite_index,
			media_index,
			kind: SelectedKind::Embed,
			favorite,
			url: embed.url.as_deref(),
			label: embed_label(embed),
			content_type: None,
			size: None,
		}
	}

	fn link(
		favorite: &'a Favorite,
		favorite_index: usize,
		media_index: usize,
		link: &'a Link,
	) -> Self {
		Selected {
			favorite_index,
			media_index,
			kind: SelectedKind::Link,
			favorite,
			url: Some(&link.url),
			label: link.label.clone(),
			content_type: None,
			size: None,
		}
	}

	fn id(&self) -> String {
		let (attachment, embed) = match self.kind {
			SelectedKind::Attachment => (Some(&self.favorite.attachments[self.media_index]), None),
			SelectedKind::Embed => (None, Some(&self.favorite.embeds[self.media_index])),
			SelectedKind::Link => (None, None),
		};
		selected_id(
			&self.favorite.channel_id,
			&self.favorite.message_id,
			self.kind,
			self.url,
			attachment,
			embed,
		)
	}

	fn option(&self) -> String {
		let mut label = self.label.clone();
		if let Some(size) = self.size {
			label.push_str(&format!(" · {}", human_size(size)));
		}
		if self.url.is_none() {
			label.push_str(" · no link");
		}
		let suffix = format!(" · #{}", &self.id()[..10]);
		format!(
			"{}{suffix}",
			truncate_utf8(&label, MAX_OPTION_BYTES - suffix.len())
		)
	}
}

fn selected_id(
	channel_id: &str,
	message_id: &str,
	kind: SelectedKind,
	url: Option<&str>,
	attachment: Option<&Attachment>,
	embed: Option<&SavedEmbed>,
) -> String {
	let mut hash = DefaultHasher::new();
	channel_id.hash(&mut hash);
	message_id.hash(&mut hash);
	kind.hash(&mut hash);
	url.hash(&mut hash);
	match (attachment, embed) {
		(Some(attachment), _) => {
			attachment.id.hash(&mut hash);
			attachment.filename.hash(&mut hash);
		}
		(_, Some(embed)) => {
			embed.embed_index.hash(&mut hash);
			embed.slot.as_str().hash(&mut hash);
		}
		_ => {}
	}
	format!("{:016x}", hash.finish())
}

fn media(saved: &Saved) -> impl Iterator<Item = Selected<'_>> {
	saved
		.favorites
		.iter()
		.enumerate()
		.flat_map(|(favorite_index, favorite)| {
			let attachments =
				favorite
					.attachments
					.iter()
					.enumerate()
					.map(move |(media_index, a)| {
						Selected::attachment(favorite, favorite_index, media_index, a)
					});
			let embeds = favorite
				.embeds
				.iter()
				.enumerate()
				.map(move |(media_index, e)| {
					Selected::embed(favorite, favorite_index, media_index, e)
				});
			let links = favorite
				.links
				.iter()
				.enumerate()
				.map(move |(media_index, l)| {
					Selected::link(favorite, favorite_index, media_index, l)
				});
			attachments.chain(embeds).chain(links)
		})
}

fn picker_items(saved: &Saved, offset: usize) -> Vec<MediaPickerItem> {
	let mut items = Vec::new();
	// The picker response shares the host's serialized-size cap, and image
	// previews repeat the URL, so stop on estimated size as well as count.
	// `offset` counts picker-eligible (URL-bearing) items, matching the
	// cursor arithmetic in `open_media_picker`.
	let budget = MAX_IO_BYTES - 1024;
	let mut used = 0usize;
	let mut seen = 0usize;
	for item in media(saved) {
		if items.len() >= MAX_PICKER_ITEMS {
			break;
		}
		// Skip stored URLs the host picker would reject wholesale (legacy
		// links are still removable from the saved-media panel).
		let Some(url) = item.url.filter(|url| valid_url(url)) else {
			continue;
		};
		if seen < offset {
			seen += 1;
			continue;
		}
		seen += 1;
		let kind = item.media_kind();
		// Text links lack reliable spoiler metadata, including in older stores.
		let concealed = match item.kind {
			SelectedKind::Link => true,
			SelectedKind::Attachment => {
				item.favorite.attachments[item.media_index].spoiler != Some(false)
			}
			SelectedKind::Embed => false,
		};
		let label = truncate_utf8(&item.label, MAX_OPTION_BYTES);
		let label = if label.trim().is_empty() {
			"Attachment".to_owned()
		} else {
			label.to_owned()
		};
		let subtitle = picker_subtitle(item.content_type, item.size, &item.favorite.message_id);
		let preview = (!concealed && kind == MediaPickerKind::Image).then(|| url.to_owned());
		let est = 160
			+ url.len()
			+ preview.as_ref().map_or(0, String::len)
			+ 2 * label.len()
			+ 2 * subtitle.len();
		if !items.is_empty() && used + est > budget {
			break;
		}
		used += est;
		items.push(MediaPickerItem {
			id: item.id(),
			value: url.to_owned(),
			label,
			subtitle,
			kind,
			preview,
		});
	}
	items
}

fn resolve_selected<'a>(saved: &'a Saved, input: &Invocation) -> Option<Selected<'a>> {
	let value = input.value("media")?;
	let panel_id = value.rsplit_once(" · #").map(|(_, id)| id);
	// Scan ids only; building a Selected clones labels, which a miss would
	// pay for every item in the store. Ambiguous targets are rejected as
	// soon as a second id matches.
	let matches = |id: String| match panel_id {
		Some(prefix) => id.starts_with(prefix),
		None => id == value,
	};
	let mut found: Option<Selected<'a>> = None;
	for (favorite_index, favorite) in saved.favorites.iter().enumerate() {
		for (media_index, attachment) in favorite.attachments.iter().enumerate() {
			let id = selected_id(
				&favorite.channel_id,
				&favorite.message_id,
				SelectedKind::Attachment,
				attachment.url.as_deref(),
				Some(attachment),
				None,
			);
			if matches(id) {
				if found.is_some() {
					return None;
				}
				found = Some(Selected::attachment(
					favorite,
					favorite_index,
					media_index,
					attachment,
				));
			}
		}
		for (media_index, embed) in favorite.embeds.iter().enumerate() {
			let id = selected_id(
				&favorite.channel_id,
				&favorite.message_id,
				SelectedKind::Embed,
				embed.url.as_deref(),
				None,
				Some(embed),
			);
			if matches(id) {
				if found.is_some() {
					return None;
				}
				found = Some(Selected::embed(
					favorite,
					favorite_index,
					media_index,
					embed,
				));
			}
		}
		for (media_index, link) in favorite.links.iter().enumerate() {
			let id = selected_id(
				&favorite.channel_id,
				&favorite.message_id,
				SelectedKind::Link,
				Some(&link.url),
				None,
				None,
			);
			if matches(id) {
				if found.is_some() {
					return None;
				}
				found = Some(Selected::link(favorite, favorite_index, media_index, link));
			}
		}
	}
	let item = found?;
	if panel_id.is_none() {
		(item.url.is_some()).then_some(item)
	} else {
		(item.option() == value).then_some(item)
	}
}

fn embed_label(embed: &SavedEmbed) -> String {
	let slot = match embed.slot {
		EmbedMediaSlot::Image => "Embed image",
		EmbedMediaSlot::Thumbnail => "Embed thumbnail",
		EmbedMediaSlot::Video => "Embed video",
	};
	embed
		.url
		.as_deref()
		.map(link_label)
		.filter(|label| !label.trim().is_empty())
		.unwrap_or_else(|| slot.into())
}

fn embed_kind(slot: EmbedMediaSlot) -> MediaPickerKind {
	match slot {
		EmbedMediaSlot::Image | EmbedMediaSlot::Thumbnail => MediaPickerKind::Image,
		EmbedMediaSlot::Video => MediaPickerKind::Video,
	}
}

fn picker_subtitle(content_type: Option<&str>, size: Option<u64>, message_id: &str) -> String {
	let mut parts = Vec::new();
	if let Some(content_type) = content_type {
		parts.push(content_type.to_owned());
	}
	if let Some(size) = size {
		parts.push(human_size(size));
	}
	parts.push(format!("message {message_id}"));
	clean_label(&parts.join(" · "), MAX_OPTION_BYTES)
}

fn attachment_kind(filename: &str, content_type: Option<&str>) -> MediaPickerKind {
	let mime = content_type
		.unwrap_or_default()
		.split(';')
		.next()
		.unwrap_or_default()
		.trim()
		.to_ascii_lowercase();
	let extension = filename
		.rsplit_once('.')
		.map(|(_, extension)| extension.to_ascii_lowercase())
		.unwrap_or_default();
	if mime.starts_with("image/")
		|| ["png", "jpg", "jpeg", "gif", "webp", "avif"].contains(&extension.as_str())
	{
		MediaPickerKind::Image
	} else if mime.starts_with("video/")
		|| ["mp4", "webm", "mov", "mkv", "avi", "m4v"].contains(&extension.as_str())
	{
		MediaPickerKind::Video
	} else if mime.starts_with("audio/")
		|| ["mp3", "wav", "ogg", "opus", "m4a", "aac", "flac"].contains(&extension.as_str())
	{
		MediaPickerKind::Audio
	} else {
		MediaPickerKind::File
	}
}

fn link_kind(url: &str) -> MediaPickerKind {
	let path = url.split(['?', '#']).next().unwrap_or(url);
	let kind = attachment_kind(path, None);
	if kind == MediaPickerKind::File && provider(url) {
		MediaPickerKind::Image
	} else {
		kind
	}
}

fn human_size(bytes: u64) -> String {
	const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
	let mut value = bytes;
	let mut unit = 0;
	while value >= 1024 && unit + 1 < UNITS.len() {
		value /= 1024;
		unit += 1;
	}
	format!("{value} {}", UNITS[unit])
}

fn button(id: &str, label: &str) -> Element {
	Element::Button {
		id: id.into(),
		label: label.into(),
	}
}

fn error(message: &str) -> Output {
	Output {
		panel: vec![
			Element::Heading {
				text: "Media Favorites".into(),
			},
			Element::Text {
				text: message.into(),
			},
		],
		..Default::default()
	}
}

fn app(output: Output) -> AppOutput {
	AppOutput {
		output,
		..Default::default()
	}
}

serein_extension_sdk::export!(handle);

#[cfg(test)]
mod tests {
	use super::*;
	use serein_extension_sdk::dispatch_typed;

	fn run(input: serde_json::Value) -> AppOutput {
		let bytes = dispatch_typed(&serde_json::to_vec(&input).unwrap(), handle).unwrap();
		serde_json::from_slice(&bytes).unwrap()
	}

	fn toggle_input(
		storage: Option<&str>,
		attachments: serde_json::Value,
		selected_message: &str,
	) -> serde_json::Value {
		serde_json::json!({
			"action": "toggle",
			"selected_message": selected_message,
			"selected_message_ref": {
				"channel_id": "10", "message_id": "20", "author_id": "30", "guild_id": "40"
			},
			"storage": storage,
			"app": {
				"message_details": {
					"channel_id": "10",
					"items": [{
						"id": "20",
						"kind": 0,
						"mention_ids": [],
						"mentions_truncated": false,
						"mention_everyone": false,
						"attachments": attachments,
						"attachments_truncated": false,
						"reactions_truncated": false
					}],
					"truncated": false
				}
			}
		})
	}

	fn attachments() -> serde_json::Value {
		serde_json::json!([
			{
				"id": "1", "filename": "shot.png", "size": 2048,
				"content_type": "image/png", "spoiler": false,
				"url": "https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1"
			},
			{
				"id": "2", "filename": "clip.mp4", "size": 4096,
				"content_type": "video/mp4", "spoiler": false,
				"url": "https://cdn.discordapp.com/attachments/1/2/clip.mp4?ex=1"
			}
		])
	}

	fn selected_option(output: &AppOutput) -> String {
		output
			.output
			.panel
			.iter()
			.find_map(|element| match element {
				Element::Select { value, .. } => Some(value.clone()),
				_ => None,
			})
			.unwrap()
	}

	fn stored(output: &AppOutput) -> Saved {
		serde_json::from_str(output.output.storage.as_deref().unwrap()).unwrap()
	}

	#[test]
	fn toggle_saves_attachment_urls_and_media_links_that_survive_a_reload() {
		let saved = run(toggle_input(
			None,
			attachments(),
			"Look https://tenor.com/view/cat-123 and https://example.com/article",
		));
		assert!(saved.effects.is_empty());
		assert!(saved.output.panel.iter().any(|element| matches!(
			element,
			Element::Text { text } if text.contains("Saved 3 media items")
		)));
		let store = stored(&saved);
		assert_eq!(store.favorites.len(), 1);
		assert_eq!(store.favorites[0].attachments.len(), 2);
		assert_eq!(store.favorites[0].links.len(), 1);
		assert_eq!(
			store.favorites[0].links[0].url,
			"https://tenor.com/view/cat-123"
		);
		assert_eq!(
			store.favorites[0].attachments[0].url.as_deref(),
			Some("https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1")
		);

		let opened = run(serde_json::json!({
			"action": "open",
			"storage": saved.output.storage
		}));
		let options = opened
			.output
			.panel
			.iter()
			.find_map(|element| match element {
				Element::Select { options, .. } => Some(options.clone()),
				_ => None,
			})
			.unwrap();
		assert_eq!(options.len(), 3);
	}

	#[test]
	fn toggling_the_same_message_removes_it_again() {
		let saved = run(toggle_input(None, attachments(), ""));
		let storage = saved.output.storage.unwrap();
		let removed = run(toggle_input(Some(&storage), serde_json::json!([]), ""));
		assert!(stored(&removed).favorites.is_empty());
		assert!(removed.output.panel.iter().any(|element| matches!(
			element,
			Element::Text { text } if text.contains("Removed this message")
		)));
	}

	#[test]
	fn link_only_gif_messages_are_saved() {
		let output = run(toggle_input(
			None,
			serde_json::json!([]),
			"https://tenor.com/view/cat-123",
		));
		let store = stored(&output);
		assert_eq!(store.favorites.len(), 1);
		assert!(store.favorites[0].attachments.is_empty());
		assert_eq!(
			store.favorites[0].links[0].url,
			"https://tenor.com/view/cat-123"
		);
	}

	#[test]
	fn messages_without_media_or_media_links_are_not_saved() {
		let output = run(toggle_input(
			None,
			serde_json::json!([]),
			"Read https://example.com/article",
		));
		assert!(output.output.storage.is_none());
		assert!(output.output.panel.iter().any(|element| matches!(
			element,
			Element::Text { text } if text.contains("no attachments or media links")
		)));
	}

	#[test]
	fn corrupt_oversized_or_unsafe_storage_is_preserved() {
		for storage in [
			"{invalid".to_owned(),
			r#"{"version":2}"#.to_owned(),
			"x".repeat(MAX_STORAGE_BYTES + 1),
			serde_json::json!({
				"favorites": [{
					"channel_id": "10",
					"message_id": "20",
					"attachments": [{
						"filename": "file.bin", "size": 1,
						"url": "http://example.org/file.bin"
					}]
				}]
			})
			.to_string(),
			serde_json::json!({
				"favorites": [{
					"channel_id": "10",
					"message_id": "20",
					"attachments": [{
						"filename": "file.bin", "size": 1,
						"url": "https://"
					}]
				}]
			})
			.to_string(),
		] {
			let output = run(toggle_input(Some(&storage), attachments(), ""));
			assert!(output.output.storage.is_none(), "{storage}");
			assert!(output.output.panel.iter().any(|element| matches!(
				element,
				Element::Text { text } if text.contains("invalid or too large")
			)));
		}
	}

	#[test]
	fn stores_grow_past_older_preview_caps_and_marks_stay_bounded() {
		// 100 saved links already exceed the old preview's item and message
		// caps; adding another message must still succeed.
		let row = |id: usize| {
			serde_json::json!({
				"channel_id":"10","message_id":id.to_string(),"attachments":[],
				"links":[{"label":"clip","url":"https://example.org/a.gif"}]
			})
		};
		let storage =
			serde_json::json!({"favorites":(100..200).map(row).collect::<Vec<_>>()}).to_string();
		let added = stored(&run(toggle_input(Some(&storage), attachments(), "")));
		assert_eq!(added.favorites.len(), 101);

		// A legacy store may fit on disk but leave too little room for the
		// next request after JSON escaping. Reject growth, still allow removal.
		let rows = (1..=400)
			.map(|id| {
				serde_json::json!({
					"c":"10", "m":id.to_string(), "a":[{"i":"1","f":"\"".repeat(128),"z":1}]
				})
			})
			.collect::<Vec<_>>();
		let escaped = serde_json::json!({"f":rows}).to_string();
		let mut grow = toggle_input(Some(&escaped), attachments(), "");
		grow["selected_message_ref"]["message_id"] = "500".into();
		grow["app"]["message_details"]["items"][0]["id"] = "500".into();
		assert!(run(grow).output.storage.is_none());
		let shrunk = run(toggle_input(Some(&escaped), attachments(), ""));
		assert_eq!(stored(&shrunk).count(), 399);

		// A panel response can still fit all remaining stars near the storage limit.
		let rows = (1u64..=500)
			.map(|id| {
				serde_json::json!({
					"c":"1111111111111111111", "m":(1000000000000000000u64 + id).to_string(),
					"a":[{"i":"2222222222222222222","f":"a.png","z":1,"s":false,
						"u":format!("https://cdn.discordapp.com/attachments/1/2/a.png?ex={}", "a".repeat(200))}]
				})
			})
			.collect::<Vec<_>>();
		let mut full = load(Some(&serde_json::json!({"f":rows}).to_string())).unwrap();
		full.favorites.remove(0);
		let reduced = save(full, "Removed", "", true);
		assert!(serde_json::to_vec(&reduced).unwrap().len() <= MAX_IO_BYTES);
		assert_eq!(reduced.output.attachment_marks.unwrap().len(), 499);

		// Stars are newest-first and stop at the host's count and size
		// bounds instead of failing the whole response.
		let saved = Saved {
			favorites: (1..=1001)
				.map(|id| Favorite {
					channel_id: "10".into(),
					message_id: id.to_string(),
					attachments: vec![Attachment {
						spoiler: None,
						id: "1".into(),
						filename: "a".into(),
						size: 1,
						content_type: None,
						url: None,
					}],
					embeds: Vec::new(),
					links: Vec::new(),
					attachments_truncated: false,
				})
				.collect(),
		};
		let (attachments, embeds) = marks_within(&saved, MAX_IO_BYTES);
		assert_eq!(attachments.len(), MAX_MARKS);
		assert_eq!(attachments[0].message_id, "1");
		assert!(embeds.is_empty());
		let (attachments, _) = marks_within(&saved, 120);
		assert!(!attachments.is_empty() && attachments.len() < MAX_MARKS);
		assert_eq!(attachments[0].message_id, "1");
	}

	#[test]
	fn picker_pages_by_cursor_and_storage_migrates_to_compact_keys() {
		let row = |id: usize| {
			serde_json::json!({
				"channel_id":"10","message_id":id.to_string(),"attachments":[],
				"links":[{"label":"clip","url":format!("https://example.org/{id}.gif")}]
			})
		};
		let storage =
			serde_json::json!({"favorites":(100..305).map(row).collect::<Vec<_>>()}).to_string();
		let first = run(serde_json::json!({
			"action": "open-picker", "storage": storage.clone()
		}));
		let picker = first.output.media_picker.unwrap();
		assert_eq!(picker.items.len(), 200);
		assert!(picker.truncated);
		assert_eq!(picker.next_cursor.as_deref(), Some("200"));
		assert_eq!(picker.load_more_action.as_deref(), Some("open"));

		let settings = run(serde_json::json!({"action":"open","storage":storage}));
		assert!(!settings.output.panel.is_empty());
		assert!(settings.output.media_picker.is_none());
		let second = run(serde_json::json!({
			"action": "open", "storage": storage,
			"values": {"media-cursor": "200"}
		}));
		let page = second.output.media_picker.unwrap();
		assert_eq!(page.items.len(), 5);
		assert!(!page.truncated);
		assert!(page.next_cursor.is_none());
		assert_eq!(page.load_more_action.as_deref(), Some("open"));
		assert!(
			page.items
				.iter()
				.all(|item| !picker.items.iter().any(|first| first.id == item.id))
		);

		// Legacy long-key storage is read and rewritten with compact keys,
		// without the per-item MIME type.
		let legacy = "{\"favorites\":[{\"channel_id\":\"10\",\"message_id\":\"7\",\"attachments\":[],\"links\":[{\"label\":\"old\",\"url\":\"https://example.org/old.gif\"}]}]}";
		let migrated = run(toggle_input(Some(legacy), attachments(), ""));
		assert_eq!(stored(&migrated).favorites.len(), 2);
		let raw = migrated.output.storage.unwrap();
		assert!(raw.contains("\"f\":["), "{raw}");
		assert!(raw.contains("\"c\":\"10\""));
		assert!(!raw.contains("favorites"));
		assert!(!raw.contains("content_type"));
	}

	#[test]
	fn picker_omits_links_the_host_would_reject_but_panel_keeps_them() {
		// Saved before the URL contract rejected numeric-host lookalikes:
		// the store still loads and the link stays removable, but the
		// picker must not offer it (one bad item would fail validation of
		// the whole picker response).
		let saved = Saved {
			favorites: vec![Favorite {
				channel_id: "10".into(),
				message_id: "20".into(),
				attachments: Vec::new(),
				embeds: Vec::new(),
				links: vec![
					Link {
						label: "bad".into(),
						url: "https://256.256.256.256/a.gif".into(),
					},
					Link {
						label: "good".into(),
						url: "https://example.org/good.gif".into(),
					},
				],
				attachments_truncated: false,
			}],
		};
		assert!(saved.validate());
		assert_eq!(media(&saved).count(), 2);
		let items = picker_items(&saved, 0);
		assert_eq!(items.len(), 1);
		assert_eq!(items[0].value, "https://example.org/good.gif");
		let bad = media(&saved).next().unwrap().option();
		for action in ["send-selected", "copy-selected", "remove-selected"] {
			let result = run(serde_json::json!({
				"action": action, "storage": serde_json::to_string(&saved).unwrap(),
				"values": {"media": bad}
			}));
			assert!(result.effects.is_empty());
			if action == "remove-selected" {
				assert_eq!(stored(&result).count(), 1);
			}
		}
	}

	#[test]
	fn attachment_stars_toggle_one_item_and_survive_activation() {
		let input = |storage: Option<&str>| {
			serde_json::json!({
				"action": "toggle-attachment",
				"selected_attachment_ref": {
					"channel_id": "10",
					"message_id": "20",
					"attachment": {
						"id": "1",
						"filename": "shot.png",
						"size": 2048,
						"content_type": "image/png",
						"spoiler": false,
						"url": "https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1"
					}
				},
				"storage": storage
			})
		};
		let mut other = input(None);
		other["selected_attachment_ref"]["message_id"] = "21".into();
		let other_store = run(other).output.storage.unwrap();
		let mut extra = input(Some(&other_store));
		extra["selected_attachment_ref"]["attachment"]["id"] = "2".into();
		let extra_store = run(extra).output.storage.unwrap();
		let mut newest = input(Some(&extra_store));
		newest["selected_attachment_ref"]["message_id"] = "21".into();
		newest["selected_attachment_ref"]["attachment"]["id"] = "3".into();
		newest["selected_attachment_ref"]["attachment"]["filename"] = "no-extension".into();
		let recent = stored(&run(newest));
		let items = picker_items(&recent, 0);
		assert_eq!(items[0].label, "no-extension");
		assert_eq!(items[0].kind, MediaPickerKind::Image);

		let added = run(input(None));
		assert!(added.output.panel.is_empty());
		assert_eq!(added.output.attachment_marks.as_ref().unwrap().len(), 1);
		let storage = added.output.storage.unwrap();

		let activated = run(serde_json::json!({
			"action": "activate",
			"storage": storage
		}));
		assert!(activated.output.panel.is_empty());
		assert_eq!(
			activated.output.attachment_marks.as_ref().unwrap()[0].attachment_id,
			"1"
		);

		let mut stale = input(Some(&storage));
		stale["values"] = serde_json::json!({"marked":"false"});
		let refreshed = run(stale);
		assert!(refreshed.output.storage.is_none());
		assert_eq!(refreshed.output.attachment_marks.unwrap().len(), 1);
		let mut stale = input(None);
		stale["values"] = serde_json::json!({"marked":"true"});
		assert!(run(stale).output.storage.is_none());

		let removed = run(input(Some(&storage)));
		assert_eq!(removed.output.attachment_marks.as_ref().unwrap().len(), 0);
		assert!(stored(&removed).favorites.is_empty());
	}

	#[test]
	fn embed_stars_toggle_one_item_and_survive_activation() {
		let input = |storage: Option<&str>| {
			serde_json::json!({
				"action": "toggle-attachment",
				"selected_embed_ref": {
					"channel_id": "10",
					"message_id": "20",
					"embed_index": 2,
					"slot": "image",
					"url": "https://cdn.discordapp.com/attachments/1/2/embed.png?ex=1"
				},
				"storage": storage
			})
		};
		let added = run(input(None));
		assert!(added.output.panel.is_empty());
		assert_eq!(added.output.embed_marks.as_ref().unwrap().len(), 1);
		assert_eq!(
			added.output.embed_marks.as_ref().unwrap()[0].slot,
			EmbedMediaSlot::Image
		);
		let storage = added.output.storage.unwrap();

		let activated = run(serde_json::json!({
			"action": "activate",
			"storage": storage
		}));
		assert!(activated.output.panel.is_empty());
		assert_eq!(
			activated.output.embed_marks.as_ref().unwrap()[0].embed_index,
			2
		);

		let picker = run(serde_json::json!({
			"action": "open-picker",
			"storage": storage
		}));
		let picker = picker.output.media_picker.unwrap();
		assert!(picker.items.iter().any(|item| {
			item.kind == MediaPickerKind::Image
				&& item.preview.as_deref()
					== Some("https://cdn.discordapp.com/attachments/1/2/embed.png?ex=1")
		}));

		let mut stale = input(Some(&storage));
		stale["values"] = serde_json::json!({"marked":"false"});
		let refreshed = run(stale);
		assert!(refreshed.output.storage.is_none());
		assert_eq!(refreshed.output.embed_marks.unwrap().len(), 1);
		let mut stale = input(None);
		stale["values"] = serde_json::json!({"marked":"true"});
		assert!(run(stale).output.storage.is_none());

		let removed = run(input(Some(&storage)));
		assert_eq!(removed.output.embed_marks.as_ref().unwrap().len(), 0);
		assert!(stored(&removed).favorites.is_empty());
	}

	#[test]
	fn spoiler_and_legacy_images_keep_their_links_without_previews() {
		let hidden = stored(&run(toggle_input(
			None,
			serde_json::json!([]),
			"||https://cdn.discordapp.com/attachments/1/2/hidden.png||",
		)));
		let links = picker_items(&hidden, 0);
		assert!(links[0].value.ends_with("hidden.png"));
		assert!(links[0].preview.is_none());

		let mut files = attachments();
		files[0]["spoiler"] = serde_json::json!(true);
		let mut saved = stored(&run(toggle_input(None, files, "")));
		for flag in [Some(true), None] {
			assert_eq!(saved.favorites[0].attachments[0].spoiler, flag);
			let items = picker_items(&saved, 0);
			assert!(items[0].preview.is_none());
			assert!(items[0].value.contains("shot.png"));
			saved.favorites[0].attachments[0].spoiler = None;
		}
	}

	#[test]
	fn text_link_limit_counts_only_new_usable_links() {
		let mut text = String::from(
			"https://256.256.256.256/a.png https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1 [clip](https://example.org/my_(cat).mp4)",
		);
		for i in 1..10 {
			text.push_str(&format!(" https://example.org/{i}.png"));
		}
		let saved = stored(&run(toggle_input(None, attachments(), &text)));
		let links = &saved.favorites[0].links;
		assert_eq!(links.len(), 10);
		assert_eq!(links[0].url, "https://example.org/my_(cat).mp4");
		assert_eq!(links[9].url, "https://example.org/9.png");
		assert_eq!(media_options(&saved, "video").len(), 2);
	}

	#[test]
	fn the_composer_picker_lists_kinds_and_previews() {
		let saved = run(toggle_input(
			None,
			attachments(),
			"https://tenor.com/view/cat-123 https://example.org/song.MP3?x=1 https://example.org/clip.mp4#t=1 https://example.org:8080/a.gif",
		));
		let storage = saved.output.storage.unwrap();
		let picker = run(serde_json::json!({
			"action": "open-picker",
			"storage": storage
		}));
		let picker = picker.output.media_picker.unwrap();
		assert_eq!(picker.items.len(), 5);
		assert_eq!(picker.items[0].kind, MediaPickerKind::Image);
		assert!(picker.items[0].preview.is_some());
		assert_eq!(
			picker.items[0].value,
			"https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1"
		);
		assert_eq!(picker.items[1].kind, MediaPickerKind::Video);
		assert!(picker.items[1].preview.is_none());
		assert_eq!(picker.items[2].kind, MediaPickerKind::Image);
		assert!(picker.items[2].preview.is_none());
		assert_eq!(picker.items[3].kind, MediaPickerKind::Audio);
		assert_eq!(picker.items[4].kind, MediaPickerKind::Video);
		assert_eq!(picker.copy_action, "copy-selected");
	}

	#[test]
	fn the_picker_filter_narrows_the_select_options() {
		let saved = run(toggle_input(
			None,
			attachments(),
			"https://tenor.com/view/cat-123",
		));
		let storage = saved.output.storage.unwrap();
		let filtered = run(serde_json::json!({
			"action": "filter",
			"storage": storage,
			"values": {"filter-text": "clip"}
		}));
		let options = filtered
			.output
			.panel
			.iter()
			.find_map(|element| match element {
				Element::Select { options, .. } => Some(options.clone()),
				_ => None,
			})
			.unwrap();
		assert_eq!(options.len(), 1);
		assert!(options[0].contains("clip.mp4"));
		let removed = run(
			serde_json::json!({"action":"remove-selected","storage":storage,
            "values":{"media":options[0],"filter-text":"shot"}}),
		);
		let remaining = stored(&removed);
		assert_eq!(remaining.favorites[0].attachments.len(), 1);
		assert_eq!(remaining.favorites[0].attachments[0].id, "1");

		let empty = run(serde_json::json!({
			"action": "filter",
			"storage": storage,
			"values": {"filter-text": "no-such-media"}
		}));
		assert!(
			!empty
				.output
				.panel
				.iter()
				.any(|element| matches!(element, Element::Select { .. }))
		);
		assert!(empty.output.panel.iter().any(|element| matches!(
			element,
			Element::Text { text } if text.contains("No saved media matches")
		)));
	}

	#[test]
	fn selected_media_can_be_sent_copied_jumped_to_and_removed() {
		let saved = run(toggle_input(
			None,
			serde_json::json!([]),
			"https://tenor.com/view/cat-123",
		));
		let storage = saved.output.storage.unwrap();
		let opened = run(serde_json::json!({"action": "open", "storage": storage}));
		let option = selected_option(&opened);
		let app = serde_json::json!({
			"context": {
				"connected": true,
				"channel": {"id": "10", "name": "demo", "kind": 0}
			}
		});

		let sent = run(serde_json::json!({
			"action": "send-selected",
			"storage": storage,
			"values": {"media": option},
			"app": app
		}));
		assert_eq!(
			sent.effects,
			vec![HostEffect::AppAction {
				action: AppAction::SendMessage {
					channel_id: "10".into(),
					content: "https://tenor.com/view/cat-123".into()
				}
			}]
		);

		let copied = run(serde_json::json!({
			"action": "copy-selected",
			"storage": storage,
			"values": {"media": option}
		}));
		assert_eq!(
			copied.effects,
			vec![HostEffect::CopyText {
				text: "https://tenor.com/view/cat-123".into()
			}]
		);

		let jumped = run(serde_json::json!({
			"action": "open-selected",
			"storage": storage,
			"values": {"media": option}
		}));
		assert_eq!(
			jumped.effects,
			vec![HostEffect::JumpToMessage {
				channel_id: "10".into(),
				message_id: "20".into()
			}]
		);

		let removed = run(serde_json::json!({
			"action": "remove-selected",
			"storage": storage,
			"values": {"media": option}
		}));
		assert!(stored(&removed).favorites.is_empty());
	}

	#[test]
	fn picker_remove_targets_the_url_bearing_item_after_a_url_less_one() {
		let storage = serde_json::json!({
			"favorites": [
				{
					"channel_id": "10", "message_id": "20",
					"attachments": [{"id": "1", "filename": "first.png", "size": 1}]
				},
				{
					"channel_id": "10", "message_id": "21",
					"attachments": [{
						"id": "2", "filename": "second.png", "size": 2,
						"url": "https://cdn.discordapp.com/attachments/1/2/second.png?ex=1"
					}]
				}
			]
		})
		.to_string();
		let picker = run(serde_json::json!({
			"action": "open-picker",
			"storage": storage
		}));
		let picker = picker.output.media_picker.unwrap();
		assert_eq!(picker.items.len(), 1);
		assert_eq!(picker.items[0].label, "second.png");
		assert!(!picker.truncated);

		let removed = run(serde_json::json!({
			"action": "remove-selected",
			"storage": storage,
			"values": {"media": picker.items[0].id.clone()}
		}));
		let mut changed: Saved = serde_json::from_str(&storage).unwrap();
		changed.favorites[1].attachments[0].url = Some("https://example.org/new.png".into());
		let stale = run(
			serde_json::json!({"action":"remove-selected","storage":serde_json::to_string(&changed).unwrap(),"values":{"media":picker.items[0].id}}),
		);
		assert!(stale.output.storage.is_none());
		let store = stored(&removed);
		assert_eq!(store.favorites.len(), 1);
		assert_eq!(store.favorites[0].message_id, "20");
		assert_eq!(store.favorites[0].attachments[0].filename, "first.png");
	}
}
