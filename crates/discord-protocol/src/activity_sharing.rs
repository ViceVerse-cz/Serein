//! Unofficial settings-proto/1 status.show_current_game interoperability.
//! Schema: discord-userdoccers/discord-protos discord_users/v1/PreloadedUserSettings.proto.
use crate::{
	DecodeError,
	guild_folders::{fields, fixed64_field, integer_wrapper, message},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;

pub use crate::guild_folders::MAX_SETTINGS_RESPONSE;
const MAX_STATUS_BYTES: usize = 16 * 1024;

/// Seconds the account accepts for `voice_and_video.afk_timeout`; the app offers 1 to 60 minutes.
pub const IDLE_TIMEOUT_SECS: std::ops::RangeInclusive<u32> = 60..=3600;

pub struct Settings {
	pub version: u64,
	pub enabled: bool,
	/// Account inactivity timeout in seconds. Duplicates and malformed wire fail the read like
	/// the neighbouring fields; a well-formed value outside `IDLE_TIMEOUT_SECS` is ignored.
	pub afk_timeout: Option<u32>,
	status_wire: Vec<u8>,
	voice_wire: Vec<u8>,
}

pub fn decode_response(bytes: &[u8]) -> Result<Settings, DecodeError> {
	#[derive(Deserialize)]
	struct Response {
		settings: String,
		#[serde(default)]
		out_of_date: bool,
	}
	if bytes.len() > MAX_SETTINGS_RESPONSE {
		return Err(DecodeError);
	}
	let response: Response = serde_json::from_slice(bytes).map_err(|_| DecodeError)?;
	if response.out_of_date {
		return Err(DecodeError);
	}
	let wire = STANDARD
		.decode(response.settings)
		.map_err(|_| DecodeError)?;
	let mut version = None;
	let mut status = None;
	let mut voice = None;
	for field in fields(&wire)? {
		match field.number {
			1 => {
				if version.is_some() {
					return Err(DecodeError);
				}
				let mut data_version = None;
				for field in fields(field.message()?)? {
					if field.number == 3 {
						if data_version.is_some() {
							return Err(DecodeError);
						}
						let value = field.integer()?;
						if value > u32::MAX.into() {
							return Err(DecodeError);
						}
						data_version = Some(value);
					}
				}
				version = Some(data_version.unwrap_or_default());
			}
			5 => {
				if voice.is_some() {
					return Err(DecodeError);
				}
				// Bounded by MAX_SETTINGS_RESPONSE; a cap here would fail every settings read.
				voice = Some(field.message()?);
			}
			11 => {
				if status.is_some() {
					return Err(DecodeError);
				}
				let value = field.message()?;
				if value.len() > MAX_STATUS_BYTES {
					return Err(DecodeError);
				}
				status = Some(value);
			}
			_ => {}
		}
	}
	let status = status.unwrap_or_default();
	let mut enabled = None;
	for field in fields(status)? {
		if field.number == 3 {
			if enabled.is_some() {
				return Err(DecodeError);
			}
			let mut value = None;
			for field in fields(field.message()?)? {
				if field.number == 1 {
					if value.is_some() {
						return Err(DecodeError);
					}
					value = Some(match field.integer()? {
						0 => false,
						1 => true,
						_ => return Err(DecodeError),
					});
				}
			}
			enabled = Some(value.unwrap_or(false));
		}
	}
	Ok(Settings {
		version: version.ok_or(DecodeError)?,
		enabled: enabled.unwrap_or(true),
		afk_timeout: afk_timeout(voice.unwrap_or_default())?,
		status_wire: status.into(),
		voice_wire: voice.unwrap_or_default().into(),
	})
}

fn afk_timeout(voice: &[u8]) -> Result<Option<u32>, DecodeError> {
	let mut seen = false;
	let mut timeout = None;
	for field in fields(voice)? {
		if field.number == 6 {
			if seen {
				return Err(DecodeError);
			}
			seen = true;
			let mut value = None;
			for field in fields(field.message()?)? {
				if field.number == 1 {
					if value.is_some() {
						return Err(DecodeError);
					}
					value = Some(u32::try_from(field.integer()?).map_err(|_| DecodeError)?);
				}
			}
			timeout = value.filter(|value| IDLE_TIMEOUT_SECS.contains(value));
		}
	}
	Ok(timeout)
}

/// Replace only `voice_and_video.afk_timeout`; other voice settings and unknown fields stay, like
/// the status patches. The sub-message has no repeated fields, so resending it is idempotent.
pub fn encode_afk_timeout(current: &Settings, secs: u32) -> Result<String, DecodeError> {
	if !IDLE_TIMEOUT_SECS.contains(&secs) {
		return Err(DecodeError);
	}
	let mut voice = Vec::new();
	for field in fields(&current.voice_wire)? {
		if field.number != 6 {
			voice.extend_from_slice(field.raw);
		}
	}
	integer_wrapper(6, secs.into(), &mut voice);
	let mut patch = Vec::new();
	message(5, &voice, &mut patch);
	Ok(STANDARD.encode(patch))
}

/// Replace only this preference; retain status, custom status and unknown status fields.
pub fn encode_patch(current: &Settings, enabled: bool) -> Result<String, DecodeError> {
	let mut status = Vec::new();
	for field in fields(&current.status_wire)? {
		if field.number != 3 {
			status.extend_from_slice(field.raw);
		}
	}
	integer_wrapper(3, u64::from(enabled), &mut status);
	if status.len() > MAX_STATUS_BYTES {
		return Err(DecodeError);
	}
	let mut patch = Vec::new();
	message(11, &status, &mut patch);
	Ok(STANDARD.encode(patch))
}

/// Status, custom status and the timed-status expiry (`status_expires_at_ms`, field 4) from the
/// same settings field activity sharing already preserves.
pub fn account_presence(settings: &Settings) -> Result<model::OwnPresence, DecodeError> {
	let mut status = None;
	let mut custom = None;
	let mut status_expires = None;
	for field in fields(&settings.status_wire)? {
		match field.number {
			1 => {
				if status.is_some() {
					return Err(DecodeError);
				}
				let wire = string_value(field.message()?)?;
				status = Some(if wire.is_empty() {
					model::PresenceStatus::Online
				} else {
					model::PresenceStatus::parse(&wire).ok_or(DecodeError)?
				});
			}
			2 => {
				if custom.is_some() {
					return Err(DecodeError);
				}
				custom = Some(custom_status(field.message()?)?);
			}
			4 => {
				if status_expires.is_some() {
					return Err(DecodeError);
				}
				status_expires = Some(field.fixed64()?);
			}
			_ => {}
		}
	}
	let (custom_status, mut expires_at_ms) = custom.unwrap_or_default();
	if custom_status.is_empty() {
		expires_at_ms = None;
	}
	let presence = model::OwnPresence {
		status: status.unwrap_or_default(),
		custom_status,
		expires_at_ms,
		status_expires_at_ms: status_expires.filter(|value| *value != 0),
	};
	if !presence.custom_status.is_empty() && !presence.valid() {
		return Err(DecodeError);
	}
	Ok(presence)
}

/// Replace status, its expiry and custom status. Game sharing and unknown status fields stay.
pub fn encode_account_presence(
	current: &Settings,
	presence: &model::OwnPresence,
) -> Result<String, DecodeError> {
	if !presence.valid() {
		return Err(DecodeError);
	}
	let mut status = Vec::new();
	let mut previous_custom: Option<Vec<u8>> = None;
	let mut previous_text = String::new();
	let mut previous_expires = None;
	for field in fields(&current.status_wire)? {
		match field.number {
			// Replaced below; a status change must not leave the old expiry behind.
			1 | 4 => {}
			2 => {
				if previous_custom.is_some() {
					return Err(DecodeError);
				}
				let (text, expires) = custom_status(field.message()?)?;
				previous_text = text;
				previous_expires = expires;
				previous_custom = Some(field.raw.to_vec());
			}
			_ => status.extend_from_slice(field.raw),
		}
	}
	string_field(1, presence.status.wire(), &mut status);
	if let Some(expires) = presence.status_expires_at_ms {
		fixed64_field(4, expires, &mut status);
	}
	let text_same = previous_text == presence.custom_status;
	let expires_same = previous_expires == presence.expires_at_ms;
	if (text_same && expires_same)
		|| (presence.custom_status.is_empty() && previous_text.is_empty())
	{
		if let Some(raw) = previous_custom {
			status.extend_from_slice(&raw);
		}
	} else if !presence.custom_status.is_empty() {
		let mut custom = Vec::new();
		if let Some(raw) = &previous_custom {
			for field in fields(message_body(raw)?)? {
				if field.number != 1 && field.number != 4 {
					custom.extend_from_slice(field.raw);
				}
			}
		}
		message(1, presence.custom_status.as_bytes(), &mut custom);
		if let Some(expires) = presence.expires_at_ms {
			fixed64_field(4, expires, &mut custom);
		}
		message(2, &custom, &mut status);
	}
	if status.len() > MAX_STATUS_BYTES {
		return Err(DecodeError);
	}
	let mut patch = Vec::new();
	message(11, &status, &mut patch);
	Ok(STANDARD.encode(patch))
}

fn string_value(bytes: &[u8]) -> Result<String, DecodeError> {
	let mut text = None;
	for field in fields(bytes)? {
		if field.number == 1 {
			if text.is_some() {
				return Err(DecodeError);
			}
			text = Some(
				std::str::from_utf8(field.message()?)
					.map_err(|_| DecodeError)?
					.to_owned(),
			);
		}
	}
	Ok(text.unwrap_or_default())
}

fn custom_status(bytes: &[u8]) -> Result<(String, Option<u64>), DecodeError> {
	let mut text = None;
	let mut expires = None;
	for field in fields(bytes)? {
		match field.number {
			1 => {
				if text.is_some() {
					return Err(DecodeError);
				}
				let value = std::str::from_utf8(field.message()?).map_err(|_| DecodeError)?;
				if value.len() > 512 {
					return Err(DecodeError);
				}
				text = Some(value.to_owned());
			}
			4 => {
				if expires.is_some() {
					return Err(DecodeError);
				}
				let value = field.fixed64()?;
				expires = Some(value).filter(|value| *value != 0);
			}
			_ => {}
		}
	}
	Ok((text.unwrap_or_default(), expires))
}

fn string_field(number: u64, text: &str, output: &mut Vec<u8>) {
	let mut wrapper = Vec::new();
	message(1, text.as_bytes(), &mut wrapper);
	message(number, &wrapper, output);
}

/// `raw` is a length-delimited field, tag included. Return its message body.
fn message_body(raw: &[u8]) -> Result<&[u8], DecodeError> {
	let field = fields(raw)?.pop().ok_or(DecodeError)?;
	field.message()
}

#[cfg(test)]
mod tests {
	use super::*;
	fn response(wire: &[u8]) -> Vec<u8> {
		serde_json::to_vec(&serde_json::json!({"settings":STANDARD.encode(wire)})).unwrap()
	}
	#[test]
	fn sharing_patch_preserves_status_unknown_fields_and_defaults() {
		let mut status = vec![10, 5, 10, 3, b'd', b'n', b'd'];
		message(2, &[10, 4, b'B', b'u', b's', b'y'], &mut status);
		message(55, b"future", &mut status);
		let preserved = status.clone();
		integer_wrapper(3, 0, &mut status);
		let mut wire = vec![10, 2, 24, 7];
		message(11, &status, &mut wire);
		let current = decode_response(&response(&wire)).unwrap();
		assert_eq!((current.version, current.enabled), (7, false));
		let parsed = account_presence(&current).unwrap();
		assert_eq!(
			(
				parsed.status,
				parsed.custom_status.as_str(),
				parsed.expires_at_ms
			),
			(model::PresenceStatus::DoNotDisturb, "Busy", None)
		);
		assert_eq!(parsed.status_expires_at_ms, None);
		let edited = model::OwnPresence {
			status: model::PresenceStatus::Idle,
			custom_status: "Away".into(),
			expires_at_ms: Some(1_700_000_000_000),
			status_expires_at_ms: None,
		};
		let patch = STANDARD
			.decode(encode_account_presence(&current, &edited).unwrap())
			.unwrap();
		let mut roundtrip = vec![10, 2, 24, 7];
		roundtrip.extend_from_slice(&patch);
		let saved = decode_response(&response(&roundtrip)).unwrap();
		assert!(!saved.enabled);
		assert_eq!(account_presence(&saved).unwrap(), edited);
		// Timed Do Not Disturb writes one fixed64 field 4; a later edit replaces or drops it.
		let status_fields = |patch: &[u8]| {
			let root = fields(patch).unwrap();
			fields(root[0].message().unwrap())
				.unwrap()
				.into_iter()
				.filter(|field| field.number == 4)
				.map(|field| field.fixed64().unwrap())
				.collect::<Vec<_>>()
		};
		let timed = model::OwnPresence {
			status: model::PresenceStatus::DoNotDisturb,
			status_expires_at_ms: Some(1_700_000_900_000),
			..edited.clone()
		};
		let patch = STANDARD
			.decode(encode_account_presence(&saved, &timed).unwrap())
			.unwrap();
		assert_eq!(status_fields(&patch), [1_700_000_900_000]);
		let mut timed_wire = vec![10, 2, 24, 7];
		timed_wire.extend_from_slice(&patch);
		let timed_saved = decode_response(&response(&timed_wire)).unwrap();
		assert_eq!(account_presence(&timed_saved).unwrap(), timed);
		let later = model::OwnPresence {
			status_expires_at_ms: Some(1_700_003_600_000),
			..timed.clone()
		};
		let patch = STANDARD
			.decode(encode_account_presence(&timed_saved, &later).unwrap())
			.unwrap();
		assert_eq!(status_fields(&patch), [1_700_003_600_000]);
		let online = model::OwnPresence {
			status: model::PresenceStatus::Online,
			status_expires_at_ms: None,
			..timed.clone()
		};
		let patch = STANDARD
			.decode(encode_account_presence(&timed_saved, &online).unwrap())
			.unwrap();
		assert!(status_fields(&patch).is_empty());
		let with_field_four = |extra: &[u8]| {
			let mut status = vec![10, 5, 10, 3, b'd', b'n', b'd'];
			status.extend_from_slice(extra);
			let mut wire = vec![10, 2, 24, 7];
			message(11, &status, &mut wire);
			decode_response(&response(&wire)).unwrap()
		};
		let mut four = Vec::new();
		fixed64_field(4, 5, &mut four);
		let mut zero = Vec::new();
		fixed64_field(4, 0, &mut zero);
		assert_eq!(
			account_presence(&with_field_four(&four))
				.unwrap()
				.status_expires_at_ms,
			Some(5)
		);
		assert_eq!(
			account_presence(&with_field_four(&zero))
				.unwrap()
				.status_expires_at_ms,
			None
		);
		// Duplicate field 4 and a varint where fixed64 is required both fail the read.
		assert!(account_presence(&with_field_four(&[four.clone(), four].concat())).is_err());
		assert!(account_presence(&with_field_four(&[32, 5])).is_err());
		let patch = STANDARD
			.decode(encode_patch(&current, true).unwrap())
			.unwrap();
		let root = fields(&patch).unwrap();
		assert_eq!(root.len(), 1);
		assert_eq!(root[0].number, 11);
		assert!(root[0].message().unwrap().starts_with(&preserved));
		let mut saved = vec![10, 2, 24, 8];
		saved.extend_from_slice(&patch);
		assert!(decode_response(&response(&saved)).unwrap().enabled);
		assert!(decode_response(&response(&[10, 0])).unwrap().enabled);
		assert!(
			!decode_response(&response(&[10, 0, 90, 2, 26, 0]))
				.unwrap()
				.enabled
		);
		for invalid in [
			vec![],
			vec![10, 0, 10, 0],
			vec![10, 0, 90, 4, 26, 2, 8, 2],
			vec![10, 0, 90, 3, 26, 2, 8],
		] {
			assert!(decode_response(&response(&invalid)).is_err());
		}
		assert!(decode_response(&vec![b' '; MAX_SETTINGS_RESPONSE + 1]).is_err());
		assert_eq!(current.afk_timeout, None);
		// voice_and_video with another field (1) plus afk_timeout (6) = 900 s.
		let mut voice = vec![8, 1];
		integer_wrapper(6, 900, &mut voice);
		let mut with_timeout = wire.clone();
		message(5, &voice, &mut with_timeout);
		assert_eq!(
			decode_response(&response(&with_timeout))
				.unwrap()
				.afk_timeout,
			Some(900)
		);
		// A large voice_and_video message must not fail the whole settings read.
		let mut large = Vec::new();
		message(1, &vec![0; MAX_STATUS_BYTES + 1], &mut large);
		integer_wrapper(6, 900, &mut large);
		let mut with_large = vec![10, 0];
		message(5, &large, &mut with_large);
		assert_eq!(
			decode_response(&response(&with_large)).unwrap().afk_timeout,
			Some(900)
		);
		for ignored in [0, 59, 3601] {
			let mut voice = Vec::new();
			integer_wrapper(6, ignored, &mut voice);
			let mut wire = vec![10, 0];
			message(5, &voice, &mut wire);
			assert_eq!(decode_response(&response(&wire)).unwrap().afk_timeout, None);
		}
		for invalid in [
			// duplicate voice_and_video, duplicate afk_timeout, duplicate value, over u32,
			// wrong wire type, truncated wrapper
			vec![10, 0, 42, 0, 42, 0],
			vec![10, 0, 42, 8, 50, 2, 8, 60, 50, 2, 8, 60],
			vec![10, 0, 42, 6, 50, 4, 8, 60, 8, 60],
			vec![10, 0, 42, 9, 50, 7, 8, 128, 128, 128, 128, 16, 0],
			vec![10, 0, 42, 2, 48, 60],
			vec![10, 0, 42, 4, 50, 2, 8, 128],
		] {
			assert!(decode_response(&response(&invalid)).is_err());
		}
		let current = decode_response(&response(&with_timeout)).unwrap();
		let patch = STANDARD
			.decode(encode_afk_timeout(&current, 1800).unwrap())
			.unwrap();
		let mut saved = vec![10, 2, 24, 9];
		saved.extend_from_slice(&patch);
		message(11, &preserved, &mut saved);
		let saved = decode_response(&response(&saved)).unwrap();
		assert_eq!((saved.afk_timeout, saved.enabled), (Some(1800), true));
		// The other voice_and_video field survives the patch.
		assert!(
			fields(&saved.voice_wire)
				.unwrap()
				.iter()
				.any(|field| field.number == 1)
		);
		assert_eq!(
			account_presence(&saved).unwrap().status,
			model::PresenceStatus::DoNotDisturb
		);
		assert_eq!(fields(&patch).unwrap().len(), 1);
		assert!(
			encode_afk_timeout(&current, 59).is_err()
				&& encode_afk_timeout(&current, 3601).is_err()
		);
		let mut oversized = vec![10, 0];
		message(11, &vec![0; MAX_STATUS_BYTES + 1], &mut oversized);
		assert!(decode_response(&response(&oversized)).is_err());
		assert!(decode_response(br#"{"settings":"CgA=","out_of_date":true}"#).is_err());
	}
}
