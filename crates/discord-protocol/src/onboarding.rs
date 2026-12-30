//! Rules screening and onboarding for the current user. Unofficial user endpoints, documented by
//! discord-userdoccers (resources/guild: member verification, join requests, onboarding).
use crate::{
	DecodeError, decode, decode_gateway,
	lossy::{Lossy, Slots, null_default},
	permissions::List,
};
use model::{
	Id, ReactionEmoji,
	onboarding::{
		self as m, Answer, Features, Field, FieldKind, GuildGate, MemberGate, Outcome, Prompt,
		PromptOption, Verification,
	},
	server_guide::{ImageHash, Look},
};
use serde::{
	Deserialize, Deserializer,
	de::{IgnoredAny, SeqAccess, Visitor},
};
use serde_json::{Map, Value, json};
use std::{
	borrow::Cow,
	collections::{BTreeMap, BTreeSet},
};

const MAX_GUILDS: usize = model::account::MAX_ENTRIES;
const MAX_MEMBERS: usize = 4000;
pub const MAX_FORM_WIRE: usize = 512 * 1024;

fn features<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Features>, D::Error> {
	struct Flags;
	impl<'de> Visitor<'de> for Flags {
		type Value = Option<Features>;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("guild features")
		}
		fn visit_unit<E>(self) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
			let mut features = Features::default();
			let mut count = 0;
			while let Some(name) = seq.next_element::<Cow<'de, str>>()? {
				count += 1;
				if count > 512 {
					return Err(serde::de::Error::custom("Guild feature capacity exceeded"));
				}
				match name.as_ref() {
					"MEMBER_VERIFICATION_GATE_ENABLED" => features.verification = true,
					"GUILD_ONBOARDING" => features.onboarding = true,
					"COMMUNITY" => features.community = true,
					"GUILD_SERVER_GUIDE" => features.guide = true,
					"GUILD_ONBOARDING_HAS_PROMPTS" => features.prompts = true,
					"VERIFIED" => features.verified = true,
					"PARTNERED" => features.partnered = true,
					model::server_admin::MEMBER_CHANNEL_FEATURE => features.members = true,
					_ => {}
				}
			}
			Ok(Some(features))
		}
	}
	d.deserialize_any(Flags)
}

#[derive(Deserialize)]
struct Identity {
	id: Id,
}
#[derive(Deserialize)]
struct Member {
	#[serde(default)]
	user: Option<Identity>,
	#[serde(default)]
	user_id: Option<Id>,
	#[serde(default, deserialize_with = "null_default")]
	pending: bool,
	#[serde(default, deserialize_with = "null_default")]
	flags: u64,
	#[serde(default, deserialize_with = "seconds")]
	joined_at: Option<i64>,
}
/// An unreadable join time stays unknown rather than discarding the member's other gates.
fn seconds<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
	Ok(Option::<Cow<'de, str>>::deserialize(d)?
		.and_then(|value| crate::Timestamp::try_from(value.into_owned()).ok())
		.and_then(|time| time.unix_ms())
		.map(|ms| ms.div_euclid(1000)))
}
impl Member {
	fn gate(&self, user: Id) -> Option<MemberGate> {
		(self.user.as_ref().map(|u| u.id).or(self.user_id) == Some(user)).then_some(MemberGate {
			pending: self.pending,
			flags: self.flags,
			joined_at: self.joined_at,
		})
	}
}
#[derive(Default, Deserialize)]
struct Properties {
	#[serde(default, deserialize_with = "features")]
	features: Option<Features>,
	#[serde(default)]
	verification_level: Option<u8>,
	#[serde(default)]
	home_header: Option<String>,
	#[serde(default)]
	discovery_splash: Option<String>,
	#[serde(default)]
	splash: Option<String>,
	#[serde(default)]
	rules_channel_id: Option<Id>,
}
#[derive(Deserialize)]
struct Guild {
	id: Id,
	#[serde(default)]
	home_header: Option<String>,
	#[serde(default)]
	discovery_splash: Option<String>,
	#[serde(default)]
	splash: Option<String>,
	#[serde(default)]
	rules_channel_id: Option<Id>,
	#[serde(default, deserialize_with = "features")]
	features: Option<Features>,
	#[serde(default)]
	verification_level: Option<u8>,
	#[serde(default)]
	properties: Option<Properties>,
	#[serde(default)]
	members: Lossy<Member, MAX_MEMBERS, true>,
}
/// Artwork and rules channel; an unreadable hash only loses that picture.
fn look(
	header: &Option<String>,
	discovery: &Option<String>,
	splash: &Option<String>,
	rules: Option<Id>,
) -> Look {
	let hash = |value: &Option<String>| value.as_deref().and_then(ImageHash::parse);
	Look {
		home_header: hash(header),
		discovery_splash: hash(discovery),
		splash: hash(splash),
		rules_channel: rules.filter(|id| id.0 != 0),
	}
}
impl Guild {
	fn gate(self, extra: Vec<Member>, user: Id) -> Option<GuildGate> {
		let mut art = look(
			&self.home_header,
			&self.discovery_splash,
			&self.splash,
			self.rules_channel_id,
		);
		let (features, level) = self.properties.map_or((None, None), |p| {
			let inner = look(
				&p.home_header,
				&p.discovery_splash,
				&p.splash,
				p.rules_channel_id,
			);
			art = Look {
				home_header: inner.home_header.or(art.home_header),
				discovery_splash: inner.discovery_splash.or(art.discovery_splash),
				splash: inner.splash.or(art.splash),
				rules_channel: inner.rules_channel.or(art.rules_channel),
			};
			(p.features, p.verification_level)
		});
		let features = features.or(self.features);
		let level = level
			.or(self.verification_level)
			.filter(|level| *level <= model::server_settings::MAX_VERIFICATION_LEVEL);
		let member = self
			.members
			.items
			.iter()
			.chain(&extra)
			.find_map(|m| m.gate(user));
		(self.id.0 != 0 && (features.is_some() || level.is_some() || member.is_some())).then_some(
			GuildGate {
				guild: self.id,
				features,
				level,
				member,
				// A payload that names its features is a whole server object, so absent artwork
				// was removed rather than left out.
				look: features.map(|_| art),
			},
		)
	}
}
fn relevant(gate: &GuildGate) -> bool {
	gate.features
		.is_some_and(|f| f.verification || f.onboarding || f.community)
		|| gate.level.is_some_and(|level| level > 0)
		|| gate.member.is_some_and(|m| m.pending)
}

/// READY: only servers that can gate a member are kept; everything else is implicitly open.
pub fn ready(guilds: &[u8], merged: Option<&[u8]>, user: Id) -> Vec<GuildGate> {
	type Merged = Slots<Lossy<Member, MAX_MEMBERS, true>, MAX_GUILDS>;
	let Ok(guilds) = serde_json::from_slice::<Slots<Guild, MAX_GUILDS>>(guilds) else {
		return Vec::new();
	};
	let mut merged = merged
		.and_then(|bytes| serde_json::from_slice::<Merged>(bytes).ok())
		.filter(|rows| rows.items.len() == guilds.items.len())
		.map(|rows| rows.items)
		.unwrap_or_default()
		.into_iter();
	let mut seen = BTreeSet::new();
	guilds
		.items
		.into_iter()
		.filter_map(|guild| {
			let extra = merged.next().flatten().map(|m| m.items).unwrap_or_default();
			guild?.gate(extra, user)
		})
		.filter(|gate| relevant(gate) && seen.insert(gate.guild))
		.collect()
}
/// GUILD_CREATE and GUILD_UPDATE; a payload without members only refreshes features.
pub fn guild(bytes: &[u8], user: Id) -> Option<GuildGate> {
	decode_gateway::<Guild>(bytes).ok()?.gate(Vec::new(), user)
}
/// GUILD_MEMBER_UPDATE for the current user.
pub fn member(bytes: &[u8], user: Id) -> Option<GuildGate> {
	#[derive(Deserialize)]
	struct Update {
		guild_id: Id,
		#[serde(flatten)]
		member: Member,
	}
	let update = decode::<Update>(bytes).ok()?;
	(update.guild_id.0 != 0)
		.then(|| update.member.gate(user))
		.flatten()
		.map(|member| GuildGate {
			guild: update.guild_id,
			features: None,
			level: None,
			look: None,
			member: Some(member),
		})
}

pub(crate) fn text(value: Option<String>, max: usize) -> Option<String> {
	let value: String = value?
		.chars()
		.filter(|c| !c.is_control() || *c == '\n')
		.take(max)
		.collect();
	let value = value.trim();
	(!value.is_empty()).then(|| value.to_owned())
}
#[derive(Deserialize)]
struct WireField {
	field_type: String,
	#[serde(default, deserialize_with = "null_default")]
	label: String,
	#[serde(default)]
	description: Option<String>,
	#[serde(default)]
	placeholder: Option<String>,
	#[serde(default, deserialize_with = "null_default")]
	values: List<String, { m::MAX_RULES }>,
	#[serde(default, deserialize_with = "null_default")]
	choices: List<String, { m::MAX_CHOICES }>,
	#[serde(default)]
	required: bool,
}
#[derive(Deserialize)]
struct WireVerification {
	#[serde(default)]
	version: Option<String>,
	#[serde(default)]
	description: Option<String>,
	#[serde(default, deserialize_with = "null_default")]
	form_fields: List<WireField, { m::MAX_FIELDS }>,
}
/// `GET /guilds/{id}/member-verification`; no questions means nothing to screen.
pub fn verification(bytes: &[u8]) -> Result<Option<Verification>, DecodeError> {
	if bytes.len() > MAX_FORM_WIRE {
		return Err(DecodeError);
	}
	let wire: WireVerification = decode(bytes)?;
	let fields: Vec<Field> = wire
		.form_fields
		.0
		.into_iter()
		.map(|f| Field {
			kind: match f.field_type.as_str() {
				"TERMS" => FieldKind::Terms,
				"TEXT_INPUT" => FieldKind::TextInput,
				"PARAGRAPH" => FieldKind::Paragraph,
				"MULTIPLE_CHOICE" => FieldKind::MultipleChoice,
				_ => FieldKind::Unknown,
			},
			wire_kind: f.field_type.chars().take(64).collect(),
			label: text(Some(f.label), 300).unwrap_or_default(),
			description: text(f.description, 300),
			placeholder: text(f.placeholder, 300),
			rules: f
				.values
				.0
				.into_iter()
				.filter_map(|r| text(Some(r), 300))
				.collect(),
			choices: f
				.choices
				.0
				.into_iter()
				.map(|c| text(Some(c), 150).unwrap_or_default())
				.collect(),
			required: f.required,
		})
		.collect();
	if fields.is_empty() {
		return Ok(None);
	}
	Ok(Some(Verification {
		version: wire.version.filter(|v| v.len() <= 64),
		description: text(wire.description, 300),
		fields,
	}))
}

#[derive(Deserialize)]
pub(crate) struct WireEmoji {
	#[serde(default)]
	id: Option<Id>,
	#[serde(default)]
	name: Option<String>,
}
impl WireEmoji {
	/// Discord sends an empty object when nothing was picked.
	pub(crate) fn into_model(self) -> Option<ReactionEmoji> {
		let emoji = ReactionEmoji {
			id: self.id.filter(|id| id.0 != 0),
			name: text(self.name, 32),
		};
		emoji.valid().then_some(emoji)
	}
}
#[derive(Deserialize)]
struct WireOption {
	id: Id,
	#[serde(default, deserialize_with = "null_default")]
	title: String,
	#[serde(default)]
	description: Option<String>,
	#[serde(default)]
	emoji: Option<WireEmoji>,
	#[serde(default, deserialize_with = "null_default")]
	role_ids: List<Id, { m::MAX_GRANTS }>,
	#[serde(default, deserialize_with = "null_default")]
	channel_ids: List<Id, { m::MAX_GRANTS }>,
}
#[derive(Deserialize)]
struct WirePrompt {
	id: Id,
	#[serde(default, deserialize_with = "null_default")]
	title: String,
	#[serde(default)]
	single_select: bool,
	#[serde(default)]
	required: bool,
	#[serde(default = "yes")]
	in_onboarding: bool,
	#[serde(default, deserialize_with = "null_default")]
	options: List<WireOption, { m::MAX_OPTIONS }>,
}
fn yes() -> bool {
	true
}
#[derive(Deserialize)]
struct WireOnboarding {
	#[serde(default)]
	enabled: bool,
	#[serde(default, deserialize_with = "null_default")]
	prompts: List<WirePrompt, { m::MAX_PROMPTS }>,
	#[serde(default)]
	responses: Option<List<Id, { m::MAX_RESPONSES }>>,
	#[serde(default, deserialize_with = "null_default")]
	default_channel_ids: List<Id, { m::MAX_DEFAULT_CHANNELS }>,
	/// Question IDs this account has seen, with when.
	#[serde(default)]
	onboarding_prompts_seen: Option<BTreeMap<Id, IgnoredAny>>,
}
/// `GET /guilds/{id}/onboarding`: every question, asked while joining or later; disabled
/// onboarding returns None; enabled onboarding without questions still has default channels.
pub fn onboarding(bytes: &[u8]) -> Result<Option<m::Onboarding>, DecodeError> {
	if bytes.len() > MAX_FORM_WIRE {
		return Err(DecodeError);
	}
	let wire: WireOnboarding = decode(bytes)?;
	if !wire.enabled {
		return Ok(None);
	}
	let seen = wire.onboarding_prompts_seen;
	let prompts: Vec<Prompt> = wire
		.prompts
		.0
		.into_iter()
		.filter(|p| p.id.0 != 0)
		.map(|p| Prompt {
			id: p.id,
			title: text(Some(p.title), 100).unwrap_or_default(),
			single_select: p.single_select,
			required: p.required,
			joining: p.in_onboarding,
			fresh: seen.as_ref().is_some_and(|seen| !seen.contains_key(&p.id)),
			options: p
				.options
				.0
				.into_iter()
				.filter(|o| o.id.0 != 0)
				.map(|o| PromptOption {
					id: o.id,
					title: text(Some(o.title), 50).unwrap_or_default(),
					description: text(o.description, 100),
					emoji: o.emoji.and_then(WireEmoji::into_model),
					roles: o.role_ids.0,
					channels: o.channel_ids.0,
					members: None,
				})
				.collect(),
		})
		.filter(|p| !p.options.is_empty())
		.collect();
	let mut onboarding = m::Onboarding {
		prompts,
		responses_known: wire.responses.is_some(),
		responses: wire.responses.map_or_else(Vec::new, |r| r.0),
		default_channels: wire
			.default_channel_ids
			.0
			.into_iter()
			.collect::<BTreeSet<_>>()
			.into_iter()
			.collect(),
	};
	onboarding.keep_known_responses();
	Ok(Some(onboarding))
}
/// `GET /guilds/{id}/roles/member-counts`, shown as "people in common" beside a chosen answer.
pub fn people_in_common(bytes: &[u8], onboarding: &mut m::Onboarding) -> Result<(), DecodeError> {
	let counts: BTreeMap<Id, u64> = decode(bytes)?;
	for option in onboarding.prompts.iter_mut().flat_map(|p| &mut p.options) {
		option.members = option
			.roles
			.iter()
			.filter_map(|id| counts.get(id))
			.max()
			.copied();
	}
	Ok(())
}

/// `PUT /guilds/{id}/requests/@me` body: every field echoed back with its response.
pub fn join_request_body(form: &Verification, answers: &[Answer]) -> Value {
	let fields: Vec<Value> = form
		.fields
		.iter()
		.zip(answers)
		.map(|(field, answer)| {
			let mut row = Map::new();
			row.insert("field_type".into(), json!(field.wire_kind));
			row.insert("label".into(), json!(field.label));
			row.insert("required".into(), json!(field.required));
			row.insert("description".into(), json!(field.description));
			if !field.rules.is_empty() {
				row.insert("values".into(), json!(field.rules));
			}
			if !field.choices.is_empty() {
				row.insert("choices".into(), json!(field.choices));
			}
			if field.placeholder.is_some() {
				row.insert("placeholder".into(), json!(field.placeholder));
			}
			let response = match answer {
				Answer::Terms(agreed) => json!(agreed),
				Answer::Text(text) if !text.trim().is_empty() => json!(text.trim()),
				Answer::Choice(Some(index)) => json!(index),
				_ => Value::Null,
			};
			row.insert("response".into(), response);
			Value::Object(row)
		})
		.collect();
	json!({ "version": form.version, "form_fields": fields })
}
/// `POST` (joining) or `PUT` (later) `/guilds/{id}/onboarding-responses` body; every shown prompt and option counts as seen.
pub fn onboarding_body(form: &m::Onboarding, chosen: &[Id], now_ms: u64) -> Value {
	let prompts: Map<String, Value> = form
		.prompts
		.iter()
		.map(|p| (p.id.to_string(), json!(now_ms)))
		.collect();
	let options: Map<String, Value> = form
		.prompts
		.iter()
		.flat_map(|p| &p.options)
		.map(|o| (o.id.to_string(), json!(now_ms)))
		.collect();
	json!({
		"onboarding_responses": chosen.iter().map(Id::to_string).collect::<Vec<_>>(),
		"onboarding_prompts_seen": prompts,
		"onboarding_responses_seen": options,
	})
}
/// Partial guild join request returned by the submit call.
pub fn join_request(bytes: &[u8]) -> Result<Outcome, DecodeError> {
	#[derive(Deserialize)]
	struct Request {
		#[serde(default)]
		application_status: Option<String>,
	}
	let request: Request = decode(bytes)?;
	Ok(match request.application_status.as_deref() {
		Some("APPROVED") | None => Outcome::Approved,
		Some("REJECTED") => Outcome::Rejected,
		_ => Outcome::Submitted,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn gates_come_from_properties_and_merged_self_member_rows() {
		let guilds = br#"[
			{"id":"1","properties":{"features":["MEMBER_VERIFICATION_GATE_ENABLED"]}},
			{"id":"2","features":["DISCOVERABLE"]},
			{"id":"3","features":["GUILD_ONBOARDING"]},
			{"id":"4","properties":{"features":[],"verification_level":3}},
			{"id":"5","verification_level":9},
			{"id":"6","properties":{"features":["COMMUNITY"],"home_header":"0123456789abcdef0123456789abcdef","splash":"../x","rules_channel_id":"7"}}
		]"#;
		let merged = br#"[
			[{"user_id":"9","pending":true,"flags":0,"joined_at":"2026-01-01T00:00:00.5+00:00"}],
			[{"user_id":"9","pending":false}],
			[{"user_id":"8","pending":true},{"user_id":"9","flags":2}],
			[{"user_id":"9","joined_at":"yesterday"}],
			[{"user_id":"9"}],
			[]
		]"#;
		let gates = ready(guilds, Some(merged), Id(9));
		// An out-of-range level is unknown, never a gate.
		assert_eq!(gates.len(), 4);
		let look = gates[3].look.unwrap();
		assert_eq!(
			look.home_header.unwrap().to_string(),
			"0123456789abcdef0123456789abcdef"
		);
		assert_eq!((look.splash, look.rules_channel), (None, Some(Id(7))));
		assert_eq!(
			gates[0].member,
			Some(MemberGate {
				pending: true,
				flags: 0,
				joined_at: Some(1_767_225_600),
			})
		);
		assert_eq!(gates[1].member.map(|m| m.flags), Some(2));
		// A malformed join time leaves the row's other gates intact.
		assert_eq!(gates[2].level, Some(3));
		assert_eq!(gates[2].member.map(|m| m.joined_at), Some(None));
		let update = member(
			br#"{"guild_id":"1","user":{"id":"9"},"pending":false}"#,
			Id(9),
		);
		assert_eq!(
			update.and_then(|g| g.member).map(|m| m.pending),
			Some(false)
		);
		assert!(member(br#"{"guild_id":"1","user":{"id":"8"}}"#, Id(9)).is_none());
	}

	#[test]
	fn forms_decode_and_echo_answers() {
		let form = verification(br#"{"version":"2026-01-01T00:00:00+00:00","description":"Hi","form_fields":[{"field_type":"TERMS","label":"Read the rules","values":["Be kind","No spam"],"required":true,"description":null,"automations":null}]}"#).unwrap().unwrap();
		assert_eq!(form.fields[0].kind, FieldKind::Terms);
		assert_eq!(form.fields[0].rules.len(), 2);
		let body = join_request_body(&form, &[Answer::Terms(true)]);
		assert_eq!(body["form_fields"][0]["response"], json!(true));
		assert_eq!(body["version"], json!("2026-01-01T00:00:00+00:00"));
		assert!(
			verification(br#"{"version":null,"form_fields":[]}"#)
				.unwrap()
				.is_none()
		);
		let mut onboarding = onboarding(br#"{"guild_id":"1","enabled":true,"mode":0,"default_channel_ids":["5"],"prompts":[
			{"id":"2","type":0,"title":"Games","single_select":false,"required":true,"in_onboarding":true,"options":[{"id":"3","title":"Chess","description":null,"emoji":{"id":null,"name":"\u265f"},"role_ids":["4"],"channel_ids":[]}]},
			{"id":"6","type":0,"title":"Later","single_select":false,"required":false,"in_onboarding":false,"options":[{"id":"7","title":"X"}]}
		],"responses":["7","99"],"onboarding_prompts_seen":{"2":5}}"#).unwrap().unwrap();
		assert_eq!(onboarding.prompts.len(), 2);
		assert!(onboarding.responses_known);
		assert_eq!(onboarding.default_channels, [Id(5)]);
		// Discord keeps reporting an answer whose option was deleted; sending it back is refused.
		assert_eq!(onboarding.responses, [Id(7)]);
		let chess = &onboarding.prompts[0].options[0];
		assert_eq!(chess.emoji.as_ref().unwrap().name.as_deref(), Some("♟"));
		assert_eq!(chess.roles, [Id(4)]);
		assert!(!onboarding.prompts[0].fresh && onboarding.prompts[1].fresh);
		people_in_common(br#"{"4":12}"#, &mut onboarding).unwrap();
		assert_eq!(onboarding.prompts[0].options[0].members, Some(12));
		let onboarding = onboarding.joining().unwrap();
		assert_eq!(onboarding.prompts.len(), 1);
		assert!(onboarding.responses.is_empty());
		let body = onboarding_body(&onboarding, &[Id(3)], 5);
		assert_eq!(body["onboarding_responses"], json!(["3"]));
		assert_eq!(body["onboarding_responses_seen"]["3"], json!(5));
		assert_eq!(
			join_request(br#"{"application_status":"SUBMITTED"}"#).unwrap(),
			Outcome::Submitted
		);
	}

	#[test]
	fn onboarding_default_channels_and_response_presence_are_bounded() {
		let explicit = onboarding(
			br#"{ "enabled":true, "default_channel_ids":["5","5","7"], "responses":[] }"#,
		)
		.unwrap()
		.unwrap();
		assert_eq!(explicit.default_channels, [Id(5), Id(7)]);
		assert!(
			explicit.responses_known
				&& explicit.responses.is_empty()
				&& explicit.joining().is_none()
		);
		for value in [
			br#"{"enabled":true}"#.as_slice(),
			br#"{"enabled":true,"responses":null}"#.as_slice(),
		] {
			assert!(!onboarding(value).unwrap().unwrap().responses_known);
		}
		assert!(onboarding(br#"{"enabled":true,"default_channel_ids":["0"]}"#).is_err());
		let oversized =
			json!({"enabled":true,"default_channel_ids":vec!["5";m::MAX_DEFAULT_CHANNELS+1]});
		assert!(onboarding(&serde_json::to_vec(&oversized).unwrap()).is_err());
	}
	#[test]
	fn guild_gate_decodes_over_four_mib_payload() {
		let pad = "x".repeat(crate::MAX_WIRE + 1024);
		let payload = format!(
			r#"{{"id":"1","features":["GUILD_ONBOARDING"],"members":[{{"user":{{"id":"9"}},"pending":true,"flags":0}}],"padding":"{pad}"}}"#
		);
		let gate = guild(payload.as_bytes(), Id(9)).expect("gate should decode above MAX_WIRE");
		assert_eq!(gate.guild, Id(1));
		assert_eq!(gate.member.map(|m| m.pending), Some(true));
	}
}
