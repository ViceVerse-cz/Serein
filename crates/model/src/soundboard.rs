//! One guild or default soundboard sound for the voice picker. Memory-only catalog rows.
use crate::Id;
use serde::{Deserialize, Serialize};

/// Discord guilds hold at most a few hundred sounds; this generous cap keeps a malformed
/// or hostile catalog from growing without bound.
pub const MAX_SOUNDBOARD_SOUNDS: usize = 512;
/// Name/emoji bounds mirror Discord's create limits with parse slack.
pub const MAX_SOUNDBOARD_NAME_CHARS: usize = 32;
pub const MAX_SOUNDBOARD_EMOJI_BYTES: usize = 64;
/// The documented maximum sound file size (512 KiB).
pub const MAX_SOUND_BYTES: usize = 512 * 1024;
/// Decoded mono 48 kHz samples kept per clip: a little past Discord's 5.2 s duration cap.
pub const MAX_SOUND_SAMPLES: usize = 48_000 * 6;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SoundboardSound {
	pub id: Id,
	pub name: String,
	/// Playback volume from 0 to 1 as the sound's creator set it.
	pub volume: f32,
	pub emoji_id: Option<Id>,
	pub emoji_name: Option<String>,
	/// Owning server for guild sounds; `None` for Discord's default sounds.
	pub guild_id: Option<Id>,
	/// False when Discord disabled the sound (for example after losing server boosts).
	pub available: bool,
}
impl SoundboardSound {
	pub fn heap_bytes(&self) -> usize {
		self.name.capacity() + self.emoji_name.as_ref().map_or(0, String::capacity)
	}
	pub fn valid(&self) -> bool {
		self.id.0 != 0
			&& !self.name.is_empty()
			&& self.name.chars().count() <= MAX_SOUNDBOARD_NAME_CHARS
			&& self.name.len() <= 128
			&& self.volume.is_finite()
			&& (0.0..=1.0).contains(&self.volume)
			&& self.emoji_id.is_none_or(|id| id.0 != 0)
			&& self
				.emoji_name
				.as_ref()
				.is_none_or(|name| !name.is_empty() && name.len() <= MAX_SOUNDBOARD_EMOJI_BYTES)
			&& self.guild_id.is_none_or(|id| id.0 != 0)
	}
}
pub fn valid_soundboard_sounds(items: &[SoundboardSound]) -> bool {
	items.len() <= MAX_SOUNDBOARD_SOUNDS
		&& items
			.iter()
			.enumerate()
			.all(|(i, s)| s.valid() && !items[..i].iter().any(|other| other.id == s.id))
}
pub fn soundboard_bytes(items: &[SoundboardSound]) -> usize {
	size_of_val(items) + items.iter().map(SoundboardSound::heap_bytes).sum::<usize>()
}
