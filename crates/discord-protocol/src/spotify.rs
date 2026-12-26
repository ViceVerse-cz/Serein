//! Spotify Web API playback projected into an unofficial Discord listening presence.
//! Wire reference: discord.py-self/discord/activity.py Spotify; session_id is receive-only.
use crate::{
	DecodeError,
	rpc::{Assets, Timestamps},
};
use model::{ActivityImage, Id, RichActivity};
use serde::{Deserialize, Serialize};

pub const MAX_PLAYBACK_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Activity {
	name: &'static str,
	#[serde(rename = "type")]
	kind: u8,
	pub details: String,
	pub state: String,
	pub sync_id: String,
	pub timestamps: Timestamps,
	pub assets: Assets,
	party: Party,
	flags: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Party {
	id: String,
}

impl Activity {
	pub fn validate(&self) -> Result<(), DecodeError> {
		if self.name != "Spotify"
			|| self.kind != 2
			|| self.flags != 48
			|| self.details.len() > 512
			|| self.state.len() > 512
			|| !spotify_id(&self.sync_id)
			|| self
				.party
				.id
				.strip_prefix("spotify:")
				.and_then(|id| id.parse::<Id>().ok())
				.is_none()
			|| !self.display().valid()
			|| self.assets.small_image.is_some()
			|| self.assets.small_text.is_some()
			|| self
				.assets
				.large_text
				.as_ref()
				.is_some_and(|s| text(s).as_deref() != Some(s.as_str()))
			|| self
				.assets
				.large_image
				.as_ref()
				.is_some_and(|s| image(s).is_none())
			|| !matches!((self.timestamps.start, self.timestamps.end), (Some(start), Some(end)) if end > start)
		{
			return Err(DecodeError);
		}
		Ok(())
	}

	pub fn display(&self) -> RichActivity {
		RichActivity {
			kind: 2,
			name: "Spotify".into(),
			details: Some(self.details.clone()),
			state: Some(self.state.clone()),
			large_text: self.assets.large_text.clone(),
			image: self.assets.large_image.as_deref().and_then(image),
			small_image: None,
			started_at: self.timestamps.start,
			ends_at: self.timestamps.end,
			sync_id: Some(self.sync_id.clone()),
		}
	}
}

fn spotify_id(id: &str) -> bool {
	id.len() == 22 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn image(key: &str) -> Option<ActivityImage> {
	if key.len() != 48 {
		return None;
	}
	let image = ActivityImage::Spotify(key.strip_prefix("spotify:")?.to_owned());
	image.valid().then_some(image)
}

fn text(value: &str) -> Option<String> {
	let value: String = value
		.chars()
		.filter(|c| !c.is_control())
		.take(128)
		.collect();
	let value = value.trim();
	(!value.is_empty()).then(|| value.to_owned())
}

#[derive(Deserialize)]
struct Playback<'a> {
	is_playing: bool,
	device: Option<Device>,
	progress_ms: Option<u64>,
	currently_playing_type: String,
	#[serde(borrow)]
	item: Option<&'a serde_json::value::RawValue>,
}
#[derive(Deserialize)]
struct Device {
	is_private_session: bool,
}
#[derive(Deserialize)]
struct Track {
	id: Option<String>,
	name: String,
	duration_ms: u64,
	is_local: bool,
	#[serde(rename = "type")]
	kind: String,
	artists: Vec<Artist>,
	album: Album,
}
#[derive(Deserialize)]
struct Artist {
	name: String,
}
#[derive(Deserialize)]
struct Album {
	name: String,
	images: Vec<Image>,
}
#[derive(Deserialize)]
struct Image {
	url: String,
}

/// Only ordinary public tracks are shared. Paused, private, local, ad and episode playback clears.
pub fn decode_playback(
	bytes: &[u8],
	user: Id,
	now_ms: u64,
) -> Result<Option<Activity>, DecodeError> {
	if bytes.len() > MAX_PLAYBACK_BYTES || user.0 == 0 || now_ms > model::MAX_ACTIVITY_TIMESTAMP {
		return Err(DecodeError);
	}
	let playback: Playback<'_> = serde_json::from_slice(bytes).map_err(|_| DecodeError)?;
	if !playback.is_playing
		|| playback.currently_playing_type != "track"
		|| playback
			.device
			.is_none_or(|device| device.is_private_session)
	{
		return Ok(None);
	}
	let (Some(item), Some(progress)) = (playback.item, playback.progress_ms) else {
		return Ok(None);
	};
	let track: Track = serde_json::from_str(item.get()).map_err(|_| DecodeError)?;
	if track.is_local || track.kind != "track" {
		return Ok(None);
	}
	if track.artists.len() > 64
		|| track.album.images.len() > 8
		|| track.duration_ms > 24 * 60 * 60 * 1000
	{
		return Err(DecodeError);
	}
	let Some(id) = track.id.filter(|id| spotify_id(id)) else {
		return Ok(None);
	};
	if progress >= track.duration_ms {
		return Ok(None);
	}
	let start = now_ms.checked_sub(progress).ok_or(DecodeError)?;
	let end = start.checked_add(track.duration_ms).ok_or(DecodeError)?;
	let artists = track
		.artists
		.iter()
		.take(5)
		.map(|a| a.name.replace(';', ""))
		.collect::<Vec<_>>()
		.join("; ");
	let activity = Activity {
		name: "Spotify",
		kind: 2,
		flags: 48,
		details: text(&track.name).ok_or(DecodeError)?,
		state: text(&artists).ok_or(DecodeError)?,
		sync_id: id,
		timestamps: Timestamps {
			start: Some(start),
			end: Some(end),
		},
		party: Party {
			id: format!("spotify:{user}"),
		},
		assets: Assets {
			large_text: text(&track.album.name),
			large_image: track.album.images.iter().find_map(|art| {
				let id = art.url.strip_prefix("https://i.scdn.co/image/")?;
				let key = format!("spotify:{id}");
				image(&key).map(|_| key)
			}),
			..Assets::default()
		},
	};
	activity.validate()?;
	Ok(Some(activity))
}

/// One friend's listening position, read from their retained presence activity. The
/// track identity and timestamps are the only fields a Listen Along needs; they carry
/// no credential and are never published.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendTrack {
	pub sync_id: String,
	pub started_at: Option<u64>,
	pub ends_at: Option<u64>,
}

impl FriendTrack {
	/// The track a Spotify listening activity names, if it names one in the retained
	/// 22-character shape.
	pub fn from_activity(activity: &RichActivity) -> Option<Self> {
		if activity.kind != 2 || !activity.name.eq_ignore_ascii_case("Spotify") {
			return None;
		}
		let sync_id = activity
			.sync_id
			.as_ref()
			.filter(|id| spotify_id(id))?
			.clone();
		Some(Self {
			sync_id,
			started_at: activity.started_at,
			ends_at: activity.ends_at,
		})
	}

	/// Playback offset in milliseconds at `now_ms`; `None` once the announced track has
	/// ended. A start in the future (clock skew) clamps to the beginning.
	pub fn position_ms(&self, now_ms: u64) -> Option<u64> {
		if self.ends_at.is_some_and(|end| now_ms >= end) {
			return None;
		}
		Some(
			self.started_at
				.map_or(0, |start| now_ms.saturating_sub(start)),
		)
	}
}

/// The signed-in account's own playback, including while paused, for the local
/// transport controls. Unlike the shared activity this never leaves the device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControllerState {
	pub is_playing: bool,
	pub title: String,
	pub artist: String,
	/// The device's current track in the retained 22-character shape, when named.
	pub sync_id: Option<String>,
}

/// Paused playback still yields a state; episodes, ads without an item and unnamed
/// tracks yield none. Malformed or oversized responses are errors, never estimates.
pub fn decode_controller(bytes: &[u8]) -> Result<Option<ControllerState>, DecodeError> {
	if bytes.len() > MAX_PLAYBACK_BYTES {
		return Err(DecodeError);
	}
	let playback: Playback<'_> = serde_json::from_slice(bytes).map_err(|_| DecodeError)?;
	if playback.currently_playing_type != "track" {
		return Ok(None);
	}
	let Some(item) = playback.item else {
		return Ok(None);
	};
	let track: Track = serde_json::from_str(item.get()).map_err(|_| DecodeError)?;
	if track.kind != "track" || track.artists.len() > 64 {
		return Err(DecodeError);
	}
	let Some(title) = text(&track.name) else {
		return Ok(None);
	};
	let artists = track
		.artists
		.iter()
		.take(5)
		.map(|a| a.name.replace(';', ""))
		.collect::<Vec<_>>()
		.join("; ");
	Ok(Some(ControllerState {
		is_playing: playback.is_playing,
		title,
		artist: text(&artists).unwrap_or_default(),
		sync_id: track.id.filter(|id| spotify_id(id)),
	}))
}

#[cfg(test)]
mod tests {
	use super::*;

	const TRACK: &str = "0uabcDEF1234567890ABCD";

	fn playback(is_playing: bool, item: &str) -> String {
		format!(
			r#"{{"is_playing":{is_playing},"progress_ms":1000,"currently_playing_type":"track","item":{item}}}"#
		)
	}

	fn track(artists: &str) -> String {
		format!(
			r#"{{"id":"{TRACK}","name":"Song","duration_ms":200000,"is_local":false,"type":"track","artists":[{artists}],"album":{{"name":"Album","images":[]}}}}"#
		)
	}

	#[test]
	fn controller_state_covers_playing_and_paused_tracks() {
		let item = track(r#"{"name":"One"},{"name":"Two"}"#);
		assert_eq!(
			decode_controller(playback(true, &item).as_bytes()).unwrap(),
			Some(ControllerState {
				is_playing: true,
				title: "Song".into(),
				artist: "One; Two".into(),
				sync_id: Some(TRACK.into()),
			})
		);
		assert!(
			!decode_controller(playback(false, &item).as_bytes())
				.unwrap()
				.unwrap()
				.is_playing
		);
	}

	#[test]
	fn controller_state_rejects_malformed_and_oversized_responses() {
		assert!(decode_controller(b"{").is_err());
		assert!(decode_controller(b"[]").is_err());
		assert!(decode_controller(&vec![b'x'; MAX_PLAYBACK_BYTES + 1]).is_err());
		let artists = (0..65)
			.map(|_| r#"{"name":"A"}"#)
			.collect::<Vec<_>>()
			.join(",");
		assert!(decode_controller(playback(true, &track(&artists)).as_bytes()).is_err());
		let episode = playback(true, &track(r#"{"name":"One"}"#)).replace(
			r#""currently_playing_type":"track""#,
			r#""currently_playing_type":"episode""#,
		);
		assert_eq!(decode_controller(episode.as_bytes()).unwrap(), None);
	}

	#[test]
	fn friend_track_position_clamps_skew_and_ends_at_the_announced_end() {
		let track = FriendTrack {
			sync_id: TRACK.into(),
			started_at: Some(1_000),
			ends_at: Some(5_000),
		};
		assert_eq!(track.position_ms(500), Some(0));
		assert_eq!(track.position_ms(3_000), Some(2_000));
		assert_eq!(track.position_ms(5_000), None);
		assert_eq!(track.position_ms(6_000), None);
		let open = FriendTrack {
			sync_id: TRACK.into(),
			started_at: None,
			ends_at: None,
		};
		assert_eq!(open.position_ms(6_000), Some(0));
	}

	#[test]
	fn friend_track_requires_a_named_spotify_track() {
		let mut activity = RichActivity {
			kind: 2,
			name: "Spotify".into(),
			details: Some("Song".into()),
			state: None,
			large_text: None,
			image: None,
			small_image: None,
			started_at: Some(1_000),
			ends_at: Some(5_000),
			sync_id: Some(TRACK.into()),
		};
		assert_eq!(
			FriendTrack::from_activity(&activity).unwrap().sync_id,
			TRACK
		);
		activity.sync_id = None;
		assert_eq!(FriendTrack::from_activity(&activity), None);
		activity.sync_id = Some(TRACK.into());
		activity.kind = 0;
		assert_eq!(FriendTrack::from_activity(&activity), None);
		activity.kind = 2;
		activity.name = "Other".into();
		assert_eq!(FriendTrack::from_activity(&activity), None);
	}
}
