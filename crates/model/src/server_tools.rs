//! Bounded on-demand data behind the bans, AutoMod, soundboard, template, widget, access and
//! invite-link pages of the server settings.
use crate::{Id, User};

pub const BANS_PAGE: usize = 100;
pub const MAX_BANS: usize = 1000;
pub const MAX_REASON: usize = 512;
pub const MAX_RULES: usize = 64;
/// Custom word filters a server may hold; every other trigger allows one rule.
pub const MAX_KEYWORD_RULES: usize = 6;
pub const MAX_KEYWORDS: usize = 1000;
pub const MAX_KEYWORD_CHARS: usize = 60;
pub const MAX_PATTERNS: usize = 10;
pub const MAX_PATTERN_CHARS: usize = 260;
pub const MAX_ALLOWED: usize = 100;
pub const MAX_PRESET_ALLOWED: usize = 1000;
pub const MAX_MENTIONS: u8 = 50;
pub const MAX_BLOCK_MESSAGE: usize = 150;
pub const MAX_EXEMPT_ROLES: usize = 20;
pub const MAX_EXEMPT_CHANNELS: usize = 50;
pub const MAX_SOUNDS: usize = 128;
pub const MAX_SOUND_BYTES: usize = 512 * 1024;
pub const MAX_SOUND_URI: usize = 24 + 4 * MAX_SOUND_BYTES.div_ceil(3);
pub const MAX_TEMPLATES: usize = 16;
pub const MAX_SERVER_RULES: usize = 16;
pub const MAX_SERVER_RULE_CHARS: usize = 300;
/// Join requests must be approved by a moderator.
pub const MANUAL_APPROVAL: &str = "MEMBER_VERIFICATION_MANUAL_APPROVAL";
/// New members must accept the rules before they can talk.
pub const RULES_GATE: &str = "MEMBER_VERIFICATION_GATE_ENABLED";
pub const DISCOVERABLE: &str = "DISCOVERABLE";

#[derive(Clone)]
pub struct Ban {
	pub user: User,
	pub reason: Option<String>,
}
#[derive(Clone, Default)]
pub struct Bans {
	pub items: Vec<Ban>,
	pub query: String,
	/// The service filled the requested page; another page may exist.
	pub more: bool,
}

/// AutoMod trigger types this client can configure.
pub mod trigger {
	pub const KEYWORD: u8 = 1;
	pub const SPAM: u8 = 3;
	pub const PRESET: u8 = 4;
	pub const MENTIONS: u8 = 5;
	pub const PROFILE: u8 = 6;
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rule {
	/// None until the service has created the rule.
	pub id: Option<Id>,
	pub name: String,
	pub enabled: bool,
	pub trigger: u8,
	pub keywords: Vec<String>,
	pub patterns: Vec<String>,
	pub allowed: Vec<String>,
	pub presets: Vec<u8>,
	pub mention_limit: u8,
	pub raid_protection: bool,
	pub block: bool,
	pub block_message: String,
	pub alert: Option<Id>,
	pub timeout: Option<u32>,
	pub quarantine: bool,
	pub exempt_roles: Vec<Id>,
	pub exempt_channels: Vec<Id>,
	/// Holds a trigger or action this client cannot write back; it may be toggled or deleted.
	pub foreign: bool,
}
impl Rule {
	pub fn new(trigger: u8, name: String) -> Self {
		Self {
			name,
			enabled: true,
			trigger,
			mention_limit: 20,
			block: trigger != trigger::PROFILE,
			quarantine: trigger == trigger::PROFILE,
			..Self::default()
		}
	}
	/// Only custom words and mention spam rules may time a member out.
	pub fn can_time_out(&self) -> bool {
		matches!(self.trigger, trigger::KEYWORD | trigger::MENTIONS)
	}
	pub fn allowed_limit(&self) -> usize {
		if self.trigger == trigger::PRESET {
			MAX_PRESET_ALLOWED
		} else {
			MAX_ALLOWED
		}
	}
	/// Whether the rule can be saved: it has something to match and something to do.
	pub fn complete(&self) -> bool {
		(match self.trigger {
			trigger::KEYWORD | trigger::PROFILE => {
				!self.keywords.is_empty() || !self.patterns.is_empty()
			}
			trigger::PRESET => !self.presets.is_empty(),
			trigger::MENTIONS => self.mention_limit > 0,
			trigger::SPAM => true,
			_ => false,
		}) && (self.block || self.alert.is_some() || self.timeout.is_some() || self.quarantine)
	}
	pub fn valid(&self) -> bool {
		self.id.is_none_or(|id| id.0 != 0)
			&& line(&self.name, 1, 100)
			&& self.keywords.len() <= MAX_KEYWORDS
			&& self
				.keywords
				.iter()
				.all(|word| line(word, 1, MAX_KEYWORD_CHARS))
			&& self.patterns.len() <= MAX_PATTERNS
			&& self
				.patterns
				.iter()
				.all(|pattern| line(pattern, 1, MAX_PATTERN_CHARS))
			&& self.allowed.len() <= self.allowed_limit()
			&& self
				.allowed
				.iter()
				.all(|word| line(word, 1, MAX_KEYWORD_CHARS))
			&& self.presets.len() <= 3
			&& self.presets.iter().all(|preset| (1..=3).contains(preset))
			&& self.mention_limit <= MAX_MENTIONS
			&& line(&self.block_message, 0, MAX_BLOCK_MESSAGE)
			&& self.alert.is_none_or(|id| id.0 != 0)
			&& self
				.timeout
				.is_none_or(|value| (1..=crate::server_admin::MAX_TIMEOUT_SECONDS).contains(&value))
			&& self.exempt_roles.len() <= MAX_EXEMPT_ROLES
			&& self.exempt_channels.len() <= MAX_EXEMPT_CHANNELS
			&& self
				.exempt_roles
				.iter()
				.chain(&self.exempt_channels)
				.all(|id| id.0 != 0)
	}
	fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.name.capacity()
			+ self.block_message.capacity()
			+ [&self.keywords, &self.patterns, &self.allowed]
				.into_iter()
				.map(strings)
				.sum::<usize>()
			+ (self.exempt_roles.capacity() + self.exempt_channels.capacity()) * size_of::<Id>()
	}
}

#[derive(Clone)]
pub struct Sound {
	pub id: Id,
	pub name: String,
	/// 0.0 to 1.0.
	pub volume: f32,
	pub emoji: Option<String>,
	/// A custom emoji; kept on edits, shown by name.
	pub emoji_id: Option<Id>,
	pub available: bool,
	pub uploader: Option<User>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Template {
	pub code: String,
	pub name: String,
	pub description: String,
	pub uses: u64,
	/// The server changed since the template was last synced.
	pub dirty: bool,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Widget {
	pub enabled: bool,
	pub channel: Option<Id>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Access {
	/// Members apply and wait for approval instead of joining directly.
	pub apply: bool,
	pub discoverable: bool,
	pub rules_required: bool,
	pub rules: Vec<String>,
}
impl Access {
	pub fn valid(&self) -> bool {
		self.rules.len() <= MAX_SERVER_RULES
			&& self
				.rules
				.iter()
				.all(|rule| line(rule, 1, MAX_SERVER_RULE_CHARS))
	}
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Vanity {
	pub code: Option<String>,
	pub uses: u64,
}

#[derive(Clone)]
pub enum Action {
	LoadBans {
		query: String,
		after: Option<Id>,
	},
	Unban(Id),
	LoadRules,
	/// Creates the rule when it has no ID, otherwise replaces its settings.
	SaveRule(Box<Rule>),
	EnableRule {
		id: Id,
		enabled: bool,
	},
	DeleteRule(Id),
	LoadSounds,
	CreateSound {
		name: String,
		/// `data:audio/…;base64,` payload.
		sound: String,
		volume: f32,
		emoji: Option<String>,
	},
	EditSound {
		id: Id,
		name: String,
		volume: f32,
		emoji: Option<String>,
		emoji_id: Option<Id>,
	},
	DeleteSound(Id),
	LoadTemplate,
	CreateTemplate {
		name: String,
		description: String,
	},
	EditTemplate {
		code: String,
		name: String,
		description: String,
	},
	SyncTemplate(String),
	DeleteTemplate(String),
	LoadWidget,
	SetWidget(Widget),
	LoadAccess,
	SetAccess(Access),
	LoadVanity,
	SetVanity(String),
	SetModeratorMfa(bool),
}
impl Action {
	pub fn write(&self) -> bool {
		!matches!(
			self,
			Self::LoadBans { .. }
				| Self::LoadRules
				| Self::LoadSounds
				| Self::LoadTemplate
				| Self::LoadWidget
				| Self::LoadAccess
				| Self::LoadVanity
		)
	}
	pub fn sound(&self) -> bool {
		matches!(
			self,
			Self::LoadSounds
				| Self::CreateSound { .. }
				| Self::EditSound { .. }
				| Self::DeleteSound(_)
		)
	}
	pub fn ban(&self) -> bool {
		matches!(self, Self::LoadBans { .. } | Self::Unban(_))
	}
	/// Drops an upload payload before the action is retained for its response.
	pub fn drop_payload(&mut self) {
		if let Self::CreateSound { sound, .. } = self {
			*sound = String::new();
		}
	}
	pub fn valid(&self) -> bool {
		match self {
			Self::LoadBans { query, after } => {
				line(query, 0, 100) && after.is_none_or(|id| id.0 != 0)
			}
			Self::Unban(id) | Self::DeleteRule(id) | Self::DeleteSound(id) => id.0 != 0,
			Self::EnableRule { id, .. } => id.0 != 0,
			Self::SaveRule(rule) => !rule.foreign && rule.valid() && rule.complete(),
			Self::CreateSound {
				name,
				sound,
				volume,
				emoji,
			} => {
				valid_sound(name, *volume, emoji.as_deref())
					&& sound.len() <= MAX_SOUND_URI
					&& (sound.starts_with("data:audio/mpeg;base64,")
						|| sound.starts_with("data:audio/ogg;base64,"))
			}
			Self::EditSound {
				id,
				name,
				volume,
				emoji,
				..
			} => id.0 != 0 && valid_sound(name, *volume, emoji.as_deref()),
			Self::CreateTemplate { name, description } => valid_template(name, description),
			Self::EditTemplate {
				code,
				name,
				description,
			} => valid_code(code) && valid_template(name, description),
			Self::SyncTemplate(code) | Self::DeleteTemplate(code) | Self::SetVanity(code) => {
				valid_code(code)
			}
			Self::SetWidget(widget) => widget.channel.is_none_or(|id| id.0 != 0),
			Self::SetAccess(access) => access.valid(),
			_ => true,
		}
	}
}

#[derive(Clone)]
pub enum Result {
	Bans {
		page: Bans,
		append: bool,
	},
	Unbanned(Id),
	Rules(Vec<Rule>),
	Sounds(Vec<Sound>),
	Template(Option<Template>),
	Widget(Widget),
	Access(Access),
	/// None when the server has not unlocked a custom invite link.
	Vanity(Option<Vanity>),
	ModeratorMfa(bool),
}
impl Result {
	/// Whether this is the kind of answer `action` asks for.
	pub fn answers(&self, action: &Action) -> bool {
		match (action, self) {
			(Action::LoadBans { query, after }, Self::Bans { page, append }) => {
				page.query == *query && *append == after.is_some()
			}
			(Action::Unban(user), Self::Unbanned(id)) => user == id,
			(
				Action::LoadRules
				| Action::SaveRule(_)
				| Action::EnableRule { .. }
				| Action::DeleteRule(_),
				Self::Rules(_),
			)
			| (
				Action::LoadTemplate
				| Action::CreateTemplate { .. }
				| Action::EditTemplate { .. }
				| Action::SyncTemplate(_)
				| Action::DeleteTemplate(_),
				Self::Template(_),
			)
			| (Action::LoadWidget | Action::SetWidget(_), Self::Widget(_))
			| (Action::LoadAccess | Action::SetAccess(_), Self::Access(_))
			| (Action::LoadVanity | Action::SetVanity(_), Self::Vanity(_)) => true,
			(action, Self::Sounds(_)) => action.sound(),
			(Action::SetModeratorMfa(want), Self::ModeratorMfa(have)) => want == have,
			_ => false,
		}
	}
	pub fn bytes(&self) -> usize {
		match self {
			Self::Bans { page, .. } => page.bytes(),
			Self::Rules(rules) => rules.iter().map(Rule::bytes).sum(),
			Self::Sounds(sounds) => sounds
				.iter()
				.map(|sound| {
					size_of::<Sound>()
						+ sound.name.capacity()
						+ sound.emoji.as_ref().map_or(0, String::capacity)
						+ sound.uploader.as_ref().map_or(0, User::heap_bytes)
				})
				.sum(),
			Self::Template(Some(template)) => {
				template.code.capacity()
					+ template.name.capacity()
					+ template.description.capacity()
			}
			Self::Access(access) => strings(&access.rules),
			_ => 0,
		}
	}
	pub fn valid(&self) -> bool {
		match self {
			Self::Bans { page, .. } => page.valid(),
			Self::Unbanned(id) => id.0 != 0,
			Self::Rules(rules) => {
				rules.len() <= MAX_RULES
					&& rules.iter().all(|rule| rule.id.is_some() && rule.valid())
			}
			Self::Sounds(sounds) => {
				sounds.len() <= MAX_SOUNDS
					&& sounds.iter().all(|sound| {
						sound.id.0 != 0
							&& line(&sound.name, 0, 32)
							&& (0.0..=1.0).contains(&sound.volume)
							&& sound
								.uploader
								.as_ref()
								.is_none_or(|user| user.heap_bytes() <= 1024)
					})
			}
			Self::Template(template) => template
				.as_ref()
				.is_none_or(|template| valid_code(&template.code)),
			Self::Access(access) => access.valid(),
			Self::Vanity(vanity) => vanity
				.as_ref()
				.and_then(|vanity| vanity.code.as_ref())
				.is_none_or(|code| valid_code(code)),
			_ => true,
		}
	}
}
impl Bans {
	pub fn bytes(&self) -> usize {
		self.query.capacity()
			+ self
				.items
				.iter()
				.map(|ban| {
					size_of::<Ban>()
						+ ban.user.heap_bytes()
						+ ban.reason.as_ref().map_or(0, String::capacity)
				})
				.sum::<usize>()
	}
	pub fn valid(&self) -> bool {
		self.items.len() <= BANS_PAGE
			&& self.items.iter().all(|ban| {
				ban.user.id.0 != 0
					&& ban.user.heap_bytes() <= 1024
					&& ban
						.reason
						.as_ref()
						.is_none_or(|reason| reason.chars().count() <= MAX_REASON)
			})
	}
}

/// The loaded pages; each is dropped with the settings window.
#[derive(Default)]
pub struct Loaded {
	pub bans: Option<Bans>,
	pub rules: Option<Vec<Rule>>,
	pub sounds: Option<Vec<Sound>>,
	pub template: Option<Option<Template>>,
	pub widget: Option<Widget>,
	pub access: Option<Access>,
	pub vanity: Option<Option<Vanity>>,
}
impl Loaded {
	pub fn accept(&mut self, result: Result) {
		match result {
			Result::Bans { page, append } => match &mut self.bans {
				Some(bans) if append && bans.query == page.query => {
					let room = MAX_BANS.saturating_sub(bans.items.len());
					for ban in page.items.into_iter().take(room) {
						if bans.items.iter().all(|row| row.user.id != ban.user.id) {
							bans.items.push(ban);
						}
					}
					bans.more = page.more && bans.items.len() < MAX_BANS;
				}
				_ => self.bans = Some(page),
			},
			Result::Unbanned(user) => {
				if let Some(bans) = &mut self.bans {
					bans.items.retain(|ban| ban.user.id != user);
				}
			}
			Result::Rules(rules) => self.rules = Some(rules),
			Result::Sounds(sounds) => self.sounds = Some(sounds),
			Result::Template(template) => self.template = Some(template),
			Result::Widget(widget) => self.widget = Some(widget),
			Result::Access(access) => self.access = Some(access),
			Result::Vanity(vanity) => self.vanity = Some(vanity),
			Result::ModeratorMfa(_) => {}
		}
	}
}

/// Splits a word list typed with commas or new lines, dropping blanks and repeats.
pub fn split_words(text: &str, commas: bool) -> Vec<String> {
	let mut words: Vec<String> = Vec::new();
	for word in text.split(|c| c == '\n' || (commas && c == ',')) {
		let word = word.trim();
		if !word.is_empty() && !words.iter().any(|known| known == word) {
			words.push(word.to_owned());
		}
	}
	words
}
pub fn valid_code(code: &str) -> bool {
	(2..=64).contains(&code.len())
		&& code
			.bytes()
			.all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
}
pub fn valid_template(name: &str, description: &str) -> bool {
	!name.trim().is_empty()
		&& line(name, 1, 100)
		&& description.chars().count() <= 120
		&& !description.contains('\0')
}
fn valid_sound(name: &str, volume: f32, emoji: Option<&str>) -> bool {
	line(name, 2, 32)
		&& (0.0..=1.0).contains(&volume)
		&& emoji.is_none_or(|emoji| line(emoji, 1, 32))
}
fn line(value: &str, min: usize, max: usize) -> bool {
	value.len() <= max * 4
		&& (min..=max).contains(&value.chars().count())
		&& !value.chars().any(char::is_control)
}
fn strings(values: &Vec<String>) -> usize {
	values.capacity() * size_of::<String>() + values.iter().map(String::capacity).sum::<usize>()
}
