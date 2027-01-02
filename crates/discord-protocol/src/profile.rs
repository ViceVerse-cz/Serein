//! Unofficial normal-user profile response; see docs/discord-compatibility.md for source evidence.
use crate::{
	DecodeError, UserDto,
	collectibles::{self, Equipped, Lenient},
};
use model::{
	GuildProfile, Id, ProfileBadge, ProfileConnection, ProfileGame, ProfileGameWidget,
	ProfileGameWidgetKind, ProfileGuild, UserProfile,
};
use serde::{
	Deserialize, Deserializer,
	de::{SeqAccess, Visitor},
};

pub const MAX_PROFILE_WIRE: usize = 256 * 1024;

/// Unofficial current-user PATCH fields; omit untouched fields, retain explicit nulls.
pub fn encode_edit(changes: &model::ProfileEdit) -> Result<serde_json::Value, DecodeError> {
	if !changes.valid() {
		return Err(DecodeError);
	}
	let mut fields = serde_json::Map::new();
	if let Some(name) = &changes.global_name {
		fields.insert("global_name".into(), serde_json::json!(name));
	}
	if let Some(bio) = &changes.bio {
		fields.insert("bio".into(), serde_json::json!(bio));
	}
	if let Some(pronouns) = &changes.pronouns {
		fields.insert("pronouns".into(), serde_json::json!(pronouns));
	}
	if let Some(color) = changes.accent_color {
		fields.insert("accent_color".into(), serde_json::json!(color));
	}
	if let Some(avatar) = &changes.avatar {
		fields.insert("avatar".into(), serde_json::json!(avatar));
	}
	Ok(serde_json::Value::Object(fields))
}

/// Unofficial current guild-member PATCH fields (`PATCH /guilds/{guild}/members/@me`);
/// omit untouched fields, retain explicit nulls.
pub fn encode_server_member_edit(
	changes: &model::ServerProfileEdit,
) -> Result<serde_json::Value, DecodeError> {
	if !changes.valid() {
		return Err(DecodeError);
	}
	let mut fields = serde_json::Map::new();
	if let Some(nick) = &changes.nick {
		fields.insert("nick".into(), serde_json::json!(nick));
	}
	if let Some(avatar) = &changes.avatar {
		fields.insert("avatar".into(), serde_json::json!(avatar));
	}
	Ok(serde_json::Value::Object(fields))
}

/// Unofficial guild-member-profile PATCH fields (`PATCH /guilds/{guild}/profile/@me`);
/// omit untouched fields.
pub fn encode_server_profile_edit(
	changes: &model::ServerProfileEdit,
) -> Result<serde_json::Value, DecodeError> {
	if !changes.valid() {
		return Err(DecodeError);
	}
	let mut fields = serde_json::Map::new();
	if let Some(bio) = &changes.bio {
		fields.insert("bio".into(), serde_json::json!(bio));
	}
	if let Some(pronouns) = &changes.pronouns {
		fields.insert("pronouns".into(), serde_json::json!(pronouns));
	}
	Ok(serde_json::Value::Object(fields))
}

/// Confirms a `PATCH /guilds/{guild}/members/@me` response belongs to `user`
/// and returns the acknowledged server avatar hash when present.
pub fn decode_server_member_ack(bytes: &[u8], user: Id) -> Result<Option<String>, DecodeError> {
	let member: Member = crate::decode(bytes)?;
	if member.user.is_some_and(|u| u.id != user) {
		return Err(DecodeError);
	}
	Ok(hash(member.avatar))
}

/// Confirms a `PATCH /guilds/{guild}/profile/@me` response belongs to `guild`.
pub fn decode_server_profile_ack(bytes: &[u8], guild: Id) -> Result<(), DecodeError> {
	let metadata: Metadata = crate::decode(bytes)?;
	if metadata.guild_id.is_some_and(|id| id.id() != guild) {
		return Err(DecodeError);
	}
	Ok(())
}

#[derive(Deserialize)]
struct GuildTagProfileDto {
	id: Id,
	name: String,
	#[serde(default)]
	icon_hash: Option<String>,
	#[serde(default)]
	brand_color_primary: Option<String>,
	#[serde(default)]
	description: Option<String>,
	#[serde(default)]
	tag: Option<String>,
	#[serde(default)]
	badge_hash: Option<String>,
	#[serde(default)]
	member_count: Option<u64>,
	#[serde(default)]
	online_count: Option<u64>,
	#[serde(default)]
	traits: Small<GuildTagTraitDto, 5>,
}
#[derive(Deserialize)]
struct GuildTagTraitDto {
	#[serde(default)]
	label: String,
	#[serde(default)]
	emoji_name: Option<String>,
	#[serde(default)]
	position: u8,
}

/// Decodes a read-only `GET /guilds/{guild}/profile` response (unofficial) for guild tag info.
pub fn decode_guild_tag_profile(
	guild: Id,
	bytes: &[u8],
) -> Result<model::GuildTagProfile, DecodeError> {
	if guild.0 == 0 || bytes.len() > MAX_PROFILE_WIRE {
		return Err(DecodeError);
	}
	let mut dto: GuildTagProfileDto = crate::decode(bytes)?;
	if dto.id != guild {
		return Err(DecodeError);
	}
	let name: String = dto
		.name
		.chars()
		.filter(|c| !c.is_control())
		.take(100)
		.collect::<String>()
		.trim()
		.to_owned();
	if name.is_empty() {
		return Err(DecodeError);
	}
	let brand_color = dto.brand_color_primary.as_deref().and_then(|color| {
		let hex = color.strip_prefix('#')?;
		(hex.len() == 6)
			.then(|| u32::from_str_radix(hex, 16).ok())
			.flatten()
	});
	let description: String = dto
		.description
		.unwrap_or_default()
		.chars()
		.filter(|c| !c.is_control() || *c == '\n')
		.take(1024)
		.collect::<String>()
		.trim()
		.to_owned();
	let tag = dto
		.tag
		.map(|t| {
			t.chars()
				.filter(|c| !c.is_control())
				.take(4)
				.collect::<String>()
		})
		.filter(|t| !t.is_empty());
	dto.traits.items.sort_by_key(|item| item.position);
	// The DTO allows 5 entries, but the trait Vec is unbounded by type; enforce it here
	// so an over-cap wire payload cannot exceed the popout's bounded trait list.
	if dto.traits.items.len() > 5 {
		return Err(DecodeError);
	}
	let traits: Vec<_> = dto
		.traits
		.items
		.into_iter()
		.take(5)
		.filter_map(|item| {
			let label = item
				.label
				.chars()
				.filter(|c| !c.is_control())
				.take(100)
				.collect::<String>()
				.trim()
				.to_owned();
			let emoji = item
				.emoji_name
				.map(|e| {
					e.chars()
						.filter(|c| !c.is_control())
						.take(32)
						.collect::<String>()
				})
				.filter(|e| !e.is_empty());
			let t = model::server_settings::Trait { label, emoji };
			t.valid().then_some(t)
		})
		.collect();
	let profile = model::GuildTagProfile {
		guild,
		name,
		icon: hash(dto.icon_hash),
		brand_color,
		description,
		tag,
		badge: hash(dto.badge_hash),
		member_count: dto.member_count,
		online_count: dto.online_count,
		traits,
	};
	if !profile.valid() {
		return Err(DecodeError);
	}
	Ok(profile)
}
#[derive(Deserialize)]
struct ProfileDto {
	user: ProfileUser,
	#[serde(default)]
	widgets: Option<Small<serde_json::Value, 8>>,
	#[serde(default)]
	user_profile: Option<Metadata>,
	#[serde(default)]
	guild_member: Option<Member>,
	#[serde(default)]
	guild_member_profile: Option<Metadata>,
	#[serde(default)]
	badges: Small<Badge, 16>,
	#[serde(default)]
	guild_badges: Small<Badge, 16>,
	#[serde(default)]
	connected_accounts: Small<Connection, 16>,
	#[serde(default)]
	mutual_guilds: Small<MutualGuild, 50>,
	#[serde(default)]
	mutual_friends: Small<UserDto, 50>,
	/// Unofficial, observed in the official client: the profile is private to this viewer
	/// (Profile Privacy), so the service withheld bio, status, badges and similar details.
	#[serde(default)]
	private: bool,
}
#[derive(Deserialize)]
struct GameWidgetDto {
	data: GameWidgetDataDto,
}
#[derive(Deserialize)]
struct GameWidgetDataDto {
	#[serde(rename = "type")]
	kind: String,
	#[serde(default)]
	games: Small<WidgetGameDto, 20>,
}
#[derive(Deserialize)]
struct WidgetGameDto {
	game_id: Id,
	#[serde(default)]
	comment: Option<String>,
	#[serde(default)]
	tags: Small<String, 3>,
}
#[derive(Deserialize)]
struct GameMetadataDto {
	#[serde(default)]
	media: Option<GameMediaDto>,
	id: Id,
	name: String,
	#[serde(default)]
	icon_hash: Option<String>,
	#[serde(default)]
	cover_image_hash: Option<String>,
}

#[derive(Deserialize)]
struct GameMediaDto {
	#[serde(default)]
	icon: Option<GameAssetDto>,
	#[serde(default)]
	cover: Option<GameAssetDto>,
}
#[derive(Deserialize)]
struct GameAssetDto {
	#[serde(rename = "type")]
	kind: String,
	value: String,
}
impl GameAssetDto {
	fn artwork(self, id: Id) -> Option<String> {
		match self.kind.as_str() {
			"hash" => hash(Some(self.value)),
			"url" if model::valid_discord_media_url(&self.value) => Some(self.value),
			"url" => {
				// Normalize first-party app-icon URLs to the existing bounded hash key.
				let url = url::Url::parse(&self.value).ok()?;
				if self.value.len() > 2048
					|| url.scheme() != "https"
					|| !matches!(
						url.host_str(),
						Some("cdn.discordapp.com" | "media.discordapp.net")
					)
					|| !url.username().is_empty()
					|| url.password().is_some()
					|| url.port().is_some()
					|| url.fragment().is_some()
				{
					return None;
				}
				let prefix = format!("/app-icons/{id}/");
				let (value, extension) = url.path().strip_prefix(&prefix)?.rsplit_once('.')?;
				matches!(extension, "png" | "webp" | "jpg")
					.then(|| hash(Some(value.to_owned())))
					.flatten()
			}
			_ => None,
		}
	}
}

/// Titles/artwork from the unofficial GET /games response. Unrequested IDs are ignored.
pub fn apply_board_games(
	profile: &mut UserProfile,
	bytes: &[u8],
	requested: &[Id],
) -> Result<(), DecodeError> {
	if bytes.len() > MAX_PROFILE_WIRE || requested.len() > 25 {
		return Err(DecodeError);
	}
	let games: Small<GameMetadataDto, 25> = crate::decode(bytes)?;
	if games.limited {
		return Err(DecodeError);
	}
	let Some(board) = profile.board.as_mut() else {
		return Ok(());
	};
	for game in games.items {
		if !requested.contains(&game.id) {
			continue;
		}
		// Optional Board truncation must not mark editable profile fields incomplete.
		let name = text(game.name, 128, &mut false);
		let (icon, cover) = game
			.media
			.map(|media| (media.icon, media.cover))
			.unwrap_or_default();
		let icon = icon
			.and_then(|asset| asset.artwork(game.id))
			.or_else(|| hash(game.icon_hash));
		let cover = cover
			.and_then(|asset| asset.artwork(game.id))
			.or_else(|| hash(game.cover_image_hash));
		for entry in board
			.iter_mut()
			.flat_map(|widget| &mut widget.games)
			.filter(|entry| entry.id == game.id)
		{
			entry.name = Some(name.clone());
			entry.icon = icon.clone();
			entry.cover = cover.clone();
		}
	}
	if !profile.valid() {
		return Err(DecodeError);
	}
	Ok(())
}
#[derive(Deserialize)]
struct ProfileUser {
	#[serde(flatten)]
	user: UserDto,
	#[serde(default)]
	bio: Option<String>,
	#[serde(default)]
	banner: Option<String>,
	#[serde(default)]
	accent_color: Option<u32>,
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Metadata {
	bio: Option<String>,
	pronouns: Option<String>,
	banner: Option<String>,
	accent_color: Option<u32>,
	theme_colors: Option<Small<u32, 2>>,
	guild_id: Option<GuildId>,
	profile_effect: Option<Lenient<collectibles::LegacyEffectDto>>,
	collectibles: Option<Lenient<Vec<Lenient<collectibles::EquippedDto>>>>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum GuildId {
	Text(Id),
	Number(u64),
}
impl GuildId {
	fn id(&self) -> Id {
		match self {
			Self::Text(id) => *id,
			Self::Number(id) => Id(*id),
		}
	}
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Member {
	#[serde(default)]
	roles: Small<Id, 512>,
	nick: Option<String>,
	avatar: Option<String>,
	banner: Option<String>,
	bio: Option<String>,
	joined_at: Option<String>,
	user: Option<UserDto>,
	avatar_decoration_data: collectibles::DecorationField,
	collectibles: collectibles::CollectiblesField,
	display_name_styles: collectibles::NameStyleField,
}
#[derive(Deserialize)]
struct Badge {
	id: String,
	#[serde(default)]
	description: String,
	#[serde(default)]
	icon: Option<String>,
}
#[derive(Deserialize)]
struct Connection {
	#[serde(rename = "type")]
	kind: String,
	#[serde(default)]
	id: String,
	#[serde(default)]
	name: String,
	#[serde(default)]
	verified: bool,
}
#[derive(Deserialize)]
struct MutualGuild {
	id: Id,
	#[serde(default)]
	nick: Option<String>,
}
struct Small<T, const N: usize> {
	items: Vec<T>,
	limited: bool,
}
impl<T, const N: usize> Default for Small<T, N> {
	fn default() -> Self {
		Self {
			items: vec![],
			limited: false,
		}
	}
}
impl<'de, T: Deserialize<'de>, const N: usize> Deserialize<'de> for Small<T, N> {
	fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
		struct Items<T, const N: usize>(std::marker::PhantomData<T>);
		impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for Items<T, N> {
			type Value = Small<T, N>;
			fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
				f.write_str("bounded profile list or null")
			}
			fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
				// Restricted profiles can retain identity while withholding these lists.
				Ok(Small {
					limited: true,
					..Small::default()
				})
			}
			fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
				let mut list = Small::default();
				for _ in 0..N {
					match seq.next_element()? {
						Some(item) => list.items.push(item),
						None => {
							list.items.shrink_to_fit();
							return Ok(list);
						}
					}
				}
				while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
					list.limited = true;
				}
				list.items.shrink_to_fit();
				Ok(list)
			}
		}
		deserializer.deserialize_any(Items::<T, N>(std::marker::PhantomData))
	}
}
fn text(value: String, chars: usize, limited: &mut bool) -> String {
	let end = value
		.char_indices()
		.nth(chars)
		.map_or(value.len(), |(index, _)| index);
	*limited |= end < value.len();
	value[..end].to_owned()
}
/// An editable identity text: truncation is both a display defect and unsafe to save over.
fn text_edit(
	value: String,
	chars: usize,
	limited: &mut bool,
	edit_incomplete: &mut bool,
) -> String {
	let mut truncated = false;
	let text = text(value, chars, &mut truncated);
	*limited |= truncated;
	*edit_incomplete |= truncated;
	text
}
fn hash(value: Option<String>) -> Option<String> {
	value.filter(|s| model::valid_avatar_hash(s))
}
fn timestamp(value: Option<String>) -> Option<String> {
	value.filter(|s| s.len() <= 64 && crate::Timestamp::try_from(s.clone()).is_ok())
}
pub fn decode_profile(
	bytes: &[u8],
	guild: Option<Id>,
	_with_mutuals: bool,
) -> Result<UserProfile, DecodeError> {
	if bytes.len() > MAX_PROFILE_WIRE {
		return Err(DecodeError);
	}
	let dto: ProfileDto = crate::decode(bytes)?;
	let user_id = dto.user.user.id;
	if dto
		.guild_member
		.as_ref()
		.and_then(|m| m.user.as_ref())
		.is_some_and(|u| u.id != user_id)
		|| dto
			.guild_member_profile
			.as_ref()
			.and_then(|m| m.guild_id.as_ref())
			.is_some_and(|id| Some(id.id()) != guild)
	{
		return Err(DecodeError);
	}
	// Summary lists (badges, connections, mutuals) arrive null for restricted, private,
	// bot and not-requested profiles, and this client's caps truncate long ones by design;
	// neither is a load failure. Only a missing account profile is unsafe to edit over:
	// its bio, pronouns, banner and accent color would be shown as empty defaults.
	let mut limited = false;
	let mut edit_incomplete = dto.user_profile.is_none();
	let board = dto.widgets.map(|widgets| {
		// Board limits do not affect completeness of editable identity fields.
		let mut board: Vec<ProfileGameWidget> = Vec::new();
		for widget in widgets.items {
			// Optional widget evolution must not hide the user's identity/profile.
			let Ok(widget) = serde_json::from_value::<GameWidgetDto>(widget) else {
				continue;
			};
			let kind = match widget.data.kind.as_str() {
				"favorite_games" => ProfileGameWidgetKind::Favorite,
				"current_games" => ProfileGameWidgetKind::Rotation,
				"played_games" => ProfileGameWidgetKind::Played,
				"want_to_play_games" => ProfileGameWidgetKind::Wishlist,
				_ => continue,
			};
			if board.iter().any(|existing| existing.kind == kind) {
				continue;
			}
			let games = widget
				.data
				.games
				.items
				.into_iter()
				.take(kind.limit())
				.map(|game| ProfileGame {
					id: game.game_id,
					name: None,
					icon: None,
					cover: None,
					comment: game.comment.map(|value| text(value, 256, &mut false)),
					tags: game
						.tags
						.items
						.into_iter()
						.filter(|value| {
							value.len() <= 64
								&& value.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')
						})
						.collect(),
				})
				.collect();
			board.push(ProfileGameWidget { kind, games });
		}
		board.shrink_to_fit();
		board
	});
	let username = text_edit(
		dto.user.user.username.clone(),
		128,
		&mut limited,
		&mut edit_incomplete,
	);
	let global_name = dto
		.user
		.user
		.global_name
		.as_ref()
		.map(|s| text_edit(s.clone(), 128, &mut limited, &mut edit_incomplete));
	let mut metadata = dto.user_profile.unwrap_or_default();
	let mut equipped =
		Equipped::parse(metadata.collectibles.take(), metadata.profile_effect.take());
	let mut member_cosmetics = None;
	let mut badges: Vec<_> = dto
		.badges
		.items
		.into_iter()
		.chain(dto.guild_badges.items)
		// Only identity text warns; a trimmed badge or connection label does not.
		.map(|badge| {
			let id = text(badge.id, 64, &mut false);
			// A badge with neither artwork nor description still needs a label.
			let description = if badge.description.is_empty() {
				id.clone()
			} else {
				text(badge.description, 256, &mut false)
			};
			ProfileBadge {
				id,
				description,
				icon: badge.icon.filter(|icon| model::valid_badge_icon(icon)),
				art: None,
			}
		})
		.collect();
	// The badge row keeps at most 16 by design; more is not a load failure.
	badges.truncate(16);
	badges.shrink_to_fit();
	let guild = match (guild, dto.guild_member) {
		(Some(guild), Some(mut member)) => {
			// No server-profile metadata: its bio/pronouns are unknown, so never edit over them.
			edit_incomplete |= dto.guild_member_profile.is_none();
			let mut profile = dto.guild_member_profile.unwrap_or_default();
			// A server profile's own effect or frame replaces the account's in that server.
			let server =
				Equipped::parse(profile.collectibles.take(), profile.profile_effect.take());
			equipped.effect = server.effect.or(equipped.effect);
			equipped.frame = server.frame.or(equipped.frame);
			member_cosmetics = Some((
				member.avatar_decoration_data.take(),
				member.collectibles.take(),
				member.display_name_styles.take(),
			));
			member.roles.items.sort_unstable();
			if member.roles.items.iter().any(|id| id.0 == 0)
				|| member.roles.items.windows(2).any(|ids| ids[0] == ids[1])
			{
				return Err(DecodeError);
			}
			member.roles.items.shrink_to_fit();
			Some(GuildProfile {
				guild,
				roles: member.roles.items,
				nick: member
					.nick
					.map(|n| text_edit(n, 128, &mut limited, &mut edit_incomplete)),
				avatar: hash(member.avatar),
				banner: hash(profile.banner.or(member.banner)),
				bio: text_edit(
					profile.bio.or(member.bio).unwrap_or_default(),
					1024,
					&mut limited,
					&mut edit_incomplete,
				),
				pronouns: text_edit(
					profile.pronouns.unwrap_or_default(),
					64,
					&mut limited,
					&mut edit_incomplete,
				),
				joined_at: timestamp(member.joined_at),
			})
		}
		_ => {
			// A server was requested but no member came back: the global card still shows,
			// but there is no server identity to edit.
			edit_incomplete |= guild.is_some();
			None
		}
	};
	// Exactly two colors are documented by observation; anything else is not a theme.
	let theme_colors = metadata
		.theme_colors
		.as_ref()
		.filter(|colors| !colors.limited)
		.and_then(|colors| {
			let [top, bottom] = colors.items[..] else {
				return None;
			};
			(top <= 0xff_ffff && bottom <= 0xff_ffff).then_some([top, bottom])
		});
	let mut user = dto.user.user.into_model();
	if let Some((decoration, nameplate, style)) = member_cosmetics {
		collectibles::apply_member(&mut user, decoration, nameplate);
		collectibles::apply_member_style(&mut user, style);
	}
	let clan = user.primary_guild.as_deref().cloned();
	let mut profile = UserProfile {
		user,
		username,
		global_name,
		banner: hash(metadata.banner.or(dto.user.banner)),
		accent_color: metadata
			.accent_color
			.or(dto.user.accent_color)
			.filter(|c| *c <= 0xff_ffff),
		bio: text_edit(
			metadata.bio.or(dto.user.bio).unwrap_or_default(),
			1024,
			&mut limited,
			&mut edit_incomplete,
		),
		pronouns: text_edit(
			metadata.pronouns.unwrap_or_default(),
			64,
			&mut limited,
			&mut edit_incomplete,
		),
		badges,
		connections: dto
			.connected_accounts
			.items
			.into_iter()
			.map(|c| ProfileConnection {
				kind: text(c.kind, 16, &mut false),
				id: text(c.id, 128, &mut false),
				name: text(c.name, 128, &mut false),
				verified: c.verified,
			})
			.collect(),
		mutual_guilds: dto
			.mutual_guilds
			.items
			.into_iter()
			.map(|g| ProfileGuild {
				id: g.id,
				nick: g.nick.map(|n| text(n, 128, &mut false)),
			})
			.collect(),
		mutual_friends: dto
			.mutual_friends
			.items
			.into_iter()
			.map(UserDto::into_model)
			.collect(),
		guild,
		theme_colors,
		clan,
		board,
		effect_sku: equipped.effect,
		frame_sku: equipped.frame,
		effect: None,
		frame: None,
		badge_catalog: None,
		private: dto.private,
		limited,
		edit_incomplete,
	};
	// Fitting the byte bound by dropping display-only lists is deliberate truncation,
	// not a load failure; editable fields are never evicted here.
	while profile.bytes() > model::MAX_PROFILE_BYTES {
		if profile
			.board
			.as_mut()
			.is_some_and(|board| board.pop().is_some())
		{
			profile.board.as_mut().unwrap().shrink_to_fit();
			continue;
		}
		if profile.mutual_guilds.pop().is_some() {
			profile.mutual_guilds.shrink_to_fit();
		} else if profile.mutual_friends.pop().is_some() {
			profile.mutual_friends.shrink_to_fit();
		} else if profile.badges.pop().is_some() {
			profile.badges.shrink_to_fit();
		} else {
			return Err(DecodeError);
		}
	}
	if !profile.valid() {
		return Err(DecodeError);
	}
	Ok(profile)
}
#[cfg(test)]
mod tests {
	use super::*;
	use serde_json::json;
	#[test]
	fn partial_profiles_preserve_identity_and_reject_malformed_lists() {
		let base = json!({"user":{"id":"1","username":"synthetic","global_name":"Display","avatar":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"user_profile":{},"badges":[],"guild_badges":[],"connected_accounts":[],"mutual_guilds":[],"mutual_friends":[]});
		assert!(
			!decode_profile(base.to_string().as_bytes(), None, true)
				.unwrap()
				.limited
		);
		for field in [
			"badges",
			"guild_badges",
			"connected_accounts",
			"mutual_guilds",
			"mutual_friends",
		] {
			let mut value = base.clone();
			value[field] = serde_json::Value::Null;
			let profile = decode_profile(value.to_string().as_bytes(), None, true).unwrap();
			assert_eq!(profile.username, "synthetic");
			assert_eq!(profile.user.name, "Display");
			assert_eq!(
				profile.user.avatar.as_deref(),
				Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
			);
			assert!(!profile.limited && !profile.edit_incomplete);
			assert!(profile.valid());
			for invalid in [json!({}), json!(false), json!(1), json!(""), json!([null])] {
				value[field] = invalid;
				assert!(decode_profile(value.to_string().as_bytes(), None, true).is_err());
			}
		}
	}
	#[test]
	fn equipped_effects_frames_and_server_decorations_are_read_leniently() {
		let value = json!({"user":{"id":"1","username":"n","avatar_decoration_data":{"asset":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","sku_id":"4"},"display_name_styles":{"font_id":1,"effect_id":1,"colors":[1]}},
			"user_profile":{"profile_effect":{"id":"10","expires_at":null},"collectibles":[{"sku_id":"11","type":3}]},
			"guild_member":{"roles":[],"avatar_decoration_data":{"asset":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","sku_id":"5"},"display_name_styles":{"font_id":13,"effect_id":2,"colors":[2,3]}},
			"guild_member_profile":{"guild_id":"2","collectibles":[{"sku_id":"12","type":1}]}});
		let server = decode_profile(value.to_string().as_bytes(), Some(Id(2)), false).unwrap();
		assert_eq!(
			(server.effect_sku, server.frame_sku),
			(Some(Id(12)), Some(Id(11)))
		);
		let decoration = server
			.user
			.cosmetics
			.as_deref()
			.unwrap()
			.decoration
			.as_ref()
			.unwrap();
		assert_eq!(decoration.asset, "b".repeat(32));
		// The server member's name style replaces the account's in that server.
		let style = server
			.user
			.cosmetics
			.as_deref()
			.unwrap()
			.name_style
			.as_ref();
		assert_eq!(
			style.map(|style| (style.font, &style.colors[..])),
			Some((13, &[2, 3][..]))
		);
		let mut value = value;
		let object = value.as_object_mut().unwrap();
		object.remove("guild_member");
		object.remove("guild_member_profile");
		let account = decode_profile(value.to_string().as_bytes(), None, false).unwrap();
		assert_eq!(
			(account.effect_sku, account.frame_sku),
			(Some(Id(10)), Some(Id(11)))
		);
		assert!(account.valid() && account.effect.is_none());
		let odd = json!({"user":{"id":"1","username":"n"},"user_profile":{"profile_effect":"x","collectibles":{"a":1}}});
		let odd = decode_profile(odd.to_string().as_bytes(), None, false).unwrap();
		assert!(odd.effect_sku.is_none() && odd.frame_sku.is_none() && !odd.limited);
	}
	#[test]
	fn benign_omissions_do_not_warn_but_missing_editable_fields_block_editing() {
		let decode = |value: &serde_json::Value, guild: Option<Id>, with_mutuals: bool| {
			decode_profile(value.to_string().as_bytes(), guild, with_mutuals).unwrap()
		};
		let mut value = json!({"user":{"id":"1","username":"synthetic"},"user_profile":{"bio":"About"},"mutual_guilds":null,"mutual_friends":null});
		for with_mutuals in [false, true] {
			let profile = decode(&value, None, with_mutuals);
			assert!(!profile.limited && !profile.edit_incomplete);
			assert_eq!(profile.bio, "About");
		}
		for field in ["badges", "guild_badges", "connected_accounts"] {
			let mut partial = value.clone();
			partial[field] = serde_json::Value::Null;
			let profile = decode(&partial, None, false);
			assert!(!profile.limited && !profile.edit_incomplete, "{field}");
		}
		let mut partial = value.clone();
		partial["user_profile"] = serde_json::Value::Null;
		let profile = decode(&partial, None, false);
		assert!(!profile.limited && profile.edit_incomplete);
		// Over-cap summary lists are truncated by design, not load failures.
		value["mutual_guilds"] = json!(vec![json!({"id":"2"}); 51]);
		let profile = decode(&value, None, false);
		assert!(!profile.limited && profile.mutual_guilds.len() == 50);
		value["mutual_guilds"] = json!({});
		assert!(decode_profile(value.to_string().as_bytes(), None, false).is_err());
		// Bot shape: no account profile metadata and null summary lists.
		let bot = json!({"user":{"id":"9","username":"bot","bot":true},"badges":null,"connected_accounts":null,"mutual_guilds":null,"mutual_friends":null});
		let bot = decode(&bot, None, true);
		assert!(!bot.limited && bot.edit_incomplete);
		// A requested server with no member back still shows the global card.
		let mut value =
			json!({"user":{"id":"1","username":"synthetic"},"user_profile":{"bio":"About"}});
		let profile = decode(&value, Some(Id(2)), true);
		assert!(profile.guild.is_none() && !profile.limited && profile.edit_incomplete);
		// Member without server-profile metadata: bio falls back, editing stays blocked.
		value = json!({"user":{"id":"1","username":"synthetic"},"user_profile":{},"guild_member":{"roles":[],"nick":"Nick","bio":"Member bio"}});
		let profile = decode(&value, Some(Id(2)), false);
		let guild = profile.guild.as_ref().unwrap();
		assert_eq!(guild.bio, "Member bio");
		assert!(!profile.limited && profile.edit_incomplete);
		// Crowded lists keep their caps; a badge without a description still decodes.
		let crowded = json!({"user":{"id":"1","username":"synthetic"},"user_profile":{},
			"badges":vec![json!({"id":"b"}); 17],"guild_badges":vec![json!({"id":"g","description":"d"}); 17],
			"connected_accounts":vec![json!({"type":"github"}); 17],
			"guild_member":{"roles":(1..=513).map(|id| id.to_string()).collect::<Vec<_>>()},"guild_member_profile":{"guild_id":"2"}});
		let profile = decode(&crowded, Some(Id(2)), false);
		assert!(!profile.limited && !profile.edit_incomplete);
		assert_eq!(profile.badges.len(), 16);
		assert_eq!(profile.badges[0].description, "b");
		assert_eq!(profile.connections.len(), 16);
		assert_eq!(profile.guild.as_ref().unwrap().roles.len(), 512);
		// Truncated editable text is the genuine incompleteness that still flags.
		let truncated = json!({"user":{"id":"1","username":"synthetic"},"user_profile":{"bio":"x".repeat(2000)}});
		let profile = decode(&truncated, None, false);
		assert!(profile.limited && profile.edit_incomplete);
		assert_eq!(profile.bio.chars().count(), 1024);
	}
	/// The official client reads `private` from the profile response (unofficial).
	#[test]
	fn private_profiles_are_flagged_and_public_ones_are_not() {
		let private = json!({"user":{"id":"1","username":"misha"},"private":true,"mutual_guilds":[{"id":"2"}]});
		let profile = decode_profile(private.to_string().as_bytes(), None, true).unwrap();
		assert!(profile.private);
		assert!(profile.bio.is_empty() && profile.badges.is_empty());
		assert!(!profile.limited && profile.edit_incomplete);
		let public = json!({"user":{"id":"1","username":"misha"}});
		assert!(
			!decode_profile(public.to_string().as_bytes(), None, true)
				.unwrap()
				.private
		);
	}
	#[test]
	fn profile_metadata_is_bounded_and_guild_identity_is_checked() {
		let value = json!({"user":{"id":"1","username":"name","global_name":"Display","avatar":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","bio":"global bio","primary_guild":{"identity_guild_id":"2","identity_enabled":true,"tag":"SRN","badge":"ffffffffffffffffffffffffffffffff"}},
            "user_profile":{"bio":"About me","pronouns":"they/them","banner":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","accent_color":123,"theme_colors":[1193046,16777215]},
            "guild_member":{"roles":["8","7"],"nick":"Server name","avatar":"cccccccccccccccccccccccccccccccc","joined_at":"2026-01-01T00:00:00Z"},
            "guild_member_profile":{"guild_id":2,"banner":"dddddddddddddddddddddddddddddddd","bio":"Server bio"},
            "badges":[{"id":"badge","description":"Synthetic badge","icon":"eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee"}],"connected_accounts":[{"type":"github","name":"synthetic","verified":true}],"mutual_guilds":[{"id":"2","nick":"Server name"}],"mutual_friends":[{"id":"3","username":"friend","global_name":"Mutual Friend","avatar":"abababababababababababababababab"}]});
		let profile = decode_profile(value.to_string().as_bytes(), Some(Id(2)), true).unwrap();
		assert_eq!(profile.user.name, "Display");
		assert_eq!(profile.username, "name");
		assert_eq!(profile.bio, "About me");
		assert!(
			profile
				.banner_key()
				.unwrap()
				.starts_with("member-banner-2-1-")
		);
		assert!(profile.avatar_key().starts_with("member-avatar-2-1-"));
		assert_eq!(profile.guild.as_ref().unwrap().bio, "Server bio");
		assert_eq!(profile.guild.as_ref().unwrap().roles, [Id(7), Id(8)]);
		assert_eq!(profile.theme_colors, Some([0x123456, 0xffffff]));
		let clan = profile.clan.as_ref().unwrap();
		assert_eq!((clan.guild, clan.tag.as_str()), (Id(2), "SRN"));
		assert_eq!(profile.user.primary_guild.as_deref(), Some(clan));
		assert_eq!(profile.mutual_friends[0].name, "Mutual Friend");
		assert_eq!(
			clan.badge_key().as_deref(),
			Some("clan-2-ffffffffffffffffffffffffffffffff")
		);
		assert_eq!(
			profile.badges[0].icon_key().as_deref(),
			Some("badge-eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee")
		);
		assert!(profile.valid());
		let disabled = json!({"user":{"id":"1","username":"n","clan":{"identity_guild_id":"2","identity_enabled":false,"tag":"OFF"}},
            "user_profile":{"theme_colors":[1,2,3]},"badges":[{"id":"b","description":"d","icon":"../evil"}]});
		let profile = decode_profile(disabled.to_string().as_bytes(), None, true).unwrap();
		assert!(profile.clan.is_none());
		assert!(profile.theme_colors.is_none());
		assert!(profile.badges[0].icon.is_none());
		let too_bright =
			json!({"user":{"id":"1","username":"n"},"user_profile":{"theme_colors":[16777216,0]}});
		assert!(
			decode_profile(too_bright.to_string().as_bytes(), None, true)
				.unwrap()
				.theme_colors
				.is_none()
		);
		assert!(decode_profile(value.to_string().as_bytes(), Some(Id(3)), true).is_err());
		assert!(decode_profile(&vec![0; MAX_PROFILE_WIRE + 1], None, true).is_err());
		let huge = json!({"user":{"id":"1","username":"x".repeat(10000)},"user_profile":{"bio":"世".repeat(5000),"banner":"../invalid"},"mutual_guilds":vec![json!({"id":"2","nick":"文".repeat(300)});70]});
		let profile = decode_profile(huge.to_string().as_bytes(), None, true).unwrap();
		assert!(profile.valid());
		assert!(profile.limited);
		assert!(profile.banner.is_none());
		assert!(profile.mutual_guilds.len() <= 50);
		let no_metadata = decode_profile(
			br#"{"user":{"id":"1","username":"User"},"user_profile":null}"#,
			None,
			true,
		)
		.unwrap();
		assert!(!no_metadata.limited && no_metadata.edit_incomplete);

		let edit = model::ServerProfileEdit {
			nick: Some(Some("Server Nick".into())),
			bio: Some("Server bio".into()),
			pronouns: Some("they/them".into()),
			avatar: Some(None),
		};
		assert_eq!(
			encode_server_member_edit(&edit).unwrap(),
			json!({"nick":"Server Nick","avatar":null})
		);
		assert_eq!(
			encode_server_profile_edit(&edit).unwrap(),
			json!({"bio":"Server bio","pronouns":"they/them"})
		);
		assert_eq!(
			decode_server_member_ack(
				br#"{"user":{"id":"1","username":"n"},"avatar":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#,
				Id(1)
			)
			.unwrap()
			.as_deref(),
			Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
		);
		assert!(decode_server_member_ack(br#"{"user":{"id":"1","username":"n"}}"#, Id(1)).is_ok());
		assert!(decode_server_member_ack(br#"{"user":{"id":"2","username":"n"}}"#, Id(1)).is_err());
		assert!(decode_server_profile_ack(br#"{"guild_id":"2","bio":"x"}"#, Id(2)).is_ok());
		assert!(decode_server_profile_ack(br#"{"guild_id":"3","bio":"x"}"#, Id(2)).is_err());

		let guild_profile = decode_guild_tag_profile(
			Id(42),
			r##"{"id":"42","name":"Serein Guild","icon_hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","brand_color_primary":"#5865f2","description":"Native Rust client","tag":"SRN","badge_hash":"cccccccccccccccccccccccccccccccc","member_count":1200,"online_count":340,"traits":[{"label":"Rust","emoji_name":"🦀","position":1},{"label":"Chat","position":0},{"label":"   ","position":2}]}"##.as_bytes(),
		)
		.unwrap();
		assert_eq!(guild_profile.name, "Serein Guild");
		assert_eq!(guild_profile.brand_color, Some(0x5865f2));
		assert_eq!(guild_profile.tag.as_deref(), Some("SRN"));
		assert_eq!(guild_profile.traits.len(), 2);
		assert_eq!(guild_profile.traits[0].label, "Chat");
		assert_eq!(guild_profile.traits[1].label, "Rust");
		assert!(decode_guild_tag_profile(Id(42), br#"{"id":"99","name":"Wrong"}"#).is_err());
		assert!(decode_guild_tag_profile(Id(42), br#"{"id":"42","name":"   "}"#).is_err());
		// Implausible or inconsistent member counts are rejected.
		assert!(
			decode_guild_tag_profile(
				Id(42),
				r#"{"id":"42","name":"G","online_count":99999999,"member_count":150}"#.as_bytes()
			)
			.is_err()
		);
		assert!(
			decode_guild_tag_profile(
				Id(42),
				r#"{"id":"42","name":"G","member_count":20000000}"#.as_bytes()
			)
			.is_err()
		);
	}
}
