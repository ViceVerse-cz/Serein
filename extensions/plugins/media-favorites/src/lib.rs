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
	EmbedMediaSlot, HostEffect, Invocation, MAX_IO_BYTES, MediaPicker, MediaPickerItem,
	MediaPickerKind, MessageActionInvocation, MessageDetailSnapshot, Output, SelectedMessageRef,
	serde_json,
};
use std::collections::BTreeSet;

/// The host's invocation budget is 256 KiB; keep the saved store well below it.
const MAX_STORAGE_BYTES: usize = 128 * 1024;
const MAX_FAVORITES: usize = 100;
const MAX_ATTACHMENTS: usize = 10;
const MAX_EMBEDS: usize = 10;
const MAX_EMBED_INDEX: u16 = 64;
const MAX_LINKS: usize = 10;
const MAX_OPTION_BYTES: usize = 128;
const MAX_PANEL_ITEMS: usize = 32;
const MAX_PICKER_ITEMS: usize = 200;
const MAX_MARKS: usize = 1_000;
const MAX_SEND_CHARS: usize = 2_000;
const CORRUPT: &str = "Saved favorites are invalid or too large. Nothing was changed; the original store was preserved.";
const STORAGE_LIMIT: &str = "The favorite store is full. Remove a favorite before saving another.";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
	favorites: Vec<Favorite>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Favorite {
	channel_id: String,
	message_id: String,
	attachments: Vec<Attachment>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	embeds: Vec<SavedEmbed>,
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	links: Vec<Link>,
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
	embed_index: u16,
	slot: EmbedMediaSlot,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Attachment {
	#[serde(default, skip_serializing_if = "String::is_empty")]
	id: String,
	filename: String,
	size: u64,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	content_type: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Link {
	label: String,
	url: String,
}

fn is_false(value: &bool) -> bool {
	!value
}

fn valid_id(value: &str) -> bool {
	!value.is_empty()
		&& value.len() <= 20
		&& value.bytes().all(|byte| byte.is_ascii_digit())
		&& value.parse::<u64>().is_ok_and(|id| id != 0)
}

fn valid_label(value: &str, max: usize) -> bool {
	!value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
}

fn valid_url(value: &str) -> bool {
	if value.len() > 2048
		|| value.chars().any(|character| {
			character.is_control() || character.is_whitespace() || character == '\\'
		})
		|| value.contains("..")
	{
		return false;
	}
	let Some(rest) = value.strip_prefix("https://") else {
		return false;
	};
	let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
	!authority.is_empty() && !authority.contains('@')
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
	fn validate(&self) -> bool {
		if self.favorites.len() > MAX_FAVORITES {
			return false;
		}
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
				if !valid_label(&link.label, MAX_OPTION_BYTES) || !valid_url(&link.url) {
					return false;
				}
			}
		}
		true
	}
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
		"open-picker" => match load(input.invocation.invocation.storage.as_deref()) {
			Ok(saved) => open_media_picker(&saved),
			Err(message) => app(error(message)),
		},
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
	let (attachments, embeds) = marks(&saved);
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
	let previous = saved.clone();
	if let Some(favorite_index) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) {
		if let Some(index) = saved.favorites[favorite_index]
			.embeds
			.iter()
			.position(|embed| embed.embed_index == stored.embed_index && embed.slot == stored.slot)
		{
			saved.favorites[favorite_index].embeds.remove(index);
			if saved.favorites[favorite_index].is_empty() {
				saved.favorites.remove(favorite_index);
			}
			return save_media(&previous, saved);
		}
		if saved.favorites[favorite_index].embeds.len() >= MAX_EMBEDS {
			return app(panel(&saved, STORAGE_LIMIT, ""));
		}
		saved.favorites[favorite_index].embeds.insert(0, stored);
		return save_media(&previous, saved);
	}
	if saved.favorites.len() >= MAX_FAVORITES {
		return app(panel(&saved, STORAGE_LIMIT, ""));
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
	save_media(&previous, saved)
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
	let previous = saved.clone();
	if let Some(favorite_index) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) && let Some(attachment_index) = saved.favorites[favorite_index]
		.attachments
		.iter()
		.position(|stored| stored.id == attachment.id)
	{
		saved.favorites[favorite_index]
			.attachments
			.remove(attachment_index);
		if saved.favorites[favorite_index].is_empty() {
			saved.favorites.remove(favorite_index);
		}
		return save_media(&previous, saved);
	}
	if saved.favorites.len() >= MAX_FAVORITES {
		return app(panel(&saved, STORAGE_LIMIT, ""));
	}
	if let Some(favorite_index) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) {
		if saved.favorites[favorite_index].attachments.len() >= MAX_ATTACHMENTS {
			return app(panel(&saved, STORAGE_LIMIT, ""));
		}
		saved.favorites[favorite_index]
			.attachments
			.insert(0, attachment);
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
	save_media(&previous, saved)
}

fn stored_attachment(snapshot: &AttachmentSnapshot) -> Attachment {
	let filename = clean_label(&snapshot.filename, 256);
	Attachment {
		id: snapshot.id.clone(),
		filename: if filename.trim().is_empty() {
			"Attachment".into()
		} else {
			filename
		},
		size: snapshot.size,
		content_type: snapshot
			.content_type
			.as_deref()
			.map(|value| clean_label(value, 128))
			.filter(|value| !value.trim().is_empty()),
		url: snapshot
			.url
			.as_deref()
			.filter(|url| valid_url(url))
			.map(str::to_owned),
	}
}

fn save_media(previous: &Saved, next: Saved) -> AppOutput {
	if !next.validate() {
		return app(panel(previous, STORAGE_LIMIT, ""));
	}
	let encoded = match serde_json::to_string(&next) {
		Ok(encoded) => encoded,
		Err(_) => {
			return app(panel(
				previous,
				"Could not encode favorites. Nothing was saved.",
				"",
			));
		}
	};
	if encoded.len() > MAX_STORAGE_BYTES {
		return app(panel(previous, STORAGE_LIMIT, ""));
	}
	let (attachments, embeds) = marks(&next);
	let output = Output {
		storage: Some(encoded),
		attachment_marks: Some(attachments),
		embed_marks: Some(embeds),
		..Default::default()
	};
	let result = app(output);
	if serde_json::to_vec(&result).is_ok_and(|bytes| bytes.len() <= MAX_IO_BYTES) {
		result
	} else {
		app(panel(
			previous,
			"The saved response is too large. Nothing was saved.",
			"",
		))
	}
}

fn marks(saved: &Saved) -> (Vec<AttachmentMark>, Vec<EmbedMark>) {
	let mut attachments = Vec::new();
	let mut embeds = Vec::new();
	for favorite in &saved.favorites {
		for attachment in &favorite.attachments {
			if valid_id(&attachment.id) {
				attachments.push(AttachmentMark {
					channel_id: favorite.channel_id.clone(),
					message_id: favorite.message_id.clone(),
					attachment_id: attachment.id.clone(),
				});
			}
		}
		for embed in &favorite.embeds {
			embeds.push(EmbedMark {
				channel_id: favorite.channel_id.clone(),
				message_id: favorite.message_id.clone(),
				embed_index: embed.embed_index,
				slot: embed.slot,
			});
		}
		if attachments.len() + embeds.len() >= MAX_MARKS {
			break;
		}
	}
	attachments.truncate(MAX_MARKS);
	embeds.truncate(MAX_MARKS);
	(attachments, embeds)
}

fn open_media_picker(saved: &Saved) -> AppOutput {
	// `truncated` counts only picker-eligible (URL-bearing) items, the same
	// set `picker_items` enumerates.
	let eligible: usize = saved
		.favorites
		.iter()
		.map(|favorite| {
			favorite
				.attachments
				.iter()
				.filter(|attachment| attachment.url.is_some())
				.count()
				+ favorite
					.embeds
					.iter()
					.filter(|embed| embed.url.is_some())
					.count()
				+ favorite.links.len()
		})
		.sum();
	AppOutput {
		output: Output {
			media_picker: Some(MediaPicker {
				items: picker_items(saved),
				send_action: "send-selected".into(),
				copy_action: "copy-selected".into(),
				open_action: Some("open-selected".into()),
				remove_action: Some("remove-selected".into()),
				truncated: eligible > MAX_PICKER_ITEMS,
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
	let previous = saved.clone();
	if let Some(position) = saved.favorites.iter().position(|favorite| {
		favorite.channel_id == reference.channel_id && favorite.message_id == reference.message_id
	}) {
		saved.favorites.remove(position);
		return save(
			&previous,
			saved,
			"Removed this message's media from favorites.",
			"",
		);
	}
	let message = message_details(&input, reference);
	let mut attachments = message.map(attachments_from).unwrap_or_default();
	let attachment_urls: BTreeSet<&str> = attachments
		.iter()
		.filter_map(|attachment| attachment.url.as_deref())
		.collect();
	let mut links = media_links(invocation.selected_message.as_deref().unwrap_or_default());
	links.retain(|link| !attachment_urls.contains(link.url.as_str()));
	if attachments.is_empty() && links.is_empty() {
		let notice = if message.is_some() {
			"This message has no attachments or media links to save."
		} else {
			"Attachment details are not loaded. Scroll the conversation to this message and try again."
		};
		return app(panel(&saved, notice, ""));
	}
	if saved.favorites.len() >= MAX_FAVORITES {
		return app(panel(&saved, STORAGE_LIMIT, ""));
	}
	let attachments_truncated = message.is_some_and(|message| {
		message.attachments_truncated || message.attachments.len() > MAX_ATTACHMENTS
	});
	if attachments.len() > MAX_ATTACHMENTS {
		attachments.truncate(MAX_ATTACHMENTS);
	}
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
	save(&previous, saved, &notice, "")
}

fn attachments_from(message: &MessageDetailSnapshot) -> Vec<Attachment> {
	message
		.attachments
		.iter()
		.take(MAX_ATTACHMENTS)
		.map(|attachment| {
			let filename = clean_label(&attachment.filename, 256);
			Attachment {
				id: attachment.id.clone(),
				filename: if filename.trim().is_empty() {
					"Attachment".into()
				} else {
					filename
				},
				size: attachment.size,
				content_type: attachment
					.content_type
					.as_deref()
					.map(|value| clean_label(value, 128))
					.filter(|value| !value.trim().is_empty()),
				url: attachment
					.url
					.as_deref()
					.filter(|url| valid_url(url))
					.map(str::to_owned),
			}
		})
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
fn media_links(text: &str) -> Vec<Link> {
	let mut links: Vec<Link> = Vec::new();
	let mut rest = text;
	while let Some(start) = rest.find("https://") {
		let candidate = &rest[start..];
		let end = candidate
			.find(|character: char| {
				character.is_whitespace()
					|| matches!(character, '<' | '>' | '"' | '\'' | ')' | ']' | '|')
			})
			.unwrap_or(candidate.len());
		let url = candidate[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']);
		if valid_url(url) && media_link(url) && !links.iter().any(|link| link.url == url) {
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

fn media_link(url: &str) -> bool {
	let lower = url.to_ascii_lowercase();
	let path = lower.split('?').next().unwrap_or(&lower);
	if [
		".gif", ".png", ".jpg", ".jpeg", ".webp", ".avif", ".mp4", ".webm", ".mov", ".mp3", ".wav",
		".ogg", ".opus", ".m4a", ".aac", ".flac",
	]
	.iter()
	.any(|extension| path.ends_with(extension))
	{
		return true;
	}
	let host = lower
		.split_once("://")
		.map_or(lower.as_str(), |(_, rest)| rest)
		.split(['/', '?', '#'])
		.next()
		.unwrap_or_default();
	[
		"tenor.com",
		"giphy.com",
		"klipy.com",
		"cdn.discordapp.com",
		"media.discordapp.net",
		"images-ext-1.discordapp.net",
		"images-ext-2.discordapp.net",
	]
	.iter()
	.any(|known| {
		host == *known
			|| host
				.strip_suffix(known)
				.is_some_and(|prefix| prefix.ends_with('.'))
	})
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
			let Some(url) = selected.url else {
				return app(panel(
					&saved,
					"This saved item has no link. Open the original message instead.",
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
			let Some(url) = selected.url else {
				return app(panel(
					&saved,
					"This saved item has no link. Open the original message instead.",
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
			let previous = saved.clone();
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
			save(&previous, saved, "Removed the selected media item.", filter)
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
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectedKind {
	Attachment,
	Embed,
	Link,
}

fn selected<'a>(saved: &'a Saved, input: &Invocation) -> Option<Selected<'a>> {
	let filter = input.value("filter-text").unwrap_or_default();
	let target = selection_index(input.value("media")?)?;
	let mut index = 0;
	for (favorite_index, favorite) in saved.favorites.iter().enumerate() {
		for (media_index, attachment) in favorite.attachments.iter().enumerate() {
			if !media_matches(
				filter,
				&attachment.filename,
				attachment.content_type.as_deref(),
				attachment.url.as_deref(),
				&favorite.message_id,
			) {
				continue;
			}
			if index == target {
				return Some(Selected {
					favorite_index,
					media_index,
					kind: SelectedKind::Attachment,
					favorite,
					url: attachment.url.as_deref(),
				});
			}
			index += 1;
			if index >= MAX_PICKER_ITEMS {
				return None;
			}
		}
		for (media_index, embed) in favorite.embeds.iter().enumerate() {
			let label = embed_label(embed);
			if !media_matches(
				filter,
				&label,
				None,
				embed.url.as_deref(),
				&favorite.message_id,
			) {
				continue;
			}
			if index == target {
				return Some(Selected {
					favorite_index,
					media_index,
					kind: SelectedKind::Embed,
					favorite,
					url: embed.url.as_deref(),
				});
			}
			index += 1;
			if index >= MAX_PICKER_ITEMS {
				return None;
			}
		}
		for (media_index, link) in favorite.links.iter().enumerate() {
			if !media_matches(
				filter,
				&link.label,
				None,
				Some(&link.url),
				&favorite.message_id,
			) {
				continue;
			}
			if index == target {
				return Some(Selected {
					favorite_index,
					media_index,
					kind: SelectedKind::Link,
					favorite,
					url: Some(&link.url),
				});
			}
			index += 1;
			if index >= MAX_PICKER_ITEMS {
				return None;
			}
		}
	}
	None
}

/// Options start with their one-based position, so the prefix survives truncation.
fn selection_index(value: &str) -> Option<usize> {
	let (prefix, _) = value.split_once('.')?;
	prefix.trim().parse::<usize>().ok()?.checked_sub(1)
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

fn save(previous: &Saved, next: Saved, notice: &str, filter: &str) -> AppOutput {
	if !next.validate() {
		return app(panel(previous, STORAGE_LIMIT, filter));
	}
	let encoded = match serde_json::to_string(&next) {
		Ok(encoded) => encoded,
		Err(_) => {
			return app(panel(
				previous,
				"Could not encode favorites. Nothing was saved.",
				filter,
			));
		}
	};
	if encoded.len() > MAX_STORAGE_BYTES {
		return app(panel(previous, STORAGE_LIMIT, filter));
	}
	let mut output = panel(&next, notice, filter);
	output.storage = Some(encoded);
	let (attachments, embeds) = marks(&next);
	output.attachment_marks = Some(attachments);
	output.embed_marks = Some(embeds);
	let result = app(output);
	if serde_json::to_vec(&result).is_ok_and(|bytes| bytes.len() <= MAX_IO_BYTES) {
		result
	} else {
		app(panel(
			previous,
			"The saved response is too large. Nothing was saved.",
			filter,
		))
	}
}

fn panel(saved: &Saved, notice: &str, filter: &str) -> Output {
	let mut elements = vec![
		Element::Heading {
			text: "Media Favorites".into(),
		},
		Element::Text {
			text: "Saves attachment links, embed media links and media links from message text in Serein's persistent plugin store. The store survives restarts and is cleared when the plugin is disabled or the account logs out. Media bytes are never read. Attachment and embed links may be signed and can expire.".into(),
		},
	];
	if !notice.is_empty() {
		elements.push(Element::Text {
			text: notice.into(),
		});
	}
	let total: usize = saved
		.favorites
		.iter()
		.map(|favorite| favorite.attachments.len() + favorite.embeds.len() + favorite.links.len())
		.sum();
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
				text: "Some messages had more than 10 attachments; only the first 10 were saved."
					.into(),
			});
		}
		if total > MAX_PANEL_ITEMS {
			elements.push(Element::Text {
				text: format!(
					"Only the newest {MAX_PANEL_ITEMS} items are listed. Remove one to reach older entries."
				),
			});
		}
	}
	elements.push(Element::Separator);
	elements.push(Element::Text {
		text: "Only attachment links, embed media links and media links in message text are saved. Media bytes and the native GIF picker are not available to extensions.".into(),
	});
	Output {
		panel: elements,
		..Default::default()
	}
}

fn media_options(saved: &Saved, filter: &str) -> Vec<String> {
	let mut options = Vec::new();
	for favorite in &saved.favorites {
		for attachment in &favorite.attachments {
			if !media_matches(
				filter,
				&attachment.filename,
				attachment.content_type.as_deref(),
				attachment.url.as_deref(),
				&favorite.message_id,
			) {
				continue;
			}
			if options.len() == MAX_PANEL_ITEMS {
				return options;
			}
			options.push(media_option(
				options.len(),
				&attachment.filename,
				attachment.content_type.as_deref(),
				Some(attachment.size),
				attachment.url.as_deref(),
				&favorite.message_id,
			));
		}
		for embed in &favorite.embeds {
			let label = embed_label(embed);
			if !media_matches(
				filter,
				&label,
				None,
				embed.url.as_deref(),
				&favorite.message_id,
			) {
				continue;
			}
			if options.len() == MAX_PANEL_ITEMS {
				return options;
			}
			options.push(media_option(
				options.len(),
				&label,
				None,
				None,
				embed.url.as_deref(),
				&favorite.message_id,
			));
		}
		for link in &favorite.links {
			if !media_matches(
				filter,
				&link.label,
				None,
				Some(&link.url),
				&favorite.message_id,
			) {
				continue;
			}
			if options.len() == MAX_PANEL_ITEMS {
				return options;
			}
			options.push(media_option(
				options.len(),
				&link.label,
				None,
				None,
				Some(&link.url),
				&favorite.message_id,
			));
		}
	}
	options
}

fn media_matches(
	filter: &str,
	label: &str,
	content_type: Option<&str>,
	url: Option<&str>,
	message_id: &str,
) -> bool {
	let filter = filter.trim().to_lowercase();
	if filter.is_empty() {
		return true;
	}
	format!(
		"{label} {} {} {message_id}",
		content_type.unwrap_or(""),
		url.unwrap_or("")
	)
	.to_lowercase()
	.contains(&filter)
}

/// Picker IDs encode the item kind and its favorite/media indices directly, so
/// resolving one cannot drift from `picker_items` enumeration when URL-less
/// items are skipped. Panel options keep their positional scheme instead.
fn picker_id(kind: char, favorite_index: usize, media_index: usize) -> String {
	format!("picker:{kind}:{favorite_index}:{media_index}")
}

fn picker_items(saved: &Saved) -> Vec<MediaPickerItem> {
	let mut items = Vec::new();
	for (favorite_index, favorite) in saved.favorites.iter().enumerate() {
		for (media_index, attachment) in favorite.attachments.iter().enumerate() {
			if items.len() == MAX_PICKER_ITEMS {
				return items;
			}
			let Some(url) = attachment.url.as_deref() else {
				continue;
			};
			let kind = attachment_kind(&attachment.filename, attachment.content_type.as_deref());
			let label = clean_label(&attachment.filename, MAX_OPTION_BYTES);
			items.push(MediaPickerItem {
				id: picker_id('a', favorite_index, media_index),
				value: url.to_owned(),
				label: if label.trim().is_empty() {
					"Attachment".into()
				} else {
					label
				},
				subtitle: picker_subtitle(
					attachment.content_type.as_deref(),
					Some(attachment.size),
					&favorite.message_id,
				),
				kind,
				preview: (kind == MediaPickerKind::Image).then(|| url.to_owned()),
			});
		}
		for (media_index, embed) in favorite.embeds.iter().enumerate() {
			if items.len() == MAX_PICKER_ITEMS {
				return items;
			}
			let Some(url) = embed.url.as_deref() else {
				continue;
			};
			let kind = embed_kind(embed.slot);
			let label = embed_label(embed);
			items.push(MediaPickerItem {
				id: picker_id('e', favorite_index, media_index),
				value: url.to_owned(),
				label,
				subtitle: picker_subtitle(None, None, &favorite.message_id),
				kind,
				preview: (kind == MediaPickerKind::Image).then(|| url.to_owned()),
			});
		}
		for (media_index, link) in favorite.links.iter().enumerate() {
			if items.len() == MAX_PICKER_ITEMS {
				return items;
			}
			let kind = link_kind(&link.url);
			items.push(MediaPickerItem {
				id: picker_id('l', favorite_index, media_index),
				value: link.url.clone(),
				label: link.label.clone(),
				subtitle: picker_subtitle(None, None, &favorite.message_id),
				kind,
				preview: (kind == MediaPickerKind::Image).then(|| link.url.clone()),
			});
		}
	}
	items
}

/// Resolves a picker-originated `values["media"]` by direct index lookup,
/// mirroring exactly the URL-bearing set `picker_items` emits. Panel values
/// (positional, filter-aware) go through `selected` instead; the `picker:`
/// prefix cannot collide with a panel option, which starts with its position.
fn resolve_selected<'a>(saved: &'a Saved, input: &Invocation) -> Option<Selected<'a>> {
	match input.value("media") {
		Some(value) if value.starts_with("picker:") => picker_selected(saved, value),
		_ => selected(saved, input),
	}
}

fn picker_selected<'a>(saved: &'a Saved, value: &str) -> Option<Selected<'a>> {
	let mut parts = value.strip_prefix("picker:")?.split(':');
	let kind = parts.next()?;
	let favorite_index: usize = parts.next()?.parse().ok()?;
	let media_index: usize = parts.next()?.parse().ok()?;
	if parts.next().is_some() {
		return None;
	}
	let favorite = saved.favorites.get(favorite_index)?;
	match kind {
		"a" => {
			let attachment = favorite.attachments.get(media_index)?;
			Some(Selected {
				favorite_index,
				media_index,
				kind: SelectedKind::Attachment,
				favorite,
				url: Some(attachment.url.as_deref()?),
			})
		}
		"e" => {
			let embed = favorite.embeds.get(media_index)?;
			Some(Selected {
				favorite_index,
				media_index,
				kind: SelectedKind::Embed,
				favorite,
				url: Some(embed.url.as_deref()?),
			})
		}
		"l" => {
			let link = favorite.links.get(media_index)?;
			Some(Selected {
				favorite_index,
				media_index,
				kind: SelectedKind::Link,
				favorite,
				url: Some(&link.url),
			})
		}
		_ => None,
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
	let lower = url.to_ascii_lowercase();
	let path = lower.split('?').next().unwrap_or(&lower);
	if lower.contains("tenor.com")
		|| lower.contains("giphy.com")
		|| lower.contains("klipy.com")
		|| [".gif", ".png", ".jpg", ".jpeg", ".webp", ".avif"]
			.iter()
			.any(|extension| path.ends_with(extension))
	{
		MediaPickerKind::Image
	} else {
		MediaPickerKind::File
	}
}

fn media_option(
	index: usize,
	label: &str,
	content_type: Option<&str>,
	size: Option<u64>,
	url: Option<&str>,
	message_id: &str,
) -> String {
	let mut option = format!("{}. {label}", index + 1);
	if let Some(content_type) = content_type {
		option.push_str(" · ");
		option.push_str(content_type);
	}
	if let Some(size) = size {
		option.push_str(" · ");
		option.push_str(&human_size(size));
	}
	option.push_str(" · message ");
	option.push_str(message_id);
	if url.is_none() {
		option.push_str(" · no link");
	}
	bounded_option(option)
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

fn bounded_option(option: String) -> String {
	if option.len() <= MAX_OPTION_BYTES {
		return option;
	}
	let clipped = truncate_utf8(&option, MAX_OPTION_BYTES - '…'.len_utf8());
	format!("{clipped}…")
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
		assert!(selected_option(&opened).starts_with("1. shot.png"));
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

		let removed = run(input(Some(&storage)));
		assert_eq!(removed.output.embed_marks.as_ref().unwrap().len(), 0);
		assert!(stored(&removed).favorites.is_empty());
	}

	#[test]
	fn the_composer_picker_lists_kinds_and_previews() {
		let saved = run(toggle_input(
			None,
			attachments(),
			"https://tenor.com/view/cat-123",
		));
		let storage = saved.output.storage.unwrap();
		let picker = run(serde_json::json!({
			"action": "open-picker",
			"storage": storage
		}));
		let picker = picker.output.media_picker.unwrap();
		assert_eq!(picker.items.len(), 3);
		assert_eq!(picker.items[0].kind, MediaPickerKind::Image);
		assert!(picker.items[0].preview.is_some());
		assert_eq!(
			picker.items[0].value,
			"https://cdn.discordapp.com/attachments/1/2/shot.png?ex=1"
		);
		assert_eq!(picker.items[1].kind, MediaPickerKind::Video);
		assert!(picker.items[1].preview.is_none());
		assert_eq!(picker.items[2].kind, MediaPickerKind::Image);
		assert!(picker.items[2].preview.is_some());
		assert_eq!(picker.send_action, "send-selected");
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
		let store = stored(&removed);
		assert_eq!(store.favorites.len(), 1);
		assert_eq!(store.favorites[0].message_id, "20");
		assert_eq!(store.favorites[0].attachments[0].filename, "first.png");
	}
}
