/// Independent device-local text sizes, relative to each surface's normal typography.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct TextSizes {
	pub chat: u8,
	pub channels: u8,
	pub members: u8,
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
	/// Expression picker popout width, dragged from its left edge like Discord.
	pub picker_width: u16,
	/// Member list in servers; direct and group messages keep their own choice.
	pub show_members: bool,
	pub show_members_dms: bool,
	/// Tighter gaps between message groups.
	pub compact_messages: bool,
	/// Explicit opt-in; double-clicks do not react by default.
	pub double_click_reaction_enabled: bool,
	/// Stable index into DOUBLE_CLICK_REACTIONS, independent of emoji usage rankings.
	pub double_click_reaction: u8,
	pub animate_gifs: bool,
	pub smooth_scrolling: bool,
	pub scroll_speed_percent: u16,
	pub hide_media_links: bool,
	pub confirm_external_links: bool,
}
impl Default for ReadingPreferences {
	fn default() -> Self {
		Self {
			zoom_percent: 100,
			sidebar_width: 236,
			picker_width: 424,
			show_members: true,
			show_members_dms: true,
			compact_messages: false,
			double_click_reaction_enabled: false,
			double_click_reaction: 0,
			animate_gifs: true,
			smooth_scrolling: true,
			scroll_speed_percent: 100,
			hide_media_links: true,
			confirm_external_links: true,
		}
	}
}
impl ReadingPreferences {
	pub const DOUBLE_CLICK_REACTIONS: [&'static str; 6] = ["❤️", "👍", "😂", "🎉", "😮", "😢"];
	/// The popout never shrinks below its two-column default and grows to the window
	/// width like Discord; the u16 ceiling is the only stored bound, the live drag
	/// clamps to the content rect.
	pub const PICKER_WIDTH_RANGE: std::ops::RangeInclusive<u16> = 424..=u16::MAX;

	pub fn double_click_emoji(self) -> &'static str {
		Self::DOUBLE_CLICK_REACTIONS
			.get(usize::from(self.double_click_reaction))
			.copied()
			.unwrap_or(Self::DOUBLE_CLICK_REACTIONS[0])
	}

	pub fn is_valid(self) -> bool {
		(50..=150).contains(&self.zoom_percent)
			&& (190..=360).contains(&self.sidebar_width)
			&& Self::PICKER_WIDTH_RANGE.contains(&self.picker_width)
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
						picker_width: 424,
						show_members,
						show_members_dms: show_members,
						compact_messages: false,
						double_click_reaction_enabled: false,
						double_click_reaction: 0,
						animate_gifs: false,
						smooth_scrolling: true,
						scroll_speed_percent: 100,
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
