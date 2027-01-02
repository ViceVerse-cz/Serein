//! One on-demand profile. Profile metadata is never persisted by the client.
use crate::{Id, User, valid_avatar_hash};

pub const MAX_PROFILE_BYTES: usize = 64 * 1024;
pub const MAX_PROFILE_NAME_CHARS: usize = 32;
pub const MAX_PROFILE_BIO_CHARS: usize = 190;
pub const MAX_PROFILE_PRONOUNS_CHARS: usize = 40;
pub const MAX_PROFILE_EDIT_BYTES: usize = 4096;
/// Largest PNG data URI accepted for a new profile picture (256 KiB of PNG, base64 encoded).
pub const MAX_PROFILE_AVATAR_URI: usize = crate::server_settings::MAX_ICON_DATA_URI;

fn valid_profile_text(value: &str, max: usize, multiline: bool) -> bool {
	value.len() <= max * 4
		&& value.chars().count() <= max
		&& value
			.chars()
			.all(|c| !c.is_control() || (multiline && matches!(c, '\n' | '\r' | '\t')))
}

/// Only explicitly changed fields are sent. Nested `None` clears a nullable field.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ProfileEdit {
	pub global_name: Option<Option<String>>,
	pub bio: Option<String>,
	pub pronouns: Option<String>,
	pub accent_color: Option<Option<u32>>,
	/// New picture as a PNG data URI; nested `None` removes the current picture.
	pub avatar: Option<Option<String>>,
}
impl ProfileEdit {
	fn text_bytes(&self) -> usize {
		size_of::<Self>()
			+ self.global_name.as_ref().map_or(0, bytes)
			+ bytes(&self.bio)
			+ bytes(&self.pronouns)
	}
	pub fn bytes(&self) -> usize {
		self.text_bytes() + self.avatar.as_ref().map_or(0, bytes)
	}
	pub fn valid(&self) -> bool {
		self.text_bytes() <= MAX_PROFILE_EDIT_BYTES
			&& self
				.avatar
				.as_ref()
				.is_none_or(|avatar| avatar.as_deref().is_none_or(valid_avatar_uri))
			&& self.global_name.as_ref().is_none_or(|name| {
				name.as_ref().is_none_or(|name| {
					!name.trim().is_empty()
						&& valid_profile_text(name, MAX_PROFILE_NAME_CHARS, false)
				})
			})
			&& self
				.bio
				.as_ref()
				.is_none_or(|bio| valid_profile_text(bio, MAX_PROFILE_BIO_CHARS, true))
			&& self.pronouns.as_ref().is_none_or(|pronouns| {
				valid_profile_text(pronouns, MAX_PROFILE_PRONOUNS_CHARS, false)
			})
			&& self
				.accent_color
				.flatten()
				.is_none_or(|color| color <= 0xff_ffff)
	}
}

/// Only explicitly changed per-server fields are sent. Nested `None` clears a nullable field.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ServerProfileEdit {
	/// Server nickname; nested `None` clears the nickname back to the account display name.
	pub nick: Option<Option<String>>,
	pub bio: Option<String>,
	pub pronouns: Option<String>,
	/// New server picture as a PNG data URI; nested `None` removes the server picture.
	pub avatar: Option<Option<String>>,
}
impl ServerProfileEdit {
	fn text_bytes(&self) -> usize {
		size_of::<Self>()
			+ self.nick.as_ref().map_or(0, bytes)
			+ bytes(&self.bio)
			+ bytes(&self.pronouns)
	}
	pub fn bytes(&self) -> usize {
		self.text_bytes() + self.avatar.as_ref().map_or(0, bytes)
	}
	pub fn has_member_changes(&self) -> bool {
		self.nick.is_some() || self.avatar.is_some()
	}
	pub fn has_profile_changes(&self) -> bool {
		self.bio.is_some() || self.pronouns.is_some()
	}
	pub fn valid(&self) -> bool {
		self.text_bytes() <= MAX_PROFILE_EDIT_BYTES
			&& self
				.avatar
				.as_ref()
				.is_none_or(|avatar| avatar.as_deref().is_none_or(valid_avatar_uri))
			&& self.nick.as_ref().is_none_or(|nick| {
				nick.as_ref().is_none_or(|nick| {
					!nick.trim().is_empty()
						&& valid_profile_text(nick, MAX_PROFILE_NAME_CHARS, false)
				})
			})
			&& self
				.bio
				.as_ref()
				.is_none_or(|bio| valid_profile_text(bio, MAX_PROFILE_BIO_CHARS, true))
			&& self.pronouns.as_ref().is_none_or(|pronouns| {
				valid_profile_text(pronouns, MAX_PROFILE_PRONOUNS_CHARS, false)
			})
	}
}

/// PNG data URI small enough to send as a profile picture.
pub fn valid_avatar_uri(uri: &str) -> bool {
	uri.len() <= MAX_PROFILE_AVATAR_URI
		&& uri
			.strip_prefix("data:image/png;base64,")
			.is_some_and(|data| {
				!data.is_empty()
					&& data
						.bytes()
						.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
			})
}

#[cfg(test)]
mod edit_tests {
	use super::*;
	#[test]
	fn profile_edit_bounds_unicode_clear_values_and_retained_bytes() {
		let mut edit = ProfileEdit {
			global_name: Some(Some("🦀".repeat(MAX_PROFILE_NAME_CHARS))),
			bio: Some("🦀".repeat(MAX_PROFILE_BIO_CHARS)),
			pronouns: Some("🦀".repeat(MAX_PROFILE_PRONOUNS_CHARS)),
			accent_color: Some(Some(0xff_ffff)),
			avatar: Some(Some("data:image/png;base64,iVBORw0KGgo=".into())),
		};
		assert!(edit.valid());
		edit.avatar = Some(Some("data:image/jpeg;base64,/9j/".into()));
		assert!(!edit.valid());
		edit.avatar = Some(Some(format!(
			"data:image/png;base64,{}",
			"A".repeat(MAX_PROFILE_AVATAR_URI)
		)));
		assert!(!edit.valid());
		edit.avatar = Some(None);
		assert!(edit.valid());
		edit.bio.as_mut().unwrap().push('x');
		assert!(!edit.valid());
		edit.bio = Some("First line\nSecond line".into());
		edit.global_name = Some(None);
		edit.pronouns = Some(String::new());
		edit.accent_color = Some(None);
		assert!(edit.valid());
		edit.global_name = Some(Some(" ".into()));
		assert!(!edit.valid());
		edit.global_name = None;
		edit.accent_color = Some(Some(0x100_0000));
		assert!(!edit.valid());
		edit.accent_color = None;
		edit.pronouns = Some("they\0them".into());
		assert!(!edit.valid());
		edit.pronouns = Some(String::with_capacity(MAX_PROFILE_EDIT_BYTES));
		assert!(!edit.valid());

		let mut server = ServerProfileEdit {
			nick: Some(Some("🦀".repeat(MAX_PROFILE_NAME_CHARS))),
			bio: Some("🦀".repeat(MAX_PROFILE_BIO_CHARS)),
			pronouns: Some("🦀".repeat(MAX_PROFILE_PRONOUNS_CHARS)),
			avatar: Some(Some("data:image/png;base64,iVBORw0KGgo=".into())),
		};
		assert!(server.valid());
		assert!(server.has_member_changes());
		assert!(server.has_profile_changes());
		server.nick = Some(Some(" ".into()));
		assert!(!server.valid());
		server.nick = Some(None);
		server.avatar = Some(None);
		assert!(server.valid());
		assert!(!ServerProfileEdit::default().has_member_changes());
		assert!(!ServerProfileEdit::default().has_profile_changes());
	}
}
#[derive(Clone)]
pub struct UserProfile {
	pub user: User,
	pub username: String,
	pub global_name: Option<String>,
	pub banner: Option<String>,
	pub accent_color: Option<u32>,
	pub bio: String,
	pub pronouns: String,
	pub badges: Vec<ProfileBadge>,
	pub connections: Vec<ProfileConnection>,
	pub mutual_guilds: Vec<ProfileGuild>,
	pub mutual_friends: Vec<User>,
	pub guild: Option<GuildProfile>,
	/// Two profile theme colors (top, bottom) when the account configured them.
	pub theme_colors: Option<[u32; 2]>,
	/// Displayed server tag when the account enabled one.
	pub clan: Option<ClanTag>,
	/// Absent when the service withholds the board; never synthesized for live accounts.
	pub board: Option<Vec<ProfileGameWidget>>,
	/// Equipped profile effect and frame SKUs. Their artwork comes from a separate optional
	/// catalog read, so `effect`/`frame` may stay empty while the SKU is known.
	pub effect_sku: Option<crate::Id>,
	pub frame_sku: Option<crate::Id>,
	pub effect: Option<Box<crate::ProfileEffect>>,
	pub frame: Option<Box<crate::ProfileFrame>>,
	/// Owned and earnable badges from the optional catalog read; display order included.
	pub badge_catalog: Option<Box<crate::badges::BadgeCatalog>>,
	pub limited: bool,
	/// Editable identity fields (account bio/pronouns/name, or the server nick/bio/pronouns)
	/// are missing or truncated in the retained copy, so a save could overwrite values this
	/// client never saw. Display-only omissions (null summary lists, over-cap lists the
	/// service or this client's bounds dropped) do not set this.
	pub edit_incomplete: bool,
	/// The account's Profile Privacy hides details from this viewer; the card says so.
	pub private: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileGameWidgetKind {
	Favorite,
	Rotation,
	Played,
	Wishlist,
}
impl ProfileGameWidgetKind {
	pub fn title(self) -> &'static str {
		match self {
			Self::Favorite => "Favorite Game",
			Self::Rotation => "Games in Rotation",
			Self::Played => "Games I've Played",
			Self::Wishlist => "Want to Play",
		}
	}
	pub fn limit(self) -> usize {
		match self {
			Self::Favorite => 1,
			Self::Rotation => 5,
			Self::Played | Self::Wishlist => 20,
		}
	}
}
#[derive(Clone)]
pub struct ProfileGameWidget {
	pub kind: ProfileGameWidgetKind,
	pub games: Vec<ProfileGame>,
}
#[derive(Clone)]
pub struct ProfileGame {
	pub id: Id,
	pub name: Option<String>,
	/// CDN hash or bounded Discord-proxied URL.
	pub icon: Option<String>,
	pub cover: Option<String>,
	pub comment: Option<String>,
	pub tags: Vec<String>,
}
impl ProfileGame {
	pub fn cover_key(&self) -> Option<String> {
		self.cover
			.as_deref()
			.or(self.icon.as_deref())
			.and_then(|asset| self.artwork_key(asset))
	}
	pub fn icon_key(&self) -> Option<String> {
		self.icon
			.as_deref()
			.and_then(|asset| self.artwork_key(asset))
	}
	fn artwork_key(&self, asset: &str) -> Option<String> {
		if valid_avatar_hash(asset) {
			Some(format!("application-icon-{}-{asset}", self.id))
		} else {
			crate::valid_discord_media_url(asset).then(|| format!("game:{asset}"))
		}
	}
	fn bytes(&self) -> usize {
		bytes(&self.name)
			+ bytes(&self.icon)
			+ bytes(&self.cover)
			+ bytes(&self.comment)
			+ self.tags.capacity() * size_of::<String>()
			+ self.tags.iter().map(String::capacity).sum::<usize>()
	}
	fn valid(&self) -> bool {
		self.id.0 != 0
			&& self.name.as_ref().is_none_or(|s| s.len() <= 512)
			&& self.comment.as_ref().is_none_or(|s| s.len() <= 1024)
			&& [&self.icon, &self.cover].into_iter().all(|h| {
				h.as_deref().is_none_or(|asset| {
					valid_avatar_hash(asset) || crate::valid_discord_media_url(asset)
				})
			})
			&& self.tags.len() <= 3
			&& self.tags.iter().all(|s| s.len() <= 64)
	}
}
#[derive(Clone)]
pub struct ProfileBadge {
	pub id: String,
	pub description: String,
	pub icon: Option<String>,
	/// Catalog artwork URL for a badge the profile response did not include.
	pub art: Option<String>,
}
impl ProfileBadge {
	pub fn icon_key(&self) -> Option<String> {
		self.icon
			.as_deref()
			.filter(|hash| valid_badge_icon(hash))
			.map(|hash| format!("badge-{hash}"))
			.or_else(|| {
				self.art
					.as_deref()
					.filter(|url| crate::badges::valid_badge_url(url))
					.map(|url| format!("badge-art:{url}"))
			})
	}
	/// Numeric catalog identity, when the client knows this badge.
	pub fn number(&self) -> Option<u32> {
		crate::badges::badge_number(&self.id)
	}
}
/// A `/badge-icons/` asset name: a 32-hex hash or a short slug.
pub fn valid_badge_icon(icon: &str) -> bool {
	valid_avatar_hash(icon)
		|| (!icon.is_empty()
			&& icon.len() <= 64
			&& icon
				.bytes()
				.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ClanTag {
	pub guild: Id,
	pub tag: String,
	pub badge: Option<String>,
}
impl ClanTag {
	pub fn badge_key(&self) -> Option<String> {
		self.badge
			.as_deref()
			.filter(|hash| valid_avatar_hash(hash))
			.map(|hash| format!("clan-{}-{hash}", self.guild))
	}
}
pub const MAX_GUILD_TAG_PROFILE_BYTES: usize = 16 * 1024;
/// Largest plausible guild member count; larger wire values are rejected.
pub const MAX_GUILD_TAG_MEMBER_COUNT: u64 = 10_000_000;
/// Bounded read-only server summary returned by `GET /guilds/{guild}/profile` (unofficial).
/// Banner artwork is deliberately not retained: the popout paints the brand
/// color and guild icon, and any guild banner remains available on `Guild`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GuildTagProfile {
	pub guild: Id,
	pub name: String,
	pub icon: Option<String>,
	pub brand_color: Option<u32>,
	pub description: String,
	pub tag: Option<String>,
	pub badge: Option<String>,
	pub member_count: Option<u64>,
	pub online_count: Option<u64>,
	pub traits: Vec<crate::server_settings::Trait>,
}
impl GuildTagProfile {
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.name.capacity()
			+ bytes(&self.icon)
			+ self.description.capacity()
			+ bytes(&self.tag)
			+ bytes(&self.badge)
			+ self.traits.capacity() * size_of::<crate::server_settings::Trait>()
			+ self
				.traits
				.iter()
				.map(|t| t.label.capacity() + bytes(&t.emoji))
				.sum::<usize>()
	}
	pub fn valid(&self) -> bool {
		self.guild.0 != 0
			&& self.bytes() <= MAX_GUILD_TAG_PROFILE_BYTES
			&& !self.name.trim().is_empty()
			&& valid_profile_text(&self.name, 100, false)
			&& valid_profile_text(&self.description, 1024, true)
			&& self.icon.as_deref().is_none_or(valid_avatar_hash)
			&& self.brand_color.is_none_or(|c| c <= 0xff_ffff)
			&& self.tag.as_deref().is_none_or(|t| {
				!t.is_empty() && t.chars().count() <= 4 && valid_profile_text(t, 4, false)
			})
			&& self.badge.as_deref().is_none_or(valid_avatar_hash)
			&& self.traits.len() <= 5
			&& self
				.member_count
				.is_none_or(|n| n <= MAX_GUILD_TAG_MEMBER_COUNT)
			&& self
				.online_count
				.is_none_or(|n| n <= MAX_GUILD_TAG_MEMBER_COUNT)
			&& self
				.online_count
				.is_none_or(|o| self.member_count.is_none_or(|m| o <= m))
			&& self.traits.iter().all(crate::server_settings::Trait::valid)
	}
}
#[derive(Clone)]
pub struct ProfileConnection {
	pub kind: String,
	/// Account identifier on the connected service; some profile URLs need it.
	pub id: String,
	pub name: String,
	pub verified: bool,
}
#[derive(Clone)]
pub struct ProfileGuild {
	pub id: Id,
	pub nick: Option<String>,
}
#[derive(Clone)]
pub struct GuildProfile {
	pub guild: Id,
	/// Role IDs assigned to this member in the selected server.
	pub roles: Vec<Id>,
	pub nick: Option<String>,
	pub avatar: Option<String>,
	pub banner: Option<String>,
	pub bio: String,
	pub pronouns: String,
	pub joined_at: Option<String>,
}
fn bytes(value: &Option<String>) -> usize {
	value.as_ref().map_or(0, String::capacity)
}
impl UserProfile {
	/// Retained memory, including the separately bounded badge catalog.
	pub fn bytes(&self) -> usize {
		self.profile_bytes()
			+ self
				.badge_catalog
				.as_ref()
				.map_or(0, |catalog| catalog.bytes())
	}
	fn profile_bytes(&self) -> usize {
		size_of::<Self>()
			+ self.effect.as_ref().map_or(0, |effect| effect.bytes())
			+ self.frame.as_ref().map_or(0, |frame| frame.bytes())
			+ self.board.as_ref().map_or(0, |board| {
				board.capacity() * size_of::<ProfileGameWidget>()
					+ board
						.iter()
						.map(|widget| {
							widget.games.capacity() * size_of::<ProfileGame>()
								+ widget.games.iter().map(ProfileGame::bytes).sum::<usize>()
						})
						.sum::<usize>()
			})
			+ self.user.heap_bytes()
			+ self.username.capacity()
			+ bytes(&self.global_name)
			+ bytes(&self.banner)
			+ self.bio.capacity()
			+ self.pronouns.capacity()
			+ self.badges.capacity() * size_of::<ProfileBadge>()
			+ self
				.badges
				.iter()
				.map(|b| {
					b.id.capacity() + b.description.capacity() + bytes(&b.icon) + bytes(&b.art)
				})
				.sum::<usize>()
			+ self
				.clan
				.as_ref()
				.map_or(0, |c| c.tag.capacity() + bytes(&c.badge))
			+ self.connections.capacity() * size_of::<ProfileConnection>()
			+ self
				.connections
				.iter()
				.map(|c| c.kind.capacity() + c.id.capacity() + c.name.capacity())
				.sum::<usize>()
			+ self.mutual_guilds.capacity() * size_of::<ProfileGuild>()
			+ self
				.mutual_guilds
				.iter()
				.map(|g| bytes(&g.nick))
				.sum::<usize>()
			+ self.mutual_friends.capacity() * size_of::<User>()
			+ self
				.mutual_friends
				.iter()
				.map(User::heap_bytes)
				.sum::<usize>()
			+ self.guild.as_ref().map_or(0, |g| {
				size_of::<GuildProfile>()
					+ g.roles.capacity() * size_of::<Id>()
					+ bytes(&g.nick)
					+ bytes(&g.avatar)
					+ bytes(&g.banner)
					+ g.bio.capacity()
					+ g.pronouns.capacity()
					+ bytes(&g.joined_at)
			})
	}
	pub fn valid(&self) -> bool {
		self.profile_bytes() <= MAX_PROFILE_BYTES
			&& self
				.badge_catalog
				.as_deref()
				.is_none_or(crate::badges::BadgeCatalog::valid)
			&& self
				.user
				.cosmetics
				.as_deref()
				.is_none_or(crate::Cosmetics::valid)
			&& self
				.effect
				.as_deref()
				.is_none_or(|effect| effect.valid() && Some(effect.sku) == self.effect_sku)
			&& self
				.frame
				.as_deref()
				.is_none_or(|frame| frame.valid() && Some(frame.sku) == self.frame_sku)
			&& self.board.as_ref().is_none_or(|board| {
				board.len() <= 4
					&& board.iter().enumerate().all(|(index, widget)| {
						widget.games.len() <= widget.kind.limit()
							&& widget.games.iter().all(ProfileGame::valid)
							&& !board[..index]
								.iter()
								.any(|previous| previous.kind == widget.kind)
					})
			})
			&& self.user.id.0 != 0
			&& self.user.name.len() <= 512
			&& self.username.len() <= 512
			&& self.global_name.as_ref().is_none_or(|s| s.len() <= 512)
			&& self.bio.len() <= 4096
			&& self.pronouns.len() <= 256
			&& self.accent_color.is_none_or(|c| c <= 0xff_ffff)
			&& self
				.theme_colors
				.is_none_or(|colors| colors.iter().all(|c| *c <= 0xff_ffff))
			&& self.clan.as_ref().is_none_or(|c| {
				c.guild.0 != 0
					&& !c.tag.is_empty()
					&& c.tag.len() <= 32
					&& c.badge.as_deref().is_none_or(valid_avatar_hash)
			})
			&& [&self.banner, &self.user.avatar]
				.into_iter()
				.all(|h| h.as_deref().is_none_or(valid_avatar_hash))
			&& self.badges.len() <= 16
			&& self.connections.len() <= 16
			&& self.mutual_guilds.len() <= 50
			&& self.mutual_friends.len() <= 50
			&& self.badges.iter().all(|b| {
				b.id.len() <= 64
					&& b.description.len() <= 1024
					&& b.icon.as_deref().is_none_or(valid_badge_icon)
					&& b.art.as_deref().is_none_or(crate::badges::valid_badge_url)
			})
			&& self
				.connections
				.iter()
				.all(|c| c.kind.len() <= 64 && c.id.len() <= 512 && c.name.len() <= 512)
			&& self
				.mutual_guilds
				.iter()
				.all(|g| g.id.0 != 0 && g.nick.as_ref().is_none_or(|n| n.len() <= 512))
			&& self.mutual_friends.iter().all(|friend| {
				friend.id.0 != 0
					&& friend.name.len() <= 512
					&& friend.avatar.as_deref().is_none_or(valid_avatar_hash)
			})
			&& self.guild.as_ref().is_none_or(|g| {
				g.guild.0 != 0
					&& g.roles.len() <= crate::permissions::MAX_MEMBER_ROLES
					&& g.roles.iter().all(|id| id.0 != 0)
					&& g.roles.windows(2).all(|ids| ids[0] < ids[1])
					&& g.nick.as_ref().is_none_or(|n| n.len() <= 512)
					&& g.bio.len() <= 4096
					&& g.pronouns.len() <= 256
					&& g.joined_at.as_ref().is_none_or(|s| s.len() <= 64)
					&& [&g.avatar, &g.banner]
						.into_iter()
						.all(|h| h.as_deref().is_none_or(valid_avatar_hash))
			})
	}
	pub fn banner_key(&self) -> Option<String> {
		if let Some(guild) = &self.guild
			&& let Some(hash) = guild.banner.as_deref().filter(|h| valid_avatar_hash(h))
		{
			return Some(format!(
				"member-banner-{}-{}-{hash}",
				guild.guild, self.user.id
			));
		}
		self.banner
			.as_deref()
			.filter(|h| valid_avatar_hash(h))
			.map(|h| format!("banner-{}-{h}", self.user.id))
	}
	pub fn banner_url(&self) -> Option<String> {
		if let Some(guild) = &self.guild
			&& let Some(hash) = guild.banner.as_deref().filter(|h| valid_avatar_hash(h))
		{
			let ext = if hash.starts_with("a_") { "gif" } else { "png" };
			return Some(format!(
				"https://cdn.discordapp.com/guilds/{}/users/{}/banners/{hash}.{ext}?size=2048",
				guild.guild, self.user.id
			));
		}
		self.banner
			.as_deref()
			.filter(|h| valid_avatar_hash(h))
			.map(|h| {
				let ext = if h.starts_with("a_") { "gif" } else { "png" };
				format!(
					"https://cdn.discordapp.com/banners/{}/{h}.{ext}?size=2048",
					self.user.id
				)
			})
	}
	pub fn avatar_key(&self) -> String {
		if let Some(guild) = &self.guild
			&& let Some(hash) = guild.avatar.as_deref().filter(|h| valid_avatar_hash(h))
		{
			return format!("member-avatar-{}-{}-{hash}", guild.guild, self.user.id);
		}
		self.user.avatar_key()
	}
}
