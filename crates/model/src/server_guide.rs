//! Server Guide: the welcome message, first tasks and resource channels a community shows its
//! new members. Restricted normal-user data; nothing here is documented for bots.
use crate::{GuildTagProfile, Id, ReactionEmoji, User};

/// Guild member flags for the guide's tasks.
pub const STARTED_HOME_ACTIONS: u64 = 1 << 5;
pub const COMPLETED_HOME_ACTIONS: u64 = 1 << 6;
/// Discord shows the welcome message and tasks for a member's first week.
pub const NEW_MEMBER_SECONDS: i64 = 7 * 24 * 60 * 60;
pub const MAX_TASKS: usize = 25;
pub const MAX_RESOURCES: usize = 25;
pub const MAX_TITLE: usize = 100;
pub const MAX_MESSAGE: usize = 1000;

/// What completes a task: opening its channel, or writing there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
	View,
	Chat,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
	pub channel: Id,
	pub kind: TaskKind,
	pub title: String,
	pub emoji: Option<ReactionEmoji>,
	pub icon: Option<ImageHash>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resource {
	pub channel: Id,
	pub title: String,
	pub description: Option<String>,
	pub emoji: Option<ReactionEmoji>,
	pub icon: Option<ImageHash>,
}
#[derive(Clone, Default)]
pub struct Guide {
	/// The member who signed the welcome message, once their profile was read.
	pub author: Option<User>,
	pub author_id: Option<Id>,
	/// The server's public card, when it was read.
	pub profile: Option<GuildTagProfile>,
	/// Discord's template text; `[@username]` stands for the reader.
	pub message: Option<String>,
	pub tasks: Vec<Task>,
	pub resources: Vec<Resource>,
	/// Channels whose task this account already completed.
	pub completed: Vec<Id>,
}
impl Guide {
	pub fn valid(&self) -> bool {
		self.tasks.len() <= MAX_TASKS
			&& self.resources.len() <= MAX_RESOURCES
			&& self.completed.len() <= MAX_TASKS
			&& self.profile.as_ref().is_none_or(GuildTagProfile::valid)
	}
	pub fn done(&self, channel: Id) -> bool {
		self.completed.contains(&channel)
	}
	/// Finished tasks and how many there are.
	pub fn progress(&self) -> (usize, usize) {
		let done = self.tasks.iter().filter(|t| self.done(t.channel)).count();
		(done, self.tasks.len())
	}
	pub fn bytes(&self) -> usize {
		let emoji = |e: &Option<ReactionEmoji>| {
			e.as_ref()
				.and_then(|e| e.name.as_ref())
				.map_or(0, String::capacity)
		};
		size_of::<Self>()
			+ self.author.as_ref().map_or(0, User::heap_bytes)
			+ self.profile.as_ref().map_or(0, GuildTagProfile::bytes)
			+ self.message.as_ref().map_or(0, String::capacity)
			+ self.completed.capacity() * size_of::<Id>()
			+ self
				.tasks
				.iter()
				.map(|t| size_of::<Task>() + t.title.capacity() + emoji(&t.emoji))
				.sum::<usize>()
			+ self
				.resources
				.iter()
				.map(|r| {
					size_of::<Resource>()
						+ r.title.capacity()
						+ r.description.as_ref().map_or(0, String::capacity)
						+ emoji(&r.emoji)
				})
				.sum::<usize>()
	}
}

/// A CDN image hash in 17 bytes instead of a heap string.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ImageHash {
	animated: bool,
	value: u128,
}
impl ImageHash {
	pub fn parse(hash: &str) -> Option<Self> {
		crate::valid_avatar_hash(hash).then_some(())?;
		let hex = hash.strip_prefix("a_");
		Some(Self {
			animated: hex.is_some(),
			value: u128::from_str_radix(hex.unwrap_or(hash), 16).ok()?,
		})
	}
}
impl std::fmt::Display for ImageHash {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		let prefix = if self.animated { "a_" } else { "" };
		write!(f, "{prefix}{:032x}", self.value)
	}
}
impl From<ImageHash> for String {
	fn from(hash: ImageHash) -> Self {
		hash.to_string()
	}
}
impl TryFrom<String> for ImageHash {
	type Error = &'static str;
	fn try_from(hash: String) -> Result<Self, Self::Error> {
		Self::parse(&hash).ok_or("invalid image hash")
	}
}

/// Artwork and the rules channel used by the guide and onboarding pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Look {
	pub home_header: Option<ImageHash>,
	pub discovery_splash: Option<ImageHash>,
	pub splash: Option<ImageHash>,
	pub rules_channel: Option<Id>,
}
