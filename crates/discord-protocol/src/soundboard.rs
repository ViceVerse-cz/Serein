//! Bounded soundboard catalog and voice-effect parsing. Malformed input fails closed:
//! lists reject oversized payloads, the effect parser rejects bad volumes and zero ids.
use crate::DecodeError;
use model::{
	Id, MAX_SOUNDBOARD_EMOJI_BYTES, MAX_SOUNDBOARD_SOUNDS, SoundboardSound, valid_soundboard_sounds,
};
use serde::Deserialize;

/// A snowflake that may arrive as a string or a bare integer (default sound ids do).
fn flexible_id<'de, D>(d: D) -> Result<Id, D::Error>
where
	D: serde::Deserializer<'de>,
{
	struct Flex;
	impl serde::de::Visitor<'_> for Flex {
		type Value = Id;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("a Discord ID string or integer")
		}
		fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Id, E> {
			value.parse().map_err(E::custom)
		}
		fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<Id, E> {
			Ok(Id(value))
		}
		fn visit_i64<E: serde::de::Error>(self, value: i64) -> Result<Id, E> {
			u64::try_from(value).map(Id).map_err(E::custom)
		}
	}
	d.deserialize_any(Flex)
}
fn flexible_opt_id<'de, D>(d: D) -> Result<Option<Id>, D::Error>
where
	D: serde::Deserializer<'de>,
{
	Option::<serde_json::Value>::deserialize(d).and_then(|value| match value {
		None | Some(serde_json::Value::Null) => Ok(None),
		Some(serde_json::Value::String(text)) => {
			text.parse().map(Some).map_err(serde::de::Error::custom)
		}
		Some(serde_json::Value::Number(number)) => number
			.as_u64()
			.map(|value| Some(Id(value)))
			.ok_or_else(|| serde::de::Error::custom("invalid snowflake")),
		Some(_) => Err(serde::de::Error::custom("invalid snowflake")),
	})
}

#[derive(Deserialize)]
struct SoundDto {
	#[serde(deserialize_with = "flexible_id")]
	sound_id: Id,
	name: String,
	#[serde(default = "one")]
	volume: f64,
	#[serde(default, deserialize_with = "flexible_opt_id")]
	emoji_id: Option<Id>,
	#[serde(default)]
	emoji_name: Option<String>,
	#[serde(default, deserialize_with = "flexible_opt_id")]
	guild_id: Option<Id>,
	#[serde(default = "available")]
	available: bool,
}
fn one() -> f64 {
	1.0
}
fn available() -> bool {
	true
}
impl SoundDto {
	fn into_model(self, guild: Option<Id>) -> Option<SoundboardSound> {
		let name = self.name.trim().to_owned();
		let volume = self.volume as f32;
		let sound = SoundboardSound {
			id: self.sound_id,
			name,
			volume,
			emoji_id: self.emoji_id,
			emoji_name: self.emoji_name,
			guild_id: guild.or(self.guild_id),
			available: self.available,
		};
		sound.valid().then_some(sound)
	}
}
fn catalog(dtos: Vec<SoundDto>, guild: Option<Id>) -> Result<Vec<SoundboardSound>, DecodeError> {
	if dtos.len() > MAX_SOUNDBOARD_SOUNDS {
		return Err(DecodeError);
	}
	let mut sounds: Vec<SoundboardSound> = Vec::new();
	for dto in dtos {
		if let Some(sound) = dto.into_model(guild)
			&& !sounds.iter().any(|known| known.id == sound.id)
		{
			sounds.push(sound);
		}
	}
	valid_soundboard_sounds(&sounds)
		.then_some(sounds)
		.ok_or(DecodeError)
}

/// `GET /guilds/{id}/soundboard-sounds` answers `{ "items": [...] }` (documented).
pub fn guild_sounds(bytes: &[u8], guild: Id) -> Result<Vec<SoundboardSound>, DecodeError> {
	#[derive(Deserialize)]
	struct Response {
		items: Vec<SoundDto>,
	}
	let response: Response = crate::decode(bytes)?;
	catalog(response.items, Some(guild))
}

/// `GET /soundboard-default-sounds` answers a bare array (documented).
pub fn default_sounds(bytes: &[u8]) -> Result<Vec<SoundboardSound>, DecodeError> {
	let dtos: Vec<SoundDto> = crate::decode(bytes)?;
	catalog(dtos, None)
}

/// One `VOICE_CHANNEL_EFFECT_SEND` dispatch (documented fields). Emoji-only effects carry
/// no `sound_id`; the gateway ignores those for playback.
pub struct VoiceChannelEffect {
	pub channel_id: Id,
	pub guild_id: Option<Id>,
	pub user_id: Id,
	pub emoji_id: Option<Id>,
	pub emoji_name: Option<String>,
	pub sound_id: Option<Id>,
	/// Creator-set volume from 0 to 1; `None` means full volume.
	pub sound_volume: Option<f32>,
}
#[derive(Deserialize)]
struct EffectEmoji {
	#[serde(default, deserialize_with = "flexible_opt_id")]
	id: Option<Id>,
	#[serde(default)]
	name: Option<String>,
}
#[derive(Deserialize)]
struct EffectDto {
	channel_id: Id,
	#[serde(default, deserialize_with = "flexible_opt_id")]
	guild_id: Option<Id>,
	user_id: Id,
	#[serde(default)]
	emoji: Option<EffectEmoji>,
	#[serde(default, deserialize_with = "flexible_opt_id")]
	sound_id: Option<Id>,
	#[serde(default)]
	sound_volume: Option<f64>,
}
pub fn voice_channel_effect(bytes: &[u8]) -> Result<VoiceChannelEffect, DecodeError> {
	if bytes.len() > 4096 {
		return Err(DecodeError);
	}
	let dto: EffectDto = serde_json::from_slice(bytes).map_err(|_| DecodeError)?;
	if dto.channel_id.0 == 0 || dto.user_id.0 == 0 {
		return Err(DecodeError);
	}
	let sound_volume = match dto.sound_volume {
		Some(volume) if volume.is_finite() && (0.0..=1.0).contains(&volume) => Some(volume as f32),
		Some(_) => return Err(DecodeError),
		None => None,
	};
	let (emoji_id, emoji_name) =
		match dto.emoji {
			Some(emoji) => {
				if emoji.id.is_some_and(|id| id.0 == 0)
					|| emoji.name.as_ref().is_some_and(|name| {
						name.is_empty() || name.len() > MAX_SOUNDBOARD_EMOJI_BYTES
					}) {
					return Err(DecodeError);
				}
				(emoji.id, emoji.name)
			}
			None => (None, None),
		};
	if dto.sound_id.is_some_and(|id| id.0 == 0) {
		return Err(DecodeError);
	}
	Ok(VoiceChannelEffect {
		channel_id: dto.channel_id,
		guild_id: dto.guild_id,
		user_id: dto.user_id,
		emoji_id,
		emoji_name,
		sound_id: dto.sound_id,
		sound_volume,
	})
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn parses_guild_and_default_catalogs_with_flexible_ids() {
		let guild = guild_sounds(
			br#"{"items":[{"name":"Yay","sound_id":"1106714396018884649","volume":0.5,"emoji_id":"989193655938064464","emoji_name":null,"guild_id":"613425648685547541","available":true}]}"#,
			Id(613425648685547541),
		)
		.unwrap();
		assert_eq!(guild.len(), 1);
		assert_eq!(guild[0].guild_id, Some(Id(613425648685547541)));
		assert_eq!(guild[0].volume, 0.5);
		// Default sounds use bare integer ids and carry no guild.
		let defaults = default_sounds(
			r#"[{"name":"quack","sound_id":1,"volume":1.0,"emoji_id":null,"emoji_name":"🦆","available":true}]"#.as_bytes(),
		)
		.unwrap();
		assert_eq!(defaults[0].id, Id(1));
		assert_eq!(defaults[0].guild_id, None);
		assert_eq!(defaults[0].emoji_name.as_deref(), Some("🦆"));
	}

	#[test]
	fn malformed_catalogs_fail_closed() {
		for bytes in [&br#"not json"#[..], br#"{"items":"nope"}"#] {
			assert!(default_sounds(bytes).is_err(), "{bytes:?}");
		}
		// Structurally valid but invalid entries are skipped, never stored.
		for bytes in [
			&br#"[{"name":"x","sound_id":0}]"#[..],
			br#"[{"name":"","sound_id":2}]"#,
			br#"[{"name":"bad volume","sound_id":3,"volume":1.5}]"#,
			br#"[{"name":"bad volume","sound_id":3,"volume":-0.5}]"#,
		] {
			assert!(default_sounds(bytes).unwrap().is_empty(), "{bytes:?}");
		}
		// Oversized catalogs are refused rather than truncated.
		let mut big = String::from("[");
		for id in 0..(MAX_SOUNDBOARD_SOUNDS + 1) {
			if id > 0 {
				big.push(',');
			}
			big.push_str(&format!(r#"{{"name":"s{id}","sound_id":{}}}"#, id + 1));
		}
		big.push(']');
		assert!(default_sounds(big.as_bytes()).is_err());
		// Invalid entries are skipped; valid neighbours survive.
		let mixed =
			default_sounds(br#"[{"name":"ok","sound_id":7},{"name":"","sound_id":8}]"#).unwrap();
		assert_eq!(mixed.len(), 1);
		assert_eq!(mixed[0].id, Id(7));
	}

	#[test]
	fn parses_soundboard_effects_and_rejects_bad_volumes() {
		let effect = voice_channel_effect(
			r#"{"channel_id":"20","guild_id":"10","user_id":"3","emoji":{"id":null,"name":"🦆"},"animation_type":1,"sound_id":1,"sound_volume":0.25}"#.as_bytes(),
		)
		.unwrap();
		assert_eq!(effect.sound_id, Some(Id(1)));
		assert_eq!(effect.sound_volume, Some(0.25));
		assert_eq!(effect.emoji_name.as_deref(), Some("🦆"));
		// Emoji-only effects parse but carry no sound for playback.
		let reaction = voice_channel_effect(
			br#"{"channel_id":"20","guild_id":"10","user_id":"3","emoji":{"id":"9","name":null},"animation_type":0}"#,
		)
		.unwrap();
		assert_eq!(reaction.sound_id, None);
		for bytes in [
			&br#"{"channel_id":"0","user_id":"3","sound_id":1}"#[..],
			br#"{"channel_id":"20","user_id":"3","sound_id":1,"sound_volume":2.0}"#,
			br#"{"channel_id":"20","user_id":"3","sound_id":0}"#,
			br#"{"user_id":"3"}"#,
			br#"garbage"#,
		] {
			assert!(voice_channel_effect(bytes).is_err(), "{bytes:?}");
		}
	}
}
