//! Bans, AutoMod, soundboard, templates and widget use documented guild routes. Bans search,
//! member verification edits and join modes are unofficial; request shapes were observed in the
//! official desktop client on 2026-12-22.
use crate::{DecodeError, UserDto, permissions::List};
use model::{
	Id,
	server_tools::{
		self as m, Access, Ban, Bans, Rule, Sound, Template, Vanity, Widget, trigger as kind,
	},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub const MAX_WIRE: usize = 2 * 1024 * 1024;
const BLOCK: u8 = 1;
const ALERT: u8 = 2;
const TIMEOUT: u8 = 3;
const QUARANTINE: u8 = 4;

#[derive(Deserialize)]
struct BanWire {
	user: UserDto,
	reason: Option<String>,
}
pub fn bans(bytes: &[u8], query: &str) -> Result<Bans, DecodeError> {
	let rows: List<BanWire, { m::BANS_PAGE }> = crate::decode(bytes)?;
	let more = query.is_empty() && rows.0.len() == m::BANS_PAGE;
	Ok(Bans {
		items: rows
			.0
			.into_iter()
			.map(|row| Ban {
				user: row.user.into_model(),
				reason: row
					.reason
					.map(|reason| reason.chars().take(m::MAX_REASON).collect()),
			})
			.collect(),
		query: query.to_owned(),
		more,
	})
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct TriggerWire {
	keyword_filter: Vec<String>,
	regex_patterns: Vec<String>,
	allow_list: Vec<String>,
	presets: Vec<u8>,
	mention_total_limit: Option<u8>,
	mention_raid_protection_enabled: bool,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct ActionMeta {
	channel_id: Option<Id>,
	duration_seconds: Option<u32>,
	custom_message: Option<String>,
}
#[derive(Deserialize)]
struct ActionWire {
	#[serde(rename = "type")]
	kind: u8,
	#[serde(default)]
	metadata: Option<ActionMeta>,
}
#[derive(Deserialize)]
struct RuleWire {
	id: Id,
	guild_id: Id,
	name: String,
	trigger_type: u8,
	#[serde(default)]
	trigger_metadata: Option<TriggerWire>,
	actions: Vec<ActionWire>,
	enabled: bool,
	#[serde(default)]
	exempt_roles: Vec<Id>,
	#[serde(default)]
	exempt_channels: Vec<Id>,
}
pub fn rules(bytes: &[u8], guild: Id) -> Result<Vec<Rule>, DecodeError> {
	let rows: List<RuleWire, { m::MAX_RULES }> = crate::decode(bytes)?;
	rows.0
		.into_iter()
		.map(|row| {
			if row.guild_id != guild {
				return Err(DecodeError);
			}
			let meta = row.trigger_metadata.unwrap_or_default();
			let mut rule = Rule {
				id: Some(row.id),
				name: row.name,
				enabled: row.enabled,
				trigger: row.trigger_type,
				keywords: meta.keyword_filter,
				patterns: meta.regex_patterns,
				allowed: meta.allow_list,
				presets: meta.presets,
				mention_limit: meta.mention_total_limit.unwrap_or(0),
				raid_protection: meta.mention_raid_protection_enabled,
				exempt_roles: row.exempt_roles,
				exempt_channels: row.exempt_channels,
				foreign: !matches!(
					row.trigger_type,
					kind::KEYWORD | kind::SPAM | kind::PRESET | kind::MENTIONS | kind::PROFILE
				),
				..Rule::default()
			};
			for action in row.actions {
				let meta = action.metadata.unwrap_or_default();
				match action.kind {
					BLOCK => {
						rule.block = true;
						rule.block_message = meta.custom_message.unwrap_or_default();
					}
					ALERT if meta.channel_id.is_some() => rule.alert = meta.channel_id,
					TIMEOUT if meta.duration_seconds.is_some() => {
						rule.timeout = meta.duration_seconds;
					}
					QUARANTINE => rule.quarantine = true,
					_ => rule.foreign = true,
				}
			}
			rule.valid().then_some(rule).ok_or(DecodeError)
		})
		.collect()
}
pub fn rule_body(rule: &Rule) -> Value {
	let mut meta = Map::new();
	match rule.trigger {
		kind::KEYWORD | kind::PROFILE => {
			meta.insert("keyword_filter".into(), json!(rule.keywords));
			meta.insert("regex_patterns".into(), json!(rule.patterns));
			meta.insert("allow_list".into(), json!(rule.allowed));
		}
		kind::PRESET => {
			meta.insert("presets".into(), json!(rule.presets));
			meta.insert("allow_list".into(), json!(rule.allowed));
		}
		kind::MENTIONS => {
			meta.insert("mention_total_limit".into(), json!(rule.mention_limit));
			meta.insert(
				"mention_raid_protection_enabled".into(),
				json!(rule.raid_protection),
			);
		}
		_ => {}
	}
	let mut actions = Vec::new();
	if rule.block {
		actions.push(
			json!({"type":BLOCK,"metadata":if rule.block_message.is_empty() {
				json!({})
			} else {
				json!({"custom_message":rule.block_message})
			}}),
		);
	}
	if let Some(channel) = rule.alert {
		actions.push(json!({"type":ALERT,"metadata":{"channel_id":channel}}));
	}
	if let Some(seconds) = rule.timeout.filter(|_| rule.can_time_out()) {
		actions.push(json!({"type":TIMEOUT,"metadata":{"duration_seconds":seconds}}));
	}
	if rule.quarantine {
		actions.push(json!({"type":QUARANTINE,"metadata":{}}));
	}
	let mut body = json!({
		"name":rule.name,
		// Profile rules run on member updates, all others on sent messages.
		"event_type":if rule.trigger == kind::PROFILE { 2 } else { 1 },
		"trigger_type":rule.trigger,
		"actions":actions,
		"enabled":rule.enabled,
		"exempt_roles":rule.exempt_roles,
		"exempt_channels":rule.exempt_channels,
	});
	if !meta.is_empty() {
		body["trigger_metadata"] = Value::Object(meta);
	}
	body
}

#[derive(Deserialize)]
struct SoundWire {
	sound_id: Id,
	name: String,
	volume: f32,
	emoji_id: Option<Id>,
	emoji_name: Option<String>,
	#[serde(default = "yes")]
	available: bool,
	user: Option<UserDto>,
}
fn yes() -> bool {
	true
}
pub fn sounds(bytes: &[u8]) -> Result<Vec<Sound>, DecodeError> {
	#[derive(Deserialize)]
	struct Page {
		items: List<SoundWire, { m::MAX_SOUNDS }>,
	}
	let page: Page = crate::decode(bytes)?;
	Ok(page
		.items
		.0
		.into_iter()
		.map(|row| Sound {
			id: row.sound_id,
			name: row.name,
			volume: row.volume.clamp(0.0, 1.0),
			emoji: row.emoji_name,
			emoji_id: row.emoji_id,
			available: row.available,
			uploader: row.user.map(UserDto::into_model),
		})
		.collect())
}
/// Wraps an MP3 or Ogg file, recognised by its bytes, as the upload's data URI.
pub fn sound_data_uri(bytes: &[u8]) -> Option<String> {
	use base64::Engine;
	if bytes.is_empty() || bytes.len() > m::MAX_SOUND_BYTES {
		return None;
	}
	let mime = if bytes.starts_with(b"OggS") {
		"ogg"
	} else if bytes.starts_with(b"ID3")
		|| (bytes[0] == 0xff && bytes.get(1).is_some_and(|byte| byte & 0xe0 == 0xe0))
	{
		"mpeg"
	} else {
		return None;
	};
	Some(format!(
		"data:audio/{mime};base64,{}",
		base64::engine::general_purpose::STANDARD.encode(bytes)
	))
}

/// Wraps a prepared JPEG as a banner or invite background upload.
pub fn jpeg_data_uri(jpeg: &[u8]) -> Option<String> {
	use base64::Engine;
	(jpeg.starts_with(&[0xff, 0xd8]) && jpeg.len() <= model::server_settings::MAX_ART_BYTES).then(
		|| {
			format!(
				"data:image/jpeg;base64,{}",
				base64::engine::general_purpose::STANDARD.encode(jpeg)
			)
		},
	)
}

#[derive(Deserialize)]
struct TemplateWire {
	code: String,
	name: String,
	description: Option<String>,
	#[serde(default)]
	usage_count: u64,
	source_guild_id: Id,
	is_dirty: Option<bool>,
}
/// A server holds at most one template; the first row is it.
pub fn template(bytes: &[u8], guild: Id) -> Result<Option<Template>, DecodeError> {
	let rows: List<TemplateWire, { m::MAX_TEMPLATES }> = crate::decode(bytes)?;
	rows.0
		.into_iter()
		.next()
		.map(|row| {
			if row.source_guild_id != guild {
				return Err(DecodeError);
			}
			Ok(Template {
				code: row.code,
				name: row.name,
				description: row.description.unwrap_or_default(),
				uses: row.usage_count,
				dirty: row.is_dirty.unwrap_or(false),
			})
		})
		.transpose()
}

pub fn widget(bytes: &[u8]) -> Result<Widget, DecodeError> {
	#[derive(Deserialize)]
	struct Wire {
		enabled: bool,
		channel_id: Option<Id>,
	}
	let wire: Wire = crate::decode(bytes)?;
	Ok(Widget {
		enabled: wire.enabled,
		channel: wire.channel_id,
	})
}

pub fn vanity(bytes: &[u8]) -> Result<Vanity, DecodeError> {
	#[derive(Deserialize)]
	struct Wire {
		code: Option<String>,
		#[serde(default)]
		uses: u64,
	}
	let wire: Wire = crate::decode(bytes)?;
	Ok(Vanity {
		code: wire.code.filter(|code| !code.is_empty()),
		uses: wire.uses,
	})
}

/// The verification form's fields, untouched: applications may hold questions this client
/// does not edit. A missing form has none.
pub fn form_fields(bytes: &[u8]) -> Result<Vec<Value>, DecodeError> {
	#[derive(Deserialize)]
	struct Wire {
		#[serde(default)]
		form_fields: List<Value, 16>,
	}
	let wire: Wire = crate::decode(bytes)?;
	Ok(wire.form_fields.0)
}
pub fn access(features: &[String], fields: &[Value]) -> Result<Access, DecodeError> {
	let has = |name: &str| features.iter().any(|feature| feature == name);
	let gate = has(m::RULES_GATE);
	let terms = fields.iter().find(|field| field["field_type"] == "TERMS");
	let rules = match terms.map(|field| &field["values"]) {
		None | Some(Value::Null) => Vec::new(),
		Some(values) => serde_json::from_value(values.clone()).map_err(|_| DecodeError)?,
	};
	let access = Access {
		apply: gate && has(m::MANUAL_APPROVAL),
		discoverable: has(m::DISCOVERABLE),
		rules_required: gate && !rules.is_empty(),
		rules,
	};
	access.valid().then_some(access).ok_or(DecodeError)
}
/// Replaces the rules field and keeps every other question in place.
pub fn form_body(access: &Access, mut fields: Vec<Value>) -> Value {
	fields.retain(|field| field["field_type"] != "TERMS");
	if access.rules_required && !access.rules.is_empty() {
		fields.insert(
			0,
			json!({
				"field_type":"TERMS",
				"label":"Read and agree to the server rules",
				"values":access.rules,
				"required":true,
			}),
		);
	}
	json!({"form_fields":fields,"enabled":access.apply || access.rules_required})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn automod_rules_round_trip_and_keep_unknown_ones_read_only() {
		let bytes = br#"[{"id":"5","guild_id":"9","name":"Words","event_type":1,"trigger_type":1,
			"trigger_metadata":{"keyword_filter":["cat*"],"regex_patterns":[],"allow_list":["category"]},
			"actions":[{"type":1,"metadata":{"custom_message":"No"}},{"type":2,"metadata":{"channel_id":"7"}},
			{"type":3,"metadata":{"duration_seconds":60}}],"enabled":true,"exempt_roles":["3"],"exempt_channels":[]},
			{"id":"6","guild_id":"9","name":"Later","event_type":1,"trigger_type":99,"actions":[{"type":42}],"enabled":false}]"#;
		let rules = rules(bytes, Id(9)).unwrap();
		assert!(!rules[0].foreign && rules[1].foreign);
		let body = rule_body(&rules[0]);
		assert_eq!(body["trigger_metadata"]["keyword_filter"], json!(["cat*"]));
		assert_eq!(
			body["actions"],
			json!([
				{"type":1,"metadata":{"custom_message":"No"}},
				{"type":2,"metadata":{"channel_id":"7"}},
				{"type":3,"metadata":{"duration_seconds":60}},
			])
		);
		assert!(!m::Action::SaveRule(Box::new(rules[1].clone())).valid());
		assert!(super::rules(bytes, Id(8)).is_err());
	}

	#[test]
	fn access_edits_replace_rules_and_keep_application_questions() {
		let fields = form_fields(
			br#"{"version":null,"form_fields":[{"field_type":"TERMS","label":"x","values":["Old"],"required":true},
			{"field_type":"PARAGRAPH","label":"Why?","required":true,"extra":1}]}"#,
		)
		.unwrap();
		let features = vec![m::RULES_GATE.to_owned(), m::MANUAL_APPROVAL.to_owned()];
		let mut access = access(&features, &fields).unwrap();
		assert!(access.apply && access.rules == ["Old"]);
		access.rules = vec!["New".into()];
		let body = form_body(&access, fields);
		assert_eq!(body["enabled"], true);
		assert_eq!(body["form_fields"][0]["values"], json!(["New"]));
		assert_eq!(body["form_fields"][1]["extra"], 1);
	}

	#[test]
	fn sound_uploads_are_recognised_by_content_and_bounded() {
		assert!(
			sound_data_uri(b"OggS....")
				.unwrap()
				.starts_with("data:audio/ogg;base64,")
		);
		assert!(sound_data_uri(b"RIFF....").is_none());
		assert!(sound_data_uri(&vec![0xff; m::MAX_SOUND_BYTES + 1]).is_none());
	}
}
