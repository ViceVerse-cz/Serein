/// Independent device-local text sizes, relative to each surface's normal typography.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextSizes {
	pub chat: u8,
	pub channels: u8,
	pub members: u8,
}

/// How concealed spoiler images and videos appear in chat before the reader reveals them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpoilerMediaStyle {
	/// Classic Discord style: show spoilered images and videos inline as blurred previews.
	#[default]
	Blur,
	/// Hide spoilered media behind a reveal button without fetching previews.
	Button,
}

/// Which chat media and link previews draw by themselves. A hidden kind folds into a row the
/// reader opens one at a time; nothing it would show is downloaded before then.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LinkMediaPreferences {
	/// Cards describing a linked page: title, description and thumbnail.
	pub link_previews: bool,
	/// Images, GIFs and videos posted as links.
	pub linked_media: bool,
	/// Images and videos uploaded to Discord.
	pub attachment_media: bool,
}

impl Default for LinkMediaPreferences {
	fn default() -> Self {
		Self {
			link_previews: true,
			linked_media: true,
			attachment_media: true,
		}
	}
}

impl Default for TextSizes {
	fn default() -> Self {
		Self {
			chat: 100,
			channels: 100,
			members: 100,
		}
	}
}

impl TextSizes {
	pub const RANGE: std::ops::RangeInclusive<u8> = 80..=125;

	pub fn is_valid(self) -> bool {
		[self.chat, self.channels, self.members]
			.into_iter()
			.all(|size| Self::RANGE.contains(&size))
	}
}

/// Fixed-size, application-wide reading settings; independent of Discord accounts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReadingPreferences {
	pub zoom_percent: u16,
	pub sidebar_width: u16,
	/// Member list in servers; direct and group messages keep their own choice.
	pub show_members: bool,
	pub show_members_dms: bool,
	/// Tighter gaps between message groups.
	pub compact_messages: bool,
	/// Small author avatars beside usernames in compact mode.
	pub show_avatars_in_compact: bool,
	/// Explicit opt-in; double-clicks do not react by default.
	pub double_click_reaction_enabled: bool,
	/// Stable index into DOUBLE_CLICK_REACTIONS, independent of emoji usage rankings.
	pub double_click_reaction: u8,
	pub animate_gifs: bool,
	pub smooth_scrolling: bool,
	pub scroll_speed_percent: u16,
	/// Middle-click scrolls (Windows and macOS habit) instead of pasting the primary selection
	/// (Linux habit), so it defaults off on Linux.
	pub middle_click_autoscroll: bool,
	pub hide_media_links: bool,
	pub confirm_external_links: bool,
}
impl Default for ReadingPreferences {
	fn default() -> Self {
		Self {
			zoom_percent: 100,
			sidebar_width: 236,
			show_members: true,
			show_members_dms: true,
			compact_messages: false,
			show_avatars_in_compact: false,
			double_click_reaction_enabled: false,
			double_click_reaction: 0,
			animate_gifs: true,
			smooth_scrolling: true,
			scroll_speed_percent: 100,
			middle_click_autoscroll: Self::MIDDLE_CLICK_AUTOSCROLL_DEFAULT,
			hide_media_links: true,
			confirm_external_links: true,
		}
	}
}
impl ReadingPreferences {
	pub const MIDDLE_CLICK_AUTOSCROLL_DEFAULT: bool = !cfg!(target_os = "linux");
	pub const DOUBLE_CLICK_REACTIONS: [&'static str; 6] = ["❤️", "👍", "😂", "🎉", "😮", "😢"];

	pub fn double_click_emoji(self) -> &'static str {
		Self::DOUBLE_CLICK_REACTIONS
			.get(usize::from(self.double_click_reaction))
			.copied()
			.unwrap_or(Self::DOUBLE_CLICK_REACTIONS[0])
	}

	pub fn is_valid(self) -> bool {
		(50..=150).contains(&self.zoom_percent)
			&& (190..=360).contains(&self.sidebar_width)
			&& (25..=300).contains(&self.scroll_speed_percent)
			&& usize::from(self.double_click_reaction) < Self::DOUBLE_CLICK_REACTIONS.len()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn defaults_and_inclusive_bounds() {
		let defaults = ReadingPreferences::default();
		assert_eq!(defaults.zoom_percent, 100);
		assert_eq!(defaults.sidebar_width, 236);
		assert!(defaults.show_members && defaults.smooth_scrolling && defaults.is_valid());
		for zoom_percent in [0, 49, 50, 79, 80, 150, 151, u16::MAX] {
			for sidebar_width in [0, 189, 190, 360, 361, u16::MAX] {
				for show_members in [false, true] {
					let preferences = ReadingPreferences {
						zoom_percent,
						sidebar_width,
						show_members,
						show_members_dms: show_members,
						compact_messages: false,
						show_avatars_in_compact: false,
						double_click_reaction_enabled: false,
						double_click_reaction: 0,
						animate_gifs: false,
						smooth_scrolling: true,
						scroll_speed_percent: 100,
						middle_click_autoscroll: true,
						hide_media_links: true,
						confirm_external_links: true,
					};
					assert_eq!(
						preferences.is_valid(),
						matches!(zoom_percent, 50 | 79 | 80 | 150)
							&& matches!(sidebar_width, 190 | 360)
					);
				}
			}
		}
	}
}
