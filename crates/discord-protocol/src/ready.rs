//! Split READY once, borrowing the large arrays for their independent bounded projections.
use crate::{
	ChannelDto, DecodeError, MAX_GATEWAY_WIRE, MAX_WIRE, Ready, UserDto,
	lossy::{Lossy, Slots, null_default},
	permissions, presence, read_state,
};
use model::account::MAX_ENTRIES;
use model::account::Warnings;
use serde::{
	Deserialize, Deserializer,
	de::{SeqAccess, Visitor},
};
use serde_json::value::RawValue;

#[derive(Deserialize)]
pub struct Envelope<'a> {
	#[serde(default)]
	relationships: Option<crate::relationships::Snapshot>,
	pub user: UserDto,
	pub session_id: String,
	pub resume_gateway_url: String,
	#[serde(default)]
	users: Lossy<UserDto, MAX_ENTRIES, true>,
	#[serde(default, borrow)]
	read_state: Option<&'a RawValue>,
	#[serde(default, borrow)]
	user_guild_settings: Option<&'a RawValue>,
	#[serde(default, borrow)]
	sessions: Option<&'a RawValue>,
	#[serde(default)]
	private_channels: Lossy<ChannelDto, MAX_ENTRIES>,
	#[serde(default = "empty_array", borrow)]
	guilds: &'a RawValue,
	#[serde(default, borrow)]
	merged_members: Option<&'a RawValue>,
	#[serde(default, borrow)]
	presences: Option<&'a RawValue>,
	#[serde(default, borrow)]
	merged_presences: Option<&'a RawValue>,
	#[serde(default, deserialize_with = "text_or_nothing")]
	auth_token: Option<String>,
}
/// Anything but text reads as absent: a malformed optional field must not reject the login.
fn text_or_nothing<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
	#[derive(Deserialize)]
	#[serde(untagged)]
	enum Field {
		Text(String),
		Other(serde::de::IgnoredAny),
	}
	Ok(match Field::deserialize(d)? {
		Field::Text(text) => Some(text),
		Field::Other(_) => None,
	})
}
impl<'a> Envelope<'a> {
	/// The login token the service issued in place of the one that identified (unofficial
	/// `auth_token`, sent to clients that identify with the token-refresh capability). Taken
	/// once, so the text does not outlive the caller's own protected copy.
	pub fn refreshed_token(&mut self) -> Option<String> {
		self.auth_token.take()
	}
	/// Each guild's initial `presences`. For a normal account these include non-offline users
	/// with an open DM, the only bootstrap presence for DM recipients who are not friends
	/// (unofficial). A malformed guild entry is skipped; presence entries are decoded at use.
	pub fn guild_presences(&self) -> Vec<&'a RawValue> {
		#[derive(Deserialize)]
		struct Presences<'a> {
			#[serde(default, borrow)]
			presences: Option<&'a RawValue>,
		}
		serde_json::from_str::<Vec<&'a RawValue>>(self.guilds.get())
			.unwrap_or_default()
			.into_iter()
			.filter_map(|guild| {
				serde_json::from_str::<Presences<'a>>(guild.get())
					.ok()?
					.presences
			})
			.collect()
	}
}
pub(crate) fn empty_array() -> &'static RawValue {
	serde_json::from_str("[]").expect("constant JSON array")
}
pub fn decode(bytes: &[u8]) -> Result<Envelope<'_>, DecodeError> {
	if bytes.len() > MAX_GATEWAY_WIRE {
		return Err(DecodeError);
	}
	serde_json::from_slice(bytes).map_err(|_| DecodeError)
}
impl Envelope<'_> {
	pub fn permissions(&self) -> Result<model::permissions::Snapshot, DecodeError> {
		permissions::ready_fields(
			self.guilds.get().as_bytes(),
			self.merged_members.map(|m| m.get().as_bytes()),
			self.user.id,
		)
	}
	/// Rules screening and onboarding gates; unreadable rows only leave a server ungated.
	pub fn onboarding(&self) -> Vec<model::onboarding::GuildGate> {
		crate::onboarding::ready(
			self.guilds.get().as_bytes(),
			self.merged_members.map(|m| m.get().as_bytes()),
			self.user.id,
		)
	}
	pub fn navigation(self) -> Result<(Ready, Warnings), DecodeError> {
		let mut warnings = Warnings::default();
		let guilds: Guilds = crate::decode_gateway(self.guilds.get().as_bytes())?;
		warnings.emojis = guilds.emojis;
		warnings.stickers = guilds.stickers;
		let skipped = guilds.skipped
			|| self.users.skipped
			|| self.private_channels.skipped
			|| self.relationships.as_ref().is_some_and(|r| r.1);
		let read_state = optional(self.read_state, &mut warnings.read_state);
		let user_guild_settings = optional(self.user_guild_settings, &mut warnings.notifications)
			.filter(|settings: &crate::notifications::Snapshot| {
				let entries = match settings {
					crate::notifications::Snapshot::Versioned { entries, .. }
					| crate::notifications::Snapshot::Legacy(entries) => entries,
				};
				let count = entries.len()
					+ entries
						.iter()
						.map(|entry| {
							entry
								.channel_overrides
								.as_ref()
								.map_or(0, |overrides| overrides.0.len())
						})
						.sum::<usize>();
				let valid = count <= model::account::MAX_ENTRIES;
				warnings.notifications |= !valid;
				valid
			});
		let sessions = optional(self.sessions, &mut warnings.sessions);
		let presences = checked_presences(self.presences, &mut warnings.presence);
		let merged_presences =
			checked_merged_presences(self.merged_presences, &mut warnings.presence);
		// With deduplicated users (unofficial `DEDUPE_USER_OBJECTS`), a conversation lists
		// `recipient_ids` and the profiles are in `users`. An ID without a profile is dropped.
		let mut private_channels = self.private_channels.items;
		if private_channels
			.iter()
			.any(|channel| channel.recipients.is_empty() && !channel.recipient_ids.is_empty())
		{
			let users: std::collections::HashMap<_, _> = self
				.users
				.items
				.iter()
				.map(|user| (user.id, user))
				.collect();
			for channel in &mut private_channels {
				if channel.recipients.is_empty() {
					channel.recipients = channel
						.recipient_ids
						.iter()
						.filter_map(|id| users.get(id).copied().cloned())
						.collect();
				}
			}
		}
		Ok((
			Ready {
				relationships: self.relationships,
				user: self.user,
				session_id: self.session_id,
				resume_gateway_url: self.resume_gateway_url,
				users: self.users.items,
				read_state,
				user_guild_settings,
				sessions,
				private_channels,
				guilds: guilds.items,
				presences,
				merged_presences,
				skipped,
				thread_changes: Vec::new(),
			},
			warnings,
		))
	}
}

/// Redacted first failing READY decode stage, for a user-copyable login report.
pub fn diagnose(bytes: &[u8]) -> String {
	if bytes.len() > MAX_GATEWAY_WIRE {
		return format!(
			"READY is {} bytes; limit is {MAX_GATEWAY_WIRE}",
			bytes.len()
		);
	}
	if let Some(cause) = crate::diagnostics::trace::<Envelope<'_>>("", bytes) {
		return cause;
	}
	let Ok(envelope) = decode(bytes) else {
		return "READY envelope could not be decoded".into();
	};
	if let Some(cause) =
		crate::diagnostics::trace::<Guilds>("guilds", envelope.guilds.get().as_bytes())
	{
		return cause;
	}
	if envelope.permissions().is_err() {
		return crate::permissions::diagnose_ready_fields(
			envelope.guilds.get().as_bytes(),
			envelope.merged_members.map(|m| m.get().as_bytes()),
			envelope.user.id,
		);
	}
	"READY decoded; a later size or consistency check failed".into()
}
/// Redacted first failing READY_SUPPLEMENTAL decode stage.
pub fn diagnose_supplemental(bytes: &[u8]) -> String {
	if bytes.len() > MAX_GATEWAY_WIRE {
		return format!(
			"READY_SUPPLEMENTAL is {} bytes; limit is {MAX_GATEWAY_WIRE}",
			bytes.len()
		);
	}
	if let Some(cause) = crate::diagnostics::trace::<Supplemental<'_>>("", bytes) {
		return cause;
	}
	let Ok(raw) = serde_json::from_slice::<Supplemental<'_>>(bytes) else {
		return "READY_SUPPLEMENTAL could not be decoded".into();
	};
	crate::diagnostics::trace::<Guilds>("guilds", raw.guilds.get().as_bytes())
		.unwrap_or_else(|| "READY_SUPPLEMENTAL decoded; a later consistency check failed".into())
}
#[derive(Deserialize)]
struct Supplemental<'a> {
	#[serde(default = "empty_array", borrow)]
	guilds: &'a RawValue,
	#[serde(default)]
	merged_members: Slots<Lossy<crate::VoiceMemberDto, MAX_ENTRIES, true>, MAX_ENTRIES>,
	#[serde(default, borrow)]
	presences: Option<&'a RawValue>,
	#[serde(default, borrow)]
	merged_presences: Option<&'a RawValue>,
}
/// Supplemental optional metadata cannot invalidate an already accepted account snapshot.
pub fn supplemental(bytes: &[u8]) -> Result<(crate::ReadySupplemental, Warnings), DecodeError> {
	if bytes.len() > MAX_GATEWAY_WIRE {
		return Err(DecodeError);
	}
	let raw: Supplemental<'_> = serde_json::from_slice(bytes).map_err(|_| DecodeError)?;
	let guilds: Guilds = crate::decode_gateway(raw.guilds.get().as_bytes())?;
	// `merged_members` is index-aligned with `guilds`: drop the rows of skipped guilds too.
	let mut entries = raw
		.merged_members
		.items
		.iter()
		.any(|row| row.as_ref().is_none_or(|r| r.skipped));
	let mut merged_members: Vec<_> = raw
		.merged_members
		.items
		.into_iter()
		.map(|row| row.map(|row| row.items).unwrap_or_default())
		.collect();
	for &index in guilds.dropped.iter().rev() {
		if index < merged_members.len() {
			merged_members.remove(index);
		}
	}
	entries |= guilds.skipped;
	let mut warnings = Warnings {
		emojis: guilds.emojis,
		stickers: guilds.stickers,
		entries,
		..Warnings::default()
	};
	let presences = checked_presences(raw.presences, &mut warnings.presence);
	let merged_presences = checked_merged_presences(raw.merged_presences, &mut warnings.presence);
	Ok((
		crate::ReadySupplemental {
			guilds: guilds.items,
			merged_members,
			presences,
			merged_presences,
		},
		warnings,
	))
}

fn checked_merged_presences(
	raw: Option<&RawValue>,
	warning: &mut bool,
) -> Option<presence::MergedPresences> {
	#[derive(Deserialize)]
	struct Merged<'a> {
		#[serde(default, borrow)]
		friends: Option<&'a RawValue>,
		#[serde(default, borrow)]
		guilds: Option<&'a RawValue>,
	}
	optional::<Merged<'_>>(raw, warning).map(|merged| presence::MergedPresences {
		friends: checked_presences(merged.friends, warning),
		guilds: checked_guild_presences(merged.guilds, warning),
	})
}

/// Guild presence lists are only a fallback, so a malformed entry is skipped at use rather
/// than discarding the rest; the outer shape must still be a list of lists.
fn checked_guild_presences(raw: Option<&RawValue>, warning: &mut bool) -> Option<Box<RawValue>> {
	let raw = raw?;
	if serde_json::from_str::<Vec<Vec<&RawValue>>>(raw.get()).is_ok() {
		Some(raw.to_owned())
	} else {
		*warning = true;
		None
	}
}

fn optional<'a, T: Deserialize<'a>>(raw: Option<&'a RawValue>, warning: &mut bool) -> Option<T> {
	raw.and_then(|raw| match serde_json::from_str(raw.get()) {
		Ok(value) => Some(value),
		Err(_) => {
			*warning = true;
			None
		}
	})
}

fn checked_presences(raw: Option<&RawValue>, warning: &mut bool) -> Option<Box<RawValue>> {
	raw.and_then(|raw| {
		let valid = serde_json::from_str::<presence::Friends<'_>>(raw.get()).is_ok_and(|friends| {
			friends
				.0
				.iter()
				.all(|friend| presence::decode(friend.get().as_bytes()).is_ok())
		});
		if valid {
			Some(raw.to_owned())
		} else {
			*warning = true;
			None
		}
	})
}

// Only READY tolerates unavailable optional catalogs. Ordinary guild responses remain strict.
#[derive(Deserialize)]
struct Guild<'a> {
	#[serde(default)]
	default_message_notifications: model::Patch<u8>,
	#[serde(default, borrow)]
	stickers: Option<&'a RawValue>,
	id: model::Id,
	#[serde(default, borrow)]
	emojis: Option<&'a RawValue>,
	#[serde(default)]
	properties: Option<crate::GuildProperties>,
	#[serde(default)]
	icon: Option<String>,
	#[serde(default)]
	banner: Option<String>,
	#[serde(default, deserialize_with = "crate::lossy::bounded_u8_flat")]
	premium_tier: model::Patch<u8>,
	#[serde(default, deserialize_with = "crate::lossy::bounded_u32_flat")]
	premium_subscription_count: model::Patch<u32>,
	#[serde(default, deserialize_with = "crate::lossy::lenient_bool_flat")]
	premium_progress_bar_enabled: model::Patch<bool>,
	#[serde(default, deserialize_with = "null_default")]
	name: String,
	#[serde(default)]
	channels: Lossy<ChannelDto, MAX_ENTRIES>,
	#[serde(default)]
	threads: Lossy<ChannelDto, MAX_ENTRIES>,
	#[serde(default)]
	roles: Lossy<crate::RoleDto, MAX_ENTRIES>,
	#[serde(default)]
	voice_states: Lossy<crate::VoiceStateDto, MAX_ENTRIES, true>,
	#[serde(default)]
	members: Lossy<crate::VoiceMemberDto, MAX_ENTRIES, true>,
	#[serde(default)]
	stage_instances: Lossy<crate::StageInstanceDto, MAX_ENTRIES, true>,
}
#[derive(Default)]
struct Guilds {
	items: Vec<crate::GuildDto>,
	emojis: bool,
	stickers: bool,
	/// Anything inside a guild, or a whole guild, was dropped.
	skipped: bool,
	/// Array positions of guilds that could not be decoded at all.
	dropped: Vec<usize>,
}
impl<'de> Deserialize<'de> for Guilds {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		struct GuildVisitor;
		impl<'de> Visitor<'de> for GuildVisitor {
			type Value = Guilds;
			fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
				f.write_str("bounded READY guilds")
			}
			fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Guilds, A::Error> {
				let mut out = Guilds::default();
				let mut unavailable = false;
				let mut stickers_unavailable = false;
				let mut entries = 0usize;
				let mut index = 0;
				while let Some(raw) = seq.next_element::<&'de RawValue>()? {
					index += 1;
					let Ok(guild) = serde_json::from_str::<Guild<'de>>(raw.get()) else {
						out.skipped = true;
						out.dropped.push(index - 1);
						continue;
					};
					out.skipped |= guild.channels.skipped
						|| guild.threads.skipped
						|| guild.roles.skipped
						|| guild.voice_states.skipped
						|| guild.members.skipped
						|| guild.stage_instances.skipped;
					entries += 1 + guild.channels.items.len() + guild.threads.items.len();
					if entries > model::account::MAX_ENTRIES {
						return Err(serde::de::Error::custom(
							"Account navigation capacity exceeded",
						));
					}
					out.items.push(crate::GuildDto {
						unavailable: None,
						default_message_notifications: guild.default_message_notifications,
						id: guild.id,
						emojis: optional(guild.emojis, &mut unavailable),
						properties: guild.properties,
						icon: guild.icon,
						banner: guild.banner,
						premium_tier: guild.premium_tier,
						premium_subscription_count: guild.premium_subscription_count,
						premium_progress_bar_enabled: guild.premium_progress_bar_enabled,
						name: guild.name,
						channels: guild.channels.items,
						stickers: optional::<crate::stickers::Catalog>(
							guild.stickers,
							&mut stickers_unavailable,
						)
						.and_then(|catalog| {
							match crate::stickers::guild_catalog(catalog.0, guild.id) {
								Ok(stickers) => Some(model::StickerList(stickers)),
								Err(_) => {
									stickers_unavailable = true;
									None
								}
							}
						}),
						threads: guild.threads.items,
						roles: guild.roles.items,
						voice_states: guild.voice_states.items,
						members: guild.members.items,
						stage_instances: guild.stage_instances.items,
					});
				}
				out.emojis = unavailable;
				out.stickers = stickers_unavailable;
				Ok(out)
			}
		}
		d.deserialize_seq(GuildVisitor)
	}
}

/// PASSIVE_UPDATE_V2 has independent voice, permission and read-state projections.
#[derive(Deserialize)]
pub struct PassiveEnvelope<'a> {
	#[serde(default)]
	guild_id: Option<model::Id>,
	#[serde(default)]
	updated_voice_states: Vec<crate::VoiceStateDto>,
	#[serde(default)]
	removed_voice_states: Vec<model::Id>,
	#[serde(default, deserialize_with = "read_state::account_entries")]
	updated_channels: Vec<read_state::LatestChannel>,
	#[serde(default = "empty_array", borrow)]
	updated_members: &'a RawValue,
}
pub fn passive(bytes: &[u8]) -> Result<PassiveEnvelope<'_>, DecodeError> {
	if bytes.len() > MAX_WIRE {
		return Err(DecodeError);
	}
	serde_json::from_slice(bytes).map_err(|_| DecodeError)
}
impl PassiveEnvelope<'_> {
	pub fn permissions(
		&self,
		user: model::Id,
	) -> Result<Option<permissions::MemberUpdate>, DecodeError> {
		permissions::passive_fields(self.guild_id, self.updated_members.get().as_bytes(), user)
	}
	pub fn voice(self) -> Result<crate::PassiveVoiceUpdate, DecodeError> {
		Ok(crate::PassiveVoiceUpdate {
			guild_id: self.guild_id,
			updated_voice_states: self.updated_voice_states,
			removed_voice_states: self.removed_voice_states,
			updated_members: crate::decode(self.updated_members.get().as_bytes())?,
			updated_channels: self.updated_channels,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use model::Id;
	use serde_json::json;

	fn fixture() -> serde_json::Value {
		json!({"user":{"id":"9","username":"Synthetic"},"session_id":"synthetic","resume_gateway_url":"wss://gateway.discord.gg/","guilds":[{"id":"1","owner_id":"9","name":"Synthetic","roles":[],"channels":[{"id":"2","type":0,"name":"general","permission_overwrites":[]}]}]})
	}

	#[test]
	fn ready_guilds_survive_malformed_boost_fields() {
		// Raw literals (not json!): `1e400` cannot round-trip through Value.
		for (guild, tier, count) in [
			(
				br#"{"id":"1","name":"Synthetic","premium_tier":3,"premium_subscription_count":18,"premium_progress_bar_enabled":1e400,"roles":[],"channels":[{"id":"2","type":0,"name":"general","permission_overwrites":[]}]}"# as &[u8],
				Some(3),
				Some(18),
			),
			(
				br#"{"id":"1","name":"Synthetic","premium_tier":256,"premium_subscription_count":4294967296,"premium_progress_bar_enabled":"yes","roles":[],"channels":[{"id":"2","type":0,"name":"general","permission_overwrites":[]}]}"# as &[u8],
				None,
				None,
			),
		] {
			let payload = format!(
				"{{\"user\":{{\"id\":\"9\",\"username\":\"Synthetic\"}},\"session_id\":\"synthetic\",\"resume_gateway_url\":\"wss://gateway.discord.gg/\",\"guilds\":[{}]}}",
				std::str::from_utf8(guild).unwrap()
			);
			let (mut ready, _) = decode(payload.as_bytes()).unwrap().navigation().unwrap();
			let (guilds, channels) = ready.navigation().unwrap();
			assert_eq!(guilds.len(), 1, "guild must survive malformed boost fields");
			assert_eq!(channels.len(), 1, "guild channels must survive");
			assert_eq!(guilds[0].premium_tier, tier);
			assert_eq!(guilds[0].premium_subscription_count, count);
			assert_eq!(guilds[0].premium_progress_bar_enabled, None);
		}
		// Nested malformed values decode as Patch::Null (clear), guild survives.
		let payload = br#"{"user":{"id":"9","username":"Synthetic"},"session_id":"synthetic","resume_gateway_url":"wss://gateway.discord.gg/","guilds":[{"id":"1","name":"Synthetic","premium_tier":3,"premium_subscription_count":18,"premium_progress_bar_enabled":true,"properties":{"premium_tier":1e400,"premium_subscription_count":"many","premium_progress_bar_enabled":1},"roles":[],"channels":[{"id":"2","type":0,"name":"general","permission_overwrites":[]}]}]}"#;
		let (mut ready, _) = decode(payload).unwrap().navigation().unwrap();
		let (guilds, channels) = ready.navigation().unwrap();
		assert_eq!(guilds.len(), 1);
		assert_eq!(channels.len(), 1);
		assert_eq!(guilds[0].premium_tier, None);
		assert_eq!(guilds[0].premium_subscription_count, None);
		assert_eq!(guilds[0].premium_progress_bar_enabled, None);
		// Nested explicit null still clears a valid flat value.
		let payload = br#"{"user":{"id":"9","username":"Synthetic"},"session_id":"synthetic","resume_gateway_url":"wss://gateway.discord.gg/","guilds":[{"id":"1","name":"Synthetic","premium_tier":3,"properties":{"premium_tier":null},"roles":[],"channels":[{"id":"2","type":0,"name":"general","permission_overwrites":[]}]}]}"#;
		let (mut ready, _) = decode(payload).unwrap().navigation().unwrap();
		let (guilds, _) = ready.navigation().unwrap();
		assert_eq!(guilds[0].premium_tier, None);
	}

	#[test]
	fn flat_invalid_boost_updates_keep_stored_values() {
		// GUILD_UPDATE (GuildPatchDto manual decode): in-type but out-of-range
		// flat values and malformed values map to Absent (keep), while explicit
		// flat null still clears. Nested properties keep the clearing (Null)
		// semantics via the GuildDto resolution below.
		for (payload, tier, count, bar) in [
			(
				br#"{"id":"1","premium_tier":9}"# as &[u8],
				model::Patch::Absent,
				model::Patch::Absent,
				model::Patch::Absent,
			),
			(
				br#"{"id":"1","premium_tier":256,"premium_subscription_count":2000000,"premium_progress_bar_enabled":"yes"}"# as &[u8],
				model::Patch::Absent,
				model::Patch::Absent,
				model::Patch::Absent,
			),
			(
				br#"{"id":"1","premium_tier":null}"# as &[u8],
				model::Patch::Null,
				model::Patch::Absent,
				model::Patch::Absent,
			),
			(
				br#"{"id":"1","premium_tier":2,"premium_subscription_count":7,"premium_progress_bar_enabled":true}"# as &[u8],
				model::Patch::Value(2),
				model::Patch::Value(7),
				model::Patch::Value(true),
			),
		] {
			let patch = crate::decode::<crate::GuildPatchDto>(payload).unwrap().into_model();
			assert_eq!(patch.premium_tier, tier);
			assert_eq!(patch.premium_subscription_count, count);
			assert_eq!(patch.premium_progress_bar_enabled, bar);
		}
		// Overflowing literals degrade per-field: the patch (and a valid sibling
		// name change) survives with the boost fields kept (Absent).
		let patch = crate::decode::<crate::GuildPatchDto>(
			br#"{"id":"1","name":"Renamed","premium_tier":1e400,"premium_subscription_count":1e400,"premium_progress_bar_enabled":1e400}"#,
		)
		.unwrap()
		.into_model();
		assert_eq!(patch.name, model::Patch::Value("Renamed".into()));
		assert_eq!(patch.premium_tier, model::Patch::Absent);
		assert_eq!(patch.premium_subscription_count, model::Patch::Absent);
		assert_eq!(patch.premium_progress_bar_enabled, model::Patch::Absent);
		// GUILD_CREATE resolution (GuildDto): flat out-of-range keeps (Absent),
		// nested out-of-range / null clears (Null).
		let flat: crate::GuildDto =
			crate::decode(br#"{"id":"1","premium_tier":9,"premium_subscription_count":2000000}"#)
				.unwrap();
		assert_eq!(flat.premium_tier_patch(), model::Patch::Absent);
		assert_eq!(
			flat.premium_subscription_count_patch(),
			model::Patch::Absent
		);
		let nested: crate::GuildDto = crate::decode(
			br#"{"id":"1","premium_tier":3,"properties":{"premium_tier":9,"premium_subscription_count":2000000}}"#,
		)
		.unwrap();
		assert_eq!(nested.premium_tier_patch(), model::Patch::Null);
		assert_eq!(
			nested.premium_subscription_count_patch(),
			model::Patch::Null
		);
		// Explicit flat null clears on the GUILD_CREATE path too; absent keys
		// and malformed flat values keep (Absent). Nested precedence unchanged.
		let flat_null: crate::GuildDto = crate::decode(
			br#"{"id":"1","premium_tier":null,"premium_subscription_count":null,"premium_progress_bar_enabled":null}"#,
		)
		.unwrap();
		assert_eq!(flat_null.premium_tier_patch(), model::Patch::Null);
		assert_eq!(
			flat_null.premium_subscription_count_patch(),
			model::Patch::Null
		);
		assert_eq!(
			flat_null.premium_progress_bar_enabled_patch(),
			model::Patch::Null
		);
		let flat_absent: crate::GuildDto = crate::decode(br#"{"id":"1"}"#).unwrap();
		assert_eq!(flat_absent.premium_tier_patch(), model::Patch::Absent);
		assert_eq!(
			flat_absent.premium_subscription_count_patch(),
			model::Patch::Absent
		);
		assert_eq!(
			flat_absent.premium_progress_bar_enabled_patch(),
			model::Patch::Absent
		);
		let flat_bad: crate::GuildDto = crate::decode(
			br#"{"id":"1","premium_tier":"high","premium_subscription_count":1e400,"premium_progress_bar_enabled":1}"#,
		)
		.unwrap();
		assert_eq!(flat_bad.premium_tier_patch(), model::Patch::Absent);
		assert_eq!(
			flat_bad.premium_subscription_count_patch(),
			model::Patch::Absent
		);
		assert_eq!(
			flat_bad.premium_progress_bar_enabled_patch(),
			model::Patch::Absent
		);
	}

	#[test]
	fn guild_presences_are_borrowed_per_guild_and_tolerate_missing_lists() {
		let mut payload = fixture();
		payload["guilds"][0]["presences"] = json!([{"user":{"id":"31"},"status":"idle"}]);
		let guilds = payload["guilds"].as_array_mut().unwrap();
		guilds.push(json!({"id":"2"}));
		// One malformed guild entry must not discard the other guilds' lists.
		guilds.insert(0, json!("not a guild"));
		guilds.push(json!(7));
		let bytes = serde_json::to_vec(&payload).unwrap();
		let presences = decode(&bytes).unwrap().guild_presences();
		assert_eq!(presences.len(), 1);
		let update = crate::presence::decode(
			serde_json::from_str::<Vec<&RawValue>>(presences[0].get()).unwrap()[0]
				.get()
				.as_bytes(),
		)
		.unwrap();
		assert_eq!(update.user, model::Id(31));
		payload["guilds"] = json!({"not":"a list"});
		let bytes = serde_json::to_vec(&payload).unwrap();
		assert!(decode(&bytes).is_err() || decode(&bytes).unwrap().guild_presences().is_empty());
	}
	#[test]
	fn guild_notification_defaults_survive_flat_nested_and_patch_payloads() {
		for (flat, nested, expected) in [
			(json!(0), None, Some(0)),
			(json!(1), None, Some(1)),
			(json!(null), None, None),
			(json!(8), None, None),
			(json!(0), Some(json!(1)), Some(1)),
			(json!(0), Some(json!(null)), None),
			(json!(0), Some(json!(8)), None),
		] {
			let mut payload = fixture();
			payload["guilds"][0]["default_message_notifications"] = flat;
			if let Some(value) = nested {
				payload["guilds"][0]["properties"] = json!({"default_message_notifications":value});
			}
			let bytes = serde_json::to_vec(&payload).unwrap();
			let (mut ready, _) = decode(&bytes).unwrap().navigation().unwrap();
			assert_eq!(ready.guilds[0].default_notification_level(), expected);
			assert_eq!(
				ready.navigation().unwrap().0[0].default_message_notifications,
				expected
			);
		}
		let guild: crate::GuildDto = crate::decode(br#"{"id":"1"}"#).unwrap();
		assert_eq!(guild.default_notification_patch(), model::Patch::Absent);
		let guild: crate::GuildDto =
			crate::decode(br#"{"id":"1","default_message_notifications":null}"#).unwrap();
		assert_eq!(guild.default_notification_patch(), model::Patch::Null);
		let guild: crate::GuildDto =
			crate::decode(br#"{"id":"1","default_message_notifications":8}"#).unwrap();
		assert_eq!(guild.default_notification_patch(), model::Patch::Null);
		let absent: crate::GuildPatchDto = crate::decode(br#"{"id":"1"}"#).unwrap();
		assert_eq!(
			absent.into_model().default_message_notifications,
			model::Patch::Absent
		);
		let changed: crate::GuildPatchDto =
			crate::decode(br#"{"id":"1","default_message_notifications":1}"#).unwrap();
		assert_eq!(
			changed.into_model().default_message_notifications,
			model::Patch::Value(1)
		);
		let cleared: crate::GuildPatchDto =
			crate::decode(br#"{"id":"1","default_message_notifications":null}"#).unwrap();
		assert_eq!(
			cleared.into_model().default_message_notifications,
			model::Patch::Null
		);
	}

	#[test]
	fn diagnosis_names_the_failing_field_without_account_values() {
		{
			let mut payload = fixture();
			payload["user"]["username"] = json!(42);
			let bytes = serde_json::to_vec(&payload).unwrap();
			assert!(decode(&bytes).is_err());
			assert_eq!(
				diagnose(&bytes),
				"user.username: invalid type: integer `…`, expected a string"
			);
			assert_eq!(
				diagnose(&serde_json::to_vec(&fixture()).unwrap()),
				"READY decoded; a later size or consistency check failed"
			);
		}
		{
			let mut payload = fixture();
			payload["guilds"][0]["roles"] = json!([{"id":"1","permissions":"invalid"}]);
			let bytes = serde_json::to_vec(&payload).unwrap();
			let permissions = decode(&bytes).unwrap().permissions().unwrap();
			assert!(
				permissions.guilds[0].roles.is_none(),
				"Unreadable roles stay unknown"
			);
			for fault in [
				json!({"id":"1","channels":[{"id":"2","type":0},{"id":"2","type":0}]}),
				json!({"id":"1","channels":[{"id":"2","guild_id":"3","type":0}]}),
				json!({"id":"1","voice_states":[{"user_id":false}]}),
			] {
				let mut payload = fixture();
				payload["guilds"] = json!([fault]);
				let bytes = serde_json::to_vec(&payload).unwrap();
				let (mut ready, _) = decode(&bytes).unwrap().navigation().unwrap();
				let (guilds, channels) = ready.navigation().unwrap();
				assert!(ready.skipped && guilds.len() == 1 && channels.len() <= 1);
			}
			let mut payload = fixture();
			payload["user"]["username"] = json!(null);
			let bytes = serde_json::to_vec(&payload).unwrap();
			assert!(decode(&bytes).is_err(), "Our own identity stays required");
			assert!(diagnose(&bytes).starts_with("user.username: invalid type: null"));
			for count in [model::account::MAX_ENTRIES - 1, model::account::MAX_ENTRIES] {
				let mut ready: Ready =
					crate::decode(&serde_json::to_vec(&fixture()).unwrap()).unwrap();
				ready.guilds[0].channels = (0..count)
					.map(|index| ChannelDto {
						user_limit: 0,
						bitrate: 0,
						topic: None,
						rate_limit_per_user: 0,
						id: Id(index as u64 + 100),
						guild_id: Some(Id(1)),
						name: None,
						kind: 0,
						icon: None,
						flags: 1 << 17,
						last_message_id: None,
						parent_id: None,
						position: 0,
						recipients: Vec::new(),
						recipient_ids: Vec::new(),
						owner_id: None,
						permission_overwrites: None,
						message_count: None,
						is_message_request: false,
						is_spam: false,
						available_tags: None,
						applied_tags: None,
						default_reaction_emoji: None,
						default_forum_layout: None,
						default_sort_order: None,
						default_tag_setting: None,
						member: None,
						thread_metadata: None,
					})
					.collect();
				assert_eq!(
					ready.navigation().is_ok(),
					count < model::account::MAX_ENTRIES
				);
			}
		}
	}

	#[test]
	fn malformed_entries_are_dropped_instead_of_rejecting_login() {
		{
			let mut payload = fixture();
			let channel = payload["guilds"][0]["channels"][0].clone();
			let mut nulls = channel.clone();
			for key in [
				"position",
				"flags",
				"recipients",
				"is_spam",
				"is_message_request",
			] {
				nulls[key] = json!(null);
			}
			let mut bad = channel.clone();
			bad["id"] = json!("20");
			bad["type"] = json!("text");
			payload["guilds"][0]["channels"] = json!([nulls, bad]);
			payload["guilds"][0]["name"] = json!(null);
			payload["guilds"]
				.as_array_mut()
				.unwrap()
				.push(json!({"id": false}));
			payload["private_channels"] =
				json!([{"id":"30","type":1,"recipients":[{"id":"31","username":null}]},{"id":"x"}]);
			payload["relationships"] = json!([{"id":"31","type":1,"user_ignored":null},{"type":1}]);
			// The deduplicated form names recipients by ID; one without a profile is dropped.
			payload["private_channels"]
				.as_array_mut()
				.unwrap()
				.push(json!({"id":"32","type":1,"recipient_ids":["33","34",false]}));
			payload["users"] = json!([{"id":"33","username":"Synthetic recipient"}]);
			payload["auth_token"] = json!(7);
			let bytes = serde_json::to_vec(&payload).unwrap();
			let mut envelope = decode(&bytes).unwrap();
			assert!(envelope.refreshed_token().is_none());
			assert!(envelope.permissions().is_ok());
			let (mut ready, _) = envelope.navigation().unwrap();
			assert!(ready.skipped);
			assert_eq!(ready.relationships.as_ref().unwrap().0.len(), 1);
			let (guilds, channels) = ready.navigation().unwrap();
			assert_eq!(guilds.len(), 1);
			assert!(channels.iter().any(|c| c.id == model::Id(30)));
			assert!(!channels.iter().any(|c| c.id == model::Id(20)));
			let direct = channels.iter().find(|c| c.id == model::Id(32)).unwrap();
			assert_eq!(
				direct.recipients.iter().map(|u| u.id).collect::<Vec<_>>(),
				[model::Id(33)]
			);
			payload["auth_token"] = json!("synthetic-replacement");
			let bytes = serde_json::to_vec(&payload).unwrap();
			assert_eq!(
				decode(&bytes).unwrap().refreshed_token().as_deref(),
				Some("synthetic-replacement")
			);
		}
		{
			let mut payload = fixture();
			payload["read_state"] = json!({"entries":[{"id":"2","last_message_id":true}]});
			payload["user_guild_settings"] =
				json!({"entries":[{"guild_id":"1","muted":"invalid"}]});
			payload["sessions"] = json!([{"status":false}]);
			payload["presences"] = json!([{"user_id":"3","activities":false}]);
			payload["merged_presences"] = json!({"friends":false});
			payload["guilds"][0]["emojis"] = json!([{"id":"4","name":"invalid emoji name"}]);
			payload["guilds"]
				.as_array_mut()
				.unwrap()
				.push(json!({"id":"5","emojis":[]}));
			let bytes = serde_json::to_vec(&payload).unwrap();
			let envelope = decode(&bytes).unwrap();
			assert_eq!(envelope.permissions().unwrap().channels.len(), 1);
			let (mut ready, warnings) = envelope.navigation().unwrap();
			assert_eq!(
				warnings,
				Warnings {
					read_state: true,
					notifications: true,
					sessions: true,
					presence: true,
					emojis: true,
					stickers: false,
					entries: false,
				}
			);
			assert!(
				ready.read_state.is_none()
					&& ready.user_guild_settings.is_none()
					&& ready.sessions.is_none()
			);
			assert!(ready.presences.is_none());
			assert!(ready.merged_presences.unwrap().friends.is_none());
			ready.merged_presences = None;
			let (guilds, channels) = ready.navigation().unwrap();
			assert_eq!(channels.len(), 1);
			assert!(guilds[0].emojis.is_none());
			assert_eq!(guilds[1].emojis, Some(vec![]));
			assert!(
				crate::decode::<crate::GuildDto>(
					&serde_json::to_vec(&payload["guilds"][0]).unwrap()
				)
				.is_err()
			);
			let supplemental_payload =
				json!({"guilds":[payload["guilds"][0].clone()],"merged_presences":false});
			let (extra, warnings) =
				supplemental(&serde_json::to_vec(&supplemental_payload).unwrap()).unwrap();
			assert!(warnings.emojis && warnings.presence);
			assert_eq!(extra.guilds.len(), 1);
			assert!(extra.guilds[0].emojis.is_none() && extra.merged_presences.is_none());
			let (extra, warnings) =
				supplemental(br#"{"guilds":[{"id":"1","voice_states":[{"user_id":false}]}]}"#)
					.unwrap();
			assert!(warnings.entries && extra.guilds[0].voice_states.is_empty());
		}
		{
			for stickers in [
				json!(true),
				json!([{"id":"4","name":null,"format_type":1}]),
				json!([{"id":"4","name":"Wave","format_type":1,"guild_id":"8"}]),
				json!([{"id":"4","name":"Wave","format_type":1,"pack_id":"8"}]),
			] {
				let mut payload = fixture();
				payload["guilds"][0]["stickers"] = stickers;
				let bytes = serde_json::to_vec(&payload).unwrap();
				let (mut ready, warnings) = decode(&bytes).unwrap().navigation().unwrap();
				assert!(warnings.stickers);
				assert!(!warnings.emojis);
				let (guilds, channels) = ready.navigation().unwrap();
				assert_eq!(channels.len(), 1);
				assert!(guilds[0].stickers.is_none());
			}
			let mut payload = fixture();
			payload["guilds"][0]["stickers"] = json!([{"id":"4","name":"Wave","format_type":1}]);
			let bytes = serde_json::to_vec(&payload).unwrap();
			let (mut ready, warnings) = decode(&bytes).unwrap().navigation().unwrap();
			assert!(!warnings.stickers);
			assert_eq!(
				ready.navigation().unwrap().0[0].stickers.as_ref().unwrap()[0].guild_id,
				Some(Id(1))
			);
		}
	}

	#[test]
	fn large_accounts_cross_old_navigation_permission_and_read_limits() {
		{
			for guild_count in [70, 96, 200] {
				let mut payload = fixture();
				payload["guilds"] = json!((1..=guild_count).map(|guild| json!({
					"id":guild.to_string(),"name":"Synthetic", "owner_id":"9",
					"roles":[{"id":guild.to_string(),"permissions":"1024"}],
					"channels":(1..=100).map(|channel| json!({"id":(guild*1000+channel).to_string(),"type":0,"name":"general","permission_overwrites":[]})).collect::<Vec<_>>()
				})).collect::<Vec<_>>());
				payload["read_state"] = json!({"entries":(1..=4001).map(|id| json!({"id":id.to_string(),"last_message_id":"7"})).collect::<Vec<_>>()});
				payload["user_guild_settings"] = json!({"entries":[{"guild_id":"1","muted":false,"channel_overrides":(1..=4001).map(|id| json!({"channel_id":id.to_string(),"muted":false})).collect::<Vec<_>>()}]});
				payload["sessions"] = json!([{"status":"online"}]);
				payload["presences"] = json!([{"user_id":"3","status":"online"}]);
				let bytes = serde_json::to_vec(&payload).unwrap();
				let envelope = decode(&bytes).unwrap();
				let permissions = envelope.permissions().unwrap();
				assert_eq!(permissions.channels.len(), guild_count * 100);
				let (mut ready, warnings) = envelope.navigation().unwrap();
				assert_eq!(warnings, Warnings::default());
				assert_eq!(ready.read_state.as_ref().unwrap().entries.len(), 4001);
				assert_eq!(ready.sessions.as_ref().unwrap().dnd(), Some(false));
				let (guilds, channels) = ready.navigation().unwrap();
				assert_eq!(guilds.len(), guild_count);
				assert_eq!(channels.len(), guild_count * 100);
			}
		}
		{
			let bytes = br#"{"user":{"id":"9","username":"Synthetic"},"session_id":"synthetic","resume_gateway_url":"wss://gateway.discord.gg/","guilds":[{"id":"1","owner_id":"9","name":"Synthetic","roles":[],"channels":[{"id":"2","type":0,"name":"general","permission_overwrites":[]}]}]}"#;
			let envelope = decode(bytes).unwrap();
			assert_eq!(
				envelope.permissions().unwrap(),
				permissions::ready(bytes, Id(9)).unwrap()
			);
			let mut expected: Ready = crate::decode(bytes).unwrap();
			assert!(
				envelope.navigation().unwrap().0.navigation().unwrap()
					== expected.navigation().unwrap()
			);
			let bytes = br#"{"guild_id":"1","updated_members":[{"user":{"id":"9","username":"Synthetic"},"roles":[]}],"updated_channels":[{"id":"2","last_message_id":"3"}]}"#;
			let envelope = passive(bytes).unwrap();
			assert_eq!(
				envelope.permissions(Id(9)).unwrap(),
				permissions::passive(bytes, Id(9)).unwrap()
			);
			let voice = envelope.voice().unwrap();
			assert_eq!(voice.updated_members.len(), 1);
			assert_eq!(voice.updated_channels[0].id, Id(2));
		}
	}
}
