//! Single UI-thread state owner. Adapters deliver generation-tagged typed events.
pub mod application_commands;
pub mod archives;
pub mod auth;
pub mod captcha;
pub mod channel_actions;
pub mod emoji_frecency;
pub mod fingerprint;
pub mod forum;
pub mod game_mentions;
pub mod gifs;
pub mod guild_creation;
pub mod guild_folders;
#[cfg(feature = "transport")]
pub mod network_bypass;
pub mod permissions;
pub mod stickers;
pub use permissions::ChannelAccess;
#[cfg(test)]
mod permissions_tests;

mod forwarding;
pub mod interactions;
pub mod invites;
pub mod member_search;
pub mod message_actions;
pub mod message_requests;
pub mod messaging_permissions;
pub mod notifications;
pub mod polls;
pub mod preload;
pub mod presence;
pub mod profile;
pub mod reactions;
pub mod read_state;
mod replies;
pub use replies::{HistoryNavigation, LinkResolution, ParkedReplies, Reply, ReplyDeletions};
pub mod beside;
pub mod channel_list;
pub mod group_actions;
pub mod onboarding;
pub mod resident;
pub mod screen;
pub mod search;
pub mod server_actions;
pub mod server_admin;
pub mod server_audit_log;
pub mod server_guide;
pub mod server_integrations;
pub mod server_roles;
pub mod server_settings;
pub mod slowmode;
pub mod startup_cache;
pub mod thread_previews;
mod thread_starter;
mod threads;
mod trail;
#[doc(hidden)]
pub use trail::Trail;
pub mod typing;
pub mod user_actions;
pub mod verification;
mod view_revisions;
pub mod voice;
use model::*;
use session_cache::Timeline;
use std::collections::{BTreeMap, BTreeSet};
use trail::Place;

pub const MAX_DRAFT_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_CONTENT: usize = 2000;
/// Nitro and Nitro Classic accounts may send longer messages.
pub const MAX_PREMIUM_CONTENT: usize = 4000;
/// Discord accepts at most ten attachments per message.
pub const MAX_ATTACHMENTS: usize = 10;
pub const MAX_NAV: usize = model::account::MAX_ENTRIES;
/// Mark-all-read pairs per command (16 KiB); the rest stay unread for another choice.
pub const MAX_BULK_ACK: usize = 1024;
const MAX_VIEWED_SERVERS: usize = 1024;
pub const MAX_MEMBER_PRESENCE_BYTES: usize = 128 * 1024;
pub const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;
pub const EVENT_SLOTS: usize = 8; // UI drain batch; reliable events share a 32 MiB byte budget.
pub const COMMAND_SLOTS: usize = 16; // ordinary commands <=16 KiB; bulk DM settings <=33 KiB; channel edit <=128 KiB; group icon <=350 KiB
/// A write the full queue refused. Nothing was sent, so it must not end the session the way
/// `Failure::Capacity` does in the write completion handlers.
const WRITE_QUEUE_FULL: auth::Failure =
	auth::Failure::ProtocolAt("Work queue full; action was not sent");
/// Upper bound charged for a non-send command the write queue turned away (`Event::Rejected`):
/// a sticker upload's 512 KiB file plus its bounded metadata is the largest one admitted.
const REJECTED_COMMAND_BYTES: usize = 640 * 1024;
/// Charge for rejected writes that carry only ids or one bounded message text (a mark-all-read
/// batch is at most 1,024 id pairs, a poll vote at most 10 answer ids).
const REJECTED_SMALL_COMMAND_BYTES: usize = 64 * 1024;
/// A send the full write queue turned away; the connection reports it by nonce alone.
pub const SENDING_TOO_FAST: auth::Failure =
	auth::Failure::ProtocolAt("Sending too fast; message was not sent");

pub enum Command {
	Polls(polls::Request),
	PollVoters(polls::VotersRequest),
	StickerPacks,
	Sticker(Id),
	Interaction(interactions::Request),
	ApplicationCommands {
		channel: Id,
		guild: Option<Id>,
		/// Whether a guild/channel index exists for this conversation (guild or
		/// bot DM). Regular and group DMs fetch only the account index.
		channel_index: bool,
		request: u64,
	},
	MemberSearch(member_search::Request),
	MessagingPermissions {
		request: u64,
		change: Option<model::messaging_permissions::Change>,
	},
	ChannelAction {
		guild: Id,
		channel: Id,
		request: u64,
		action: channel_actions::Action,
	},
	ServerAdmin {
		guild: Id,
		request: u64,
		action: Box<model::server_admin::Action>,
	},
	ServerSettings {
		guild: Id,
		request: u64,
		edit: Option<Box<model::server_settings::Edit>>,
	},
	Onboarding {
		guild: Id,
		request: u64,
		action: onboarding::Action,
	},
	SendServerInvite {
		guild: Id,
		user: Id,
		code: String,
		nonce: String,
		request: u64,
	},
	/// None loads the current settings; Some saves the complete folder layout.
	/// Load, or save `(loaded base, desired)` if Discord still has the base folders.
	GuildFolders(
		Option<(
			model::guild_folders::Settings,
			model::guild_folders::Settings,
		)>,
	),
	GroupAction {
		action: group_actions::Action,
		request: u64,
	},
	ServerAction {
		action: server_actions::Action,
		request: u64,
	},
	/// One opt-in channel list settings write.
	ChannelList {
		request: u64,
		write: Box<channel_list::Write>,
		latest: channel_list::Latest,
	},
	UserAction {
		action: user_actions::Action,
		request: u64,
		captcha: Option<Box<captcha::Retry>>,
	},
	JoinInvite {
		code: String,
		request: u64,
		captcha: Option<Box<captcha::Retry>>,
	},
	CreateGuild {
		request: guild_creation::Request,
		sequence: u64,
	},
	Invite {
		code: String,
	},
	CreatePost {
		parent: Id,
		guild: Id,
		title: String,
		content: String,
		/// Forum tag IDs applied to the new post.
		tags: Vec<Id>,
		/// Filenames staged for the starter message, in selection order; empty sends text only.
		attachments: Vec<String>,
		request: u64,
	},
	ForumSummaries {
		channels: Vec<Id>,
		request: u64,
	},
	ForumPosts {
		parent: Id,
		guild: Id,
		offset: usize,
		request: u64,
	},
	Archives {
		parent: Id,
		guild: Id,
		kind: model::archives::Kind,
		before: Option<model::archives::Cursor>,
		request: u64,
	},
	Pins {
		channel: Id,
		before: Option<i128>,
		request: u64,
	},
	Search {
		channel: Id,
		guild: Option<Id>,
		query: String,
		before: Option<Id>,
		offset: u32,
		/// Oldest messages first; page one then starts at the earliest match.
		oldest: bool,
		request: u64,
	},
	CancelSearch,
	/// The message the selected thread hangs off, read from its parent channel.
	ThreadStarter {
		thread: Id,
		parent: Id,
		request: u64,
	},
	/// The card under a thread's starter: its latest message, and its channel when unloaded.
	ThreadPreview {
		guild: Id,
		thread: Id,
		needs_channel: bool,
		request: u64,
	},
	/// The opening messages of pending message requests.
	MessageRequestPreviews {
		channels: Vec<Id>,
		request: u64,
	},
	Gifs {
		query: Option<String>,
		request: u64,
	},
	CancelGifs,
	GifFavorites {
		request: u64,
		change: Option<(model::Gif, bool)>,
	},
	/// Saves batched emoji uses to the account's frecency settings (unofficial).
	EmojiFrecency {
		request: u64,
		uses: Vec<emoji_frecency::EmojiUse>,
	},
	MarkRead {
		channel: Id,
		message: Id,
		request: u64,
		manual: bool,
		/// Private mark-unread badge. `None` omits the field. Discord does not calculate it.
		mention_count: Option<u32>,
	},
	MarkGuildRead {
		guild: Id,
		request: u64,
	},
	/// Documented Trigger Typing Indicator for this account; see `State::prepare_typing`.
	Typing {
		channel: Id,
	},
	/// Latest message per unread channel, at most `MAX_BULK_ACK`.
	MarkAllRead {
		request: u64,
		channels: Vec<(Id, Id)>,
	},
	Reactions(reactions::Command),
	Profile {
		user: Id,
		guild: Option<Id>,
		request: u64,
		with_mutuals: bool,
		/// Hidden effects and frames skip their optional catalog read.
		cosmetics: model::CosmeticPreferences,
	},
	CancelProfile,
	/// Public server tag profile shown when clicking a user's guild tag.
	GuildTagProfile {
		guild: Id,
		request: u64,
	},
	/// The account's own badge order and hidden set; one explicit write.
	BadgeSettings {
		request: u64,
		settings: model::badges::BadgeSettings,
	},
	StreamPreview {
		guild: Id,
		channel: Id,
		user: Id,
		request: u64,
	},
	/// None loads the account's global profile; Some writes only explicitly changed fields.
	EditProfile {
		user: Id,
		request: u64,
		changes: Option<model::ProfileEdit>,
	},
	/// None loads the account's profile in `guild`; Some writes only explicitly changed fields.
	EditServerProfile {
		user: Id,
		guild: Id,
		request: u64,
		changes: Option<model::ServerProfileEdit>,
	},
	Voice(voice::Command),
	Stage(voice::StageCommand),
	Members {
		thread: bool,
		guild: Option<Id>,
		channel: Option<Id>,
		request: u64,
		list_id: Option<String>,
		ranges: Vec<[usize; 2]>,
	},
	History {
		channel: Id,
		before: Option<Id>,
		after: Option<Id>,
		request: u64,
	},
	/// The command a click would send, sent early on intent and answered by that command's own
	/// event: a conversation's recent `History` page or a `Profile`.
	Prefetch(Box<Command>),
	Forward {
		source: Id,
		message: Id,
		guild: Option<Id>,
		channel: Id,
		nonce: String,
	},
	Send {
		sticker: Option<Id>,
		channel: Id,
		content: String,
		nonce: String,
		reply: Option<Reply>,
	},
	/// One explicit resend of a challenged message with the user's solution; never automatic.
	VerifiedSend {
		sticker: Option<Id>,
		channel: Id,
		content: String,
		nonce: String,
		reply: Option<Reply>,
		captcha: Box<captcha::Retry>,
	},
	/// The user's solution for a challenged attachment send. It resumes the upload still
	/// waiting on it, so staged files are never transferred twice; never automatic.
	VerifiedUpload {
		channel: Id,
		nonce: String,
		captcha: Box<captcha::Retry>,
	},
	Edit {
		request: u64,
		channel: Id,
		message: Id,
		content: String,
		/// Empty content clears the caption of a message whose attachments remain.
		allow_empty: bool,
	},
	/// Remove all embeds from the signed-in user's own message: the existing flags
	/// OR SUPPRESS_EMBEDS (Edit Message requires echoing every previously set bit).
	ClearEmbeds {
		request: u64,
		channel: Id,
		message: Id,
		flags: u64,
	},
	Delete {
		channel: Id,
		message: Id,
	},
	Pin {
		request: u64,
		channel: Id,
		message: Id,
		pinned: bool,
	},
}
impl Command {
	/// Whether dispatching this command would write to Discord or the account, as
	/// opposed to reading or cancelling a read. Load-or-write commands count as
	/// writes only in their saving form. The desktop host refuses writes while the
	/// startup copy is shown, before READY has confirmed the session.
	pub fn sends_write(&self) -> bool {
		match self {
			Command::Polls(request) => !matches!(request.action, polls::Action::Read),
			Command::StickerPacks
			| Command::Sticker(_)
			| Command::ApplicationCommands { .. }
			| Command::MemberSearch(_)
			| Command::ForumSummaries { .. }
			| Command::ForumPosts { .. }
			| Command::Archives { .. }
			| Command::Pins { .. }
			| Command::Search { .. }
			| Command::CancelSearch
			| Command::ThreadStarter { .. }
			| Command::ThreadPreview { .. }
			| Command::Gifs { .. }
			| Command::CancelGifs
			| Command::Profile { .. }
			| Command::CancelProfile
			| Command::GuildTagProfile { .. }
			| Command::StreamPreview { .. }
			| Command::Members { .. }
			| Command::History { .. }
			| Command::Invite { .. } => false,
			Command::MessagingPermissions { change, .. } => change.is_some(),
			Command::GuildFolders(save) => save.is_some(),
			Command::GifFavorites { change, .. } => change.is_some(),
			Command::EditProfile { changes, .. } => changes.is_some(),
			Command::EditServerProfile { changes, .. } => changes.is_some(),
			Command::Reactions(command) => {
				matches!(command, reactions::Command::Set { .. })
			}
			Command::Prefetch(inner) => inner.sends_write(),
			Command::ServerSettings { edit, .. } => edit.is_some(),
			Command::Onboarding { action, .. } => {
				!matches!(action, onboarding::Action::Load { .. })
			}
			Command::UserAction { action, .. } => {
				!matches!(action, user_actions::Action::LoadNote(_))
			}
			Command::ChannelAction { action, .. } => !matches!(
				action,
				channel_actions::Action::Reference
					| channel_actions::Action::Load
					| channel_actions::Action::PostLoad
			),
			Command::ServerAdmin { action, .. } => action.write(),
			Command::Interaction(_)
			| Command::SendServerInvite { .. }
			| Command::GroupAction { .. }
			| Command::ServerAction { .. }
			| Command::ChannelList { .. }
			| Command::JoinInvite { .. }
			| Command::CreateGuild { .. }
			| Command::CreatePost { .. }
			| Command::EmojiFrecency { .. }
			| Command::MarkRead { .. }
			| Command::MarkGuildRead { .. }
			| Command::Typing { .. }
			| Command::MarkAllRead { .. }
			| Command::BadgeSettings { .. }
			| Command::Voice(_)
			| Command::Stage(_)
			| Command::Forward { .. }
			| Command::Send { .. }
			| Command::VerifiedSend { .. }
			| Command::VerifiedUpload { .. }
			| Command::Edit { .. }
			| Command::ClearEmbeds { .. }
			| Command::Delete { .. }
			| Command::Pin { .. } => true,
		}
	}
}
pub struct Startup {
	/// Discord's `premium_type`: 0 none, 1 Nitro Classic, 2 Nitro, 3 Nitro Basic.
	pub premium_type: u8,
	pub user: User,
	pub guilds: Vec<Guild>,
	pub channels: Vec<Channel>,
	pub permissions: model::permissions::Snapshot,
	pub read_state: read_state::Event,
	pub notifications: Option<notifications::Event>,
	pub session_dnd: Option<bool>,
	pub warnings: model::account::Warnings,
	/// Membership and archive metadata of the joined threads among `channels`.
	pub threads: Vec<model::threads::Change>,
}
impl Startup {
	/// Validate and build the permission mirror on the Gateway worker before enqueueing.
	pub fn prepare(mut self) -> Result<PreparedStartup, auth::Failure> {
		if self.bytes() > model::account::MAX_BYTES {
			return Err(auth::Failure::ProtocolAt(
				"Account startup exceeds safe capacity",
			));
		}
		let spare_bytes = (self.guilds.capacity() - self.guilds.len()) * size_of::<Guild>()
			+ (self.channels.capacity() - self.channels.len()) * size_of::<Channel>();
		let permissions = prepare_navigation(
			&self.user,
			&self.guilds,
			&self.channels,
			std::mem::take(&mut self.permissions),
			spare_bytes,
		)
		.map_err(auth::Failure::ProtocolAt)?;
		let bytes = self.bytes() + permissions.bytes() + size_of::<permissions::Permissions>();
		if bytes > model::account::MAX_BYTES {
			return Err(auth::Failure::ProtocolAt(
				"Account startup exceeds safe capacity",
			));
		}
		Ok(PreparedStartup {
			data: self,
			permissions,
			bytes,
			cached: false,
		})
	}
	/// Bytes retained by this event for the bounded capacity budget.
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ self.user.heap_bytes()
			+ self.permissions.bytes()
			+ self.guilds.capacity().saturating_sub(self.guilds.len()) * size_of::<Guild>()
			+ self.channels.capacity().saturating_sub(self.channels.len()) * size_of::<Channel>()
			+ self.guilds.iter().map(Guild::bytes).sum::<usize>()
			+ self.channels.iter().map(Channel::bytes).sum::<usize>()
			+ self.read_state.bytes()
			+ self.threads.capacity() * size_of::<model::threads::Change>()
			+ self
				.notifications
				.as_ref()
				.map_or(0, notifications::Event::bytes)
	}
}
pub struct PreparedStartup {
	data: Startup,
	permissions: permissions::Permissions,
	bytes: usize,
	/// Read from the local startup copy rather than received from the Gateway.
	cached: bool,
}
impl PreparedStartup {
	pub fn data(&self) -> &Startup {
		&self.data
	}
	pub fn permission_state(&self) -> &permissions::Permissions {
		&self.permissions
	}
	pub fn bytes(&self) -> usize {
		self.bytes
	}
}
impl std::ops::Deref for PreparedStartup {
	type Target = Startup;
	fn deref(&self) -> &Startup {
		&self.data
	}
}
fn prepare_navigation(
	user: &User,
	guilds: &[Guild],
	channels: &[Channel],
	permissions: model::permissions::Snapshot,
	spare_bytes: usize,
) -> Result<permissions::Permissions, &'static str> {
	if channels.len() + guilds.len() > MAX_NAV
		|| channels.iter().any(|c| c.recipients.len() > 64)
		|| guilds
			.iter()
			.any(|g| g.emojis.as_ref().is_some_and(|e| !valid_custom_emojis(e)))
		|| guilds.iter().any(|g| {
			g.stickers.as_ref().is_some_and(|s| {
				!valid_stickers(s, MAX_GUILD_STICKERS)
					|| s.iter().any(|sticker| sticker.guild_id != Some(g.id))
			})
		})
		|| guilds.iter().map(Guild::bytes).sum::<usize>()
			+ channels.iter().map(Channel::bytes).sum::<usize>()
			+ permissions.bytes()
			+ spare_bytes
			> model::account::MAX_BYTES
	{
		return Err("Account navigation exceeds safe capacity");
	}
	let guild_ids: BTreeSet<_> = guilds.iter().map(|guild| guild.id).collect();
	let channel_ids: BTreeSet<_> = channels.iter().map(|channel| channel.id).collect();
	if user.id.0 == 0
		|| guild_ids.len() != guilds.len()
		|| channel_ids.len() != channels.len()
		|| guild_ids.contains(&Id(0))
		|| channel_ids.contains(&Id(0))
		|| channels.iter().any(|channel| {
			channel
				.guild
				.is_some_and(|guild| !guild_ids.contains(&guild))
		}) {
		return Err("Invalid account navigation");
	}
	let mut permission_state = permissions::Permissions::default();
	permission_state.replace(permissions)?;
	if guilds.iter().map(Guild::bytes).sum::<usize>()
		+ channels.iter().map(Channel::bytes).sum::<usize>()
		+ permission_state.bytes()
		+ spare_bytes
		> model::account::MAX_BYTES
	{
		return Err("Account navigation exceeds safe capacity");
	}
	Ok(permission_state)
}
pub enum Event {
	Polls(polls::Event),
	PollVoters(polls::VotersPage),
	StickerEntitlement {
		user: Id,
		premium_type: Patch<u8>,
	},
	StickerPacks(Result<Vec<model::StickerPack>, auth::Failure>),
	Sticker {
		id: Id,
		result: Result<model::Sticker, auth::Failure>,
	},
	GuildStickers {
		guild: Id,
		stickers: Vec<model::Sticker>,
	},
	Interaction(interactions::Event),
	ApplicationCommands {
		channel: Id,
		request: u64,
		/// Commands plus an optional partial-failure: one index answered, the
		/// other failed without ending the session.
		result: Result<
			(
				Vec<model::application_commands::Command>,
				Option<auth::Failure>,
			),
			auth::Failure,
		>,
	},
	ApplicationCommandsChanged {
		guild: Option<Id>,
		application: Option<Id>,
	},
	MemberSearch {
		request: member_search::Request,
		result: Result<Vec<Member>, auth::Failure>,
	},
	Startup(Box<PreparedStartup>),
	StartupWarnings(model::account::Warnings),
	/// Redacted decode cause preceding a session failure; schema paths only, never remote values.
	FailureDetail(Box<str>),
	/// A command the connection's full write queue turned away. Only that command fails; the
	/// session stays up, so a burst of sends is held back instead of disconnecting.
	Rejected(Box<Command>),
	MessagingPermissions {
		request: u64,
		result: Result<model::messaging_permissions::Snapshot, auth::Failure>,
	},
	InviteChallenge {
		request: u64,
		challenge: Box<captcha::Challenge>,
	},
	ChannelAction(channel_actions::Event),
	ServerAdmin(server_admin::Event),
	ServerSettings(server_settings::Event),
	Onboarding(onboarding::Event),
	JoinInvite {
		request: u64,
		result: Result<model::JoinedTarget, auth::Failure>,
	},
	GuildJoined(Guild),
	GuildCreated {
		sequence: u64,
		result: Result<Id, auth::Failure>,
	},
	GuildFolders(Result<model::guild_folders::Settings, auth::Failure>),
	/// Discord says another session (or this one) changed account settings.
	AccountSettings {
		status: bool,
		folders: bool,
	},
	UserAction(user_actions::Event),
	ServerAction(server_actions::Event),
	ChannelList(channel_list::Event),
	GroupAction(group_actions::Event),
	Invite {
		code: String,
		result: Result<Box<model::InvitePreview>, auth::Failure>,
	},
	Typing(typing::Signal),
	/// Result of this account's own typing indicator; carries nothing to display.
	TypingSent(Result<(), auth::Failure>),
	PostCreated {
		parent: Id,
		request: u64,
		result: Result<Channel, auth::Failure>,
	},
	Archives {
		parent: Id,
		request: u64,
		result: Result<model::archives::Page, auth::Failure>,
	},
	ThreadStarter {
		thread: Id,
		request: u64,
		result: Result<Message, auth::Failure>,
	},
	/// The latest message (and, for an unloaded thread, its channel) under a thread card.
	ThreadPreview {
		thread: Id,
		request: u64,
		result: Result<thread_previews::Loaded, auth::Failure>,
	},
	MessageRequestPreviews {
		channels: Vec<Id>,
		request: u64,
		result: Result<Vec<Message>, auth::Failure>,
	},
	ForumSummaries {
		request: u64,
		results: Vec<(Id, Result<model::forum::Summary, auth::Failure>)>,
	},
	ForumPosts {
		parent: Id,
		request: u64,
		result: Result<model::forum::Page, auth::Failure>,
	},
	Search {
		channel: Id,
		request: u64,
		result: Result<search::Outcome, auth::Failure>,
	},
	Gifs {
		request: u64,
		result: Result<model::GifPage, auth::Failure>,
	},
	GifFavorites {
		request: u64,
		result: Result<Vec<model::Gif>, auth::Failure>,
		/// The account's frequently used emoji, read with the favorites (unofficial).
		frequent_emoji: emoji_frecency::Ranking,
	},
	EmojiFrecency {
		request: u64,
		result: Result<emoji_frecency::Ranking, auth::Failure>,
	},
	ReadState(read_state::Event),
	NotificationPreferences(notifications::Event),
	Reactions(reactions::Event),
	Profile {
		user: Id,
		guild: Option<Id>,
		request: u64,
		result: Result<Box<UserProfile>, auth::Failure>,
	},
	GuildTagProfile {
		guild: Id,
		request: u64,
		result: Result<Box<model::GuildTagProfile>, auth::Failure>,
	},
	StreamPreview {
		guild: Id,
		channel: Id,
		user: Id,
		request: u64,
		result: Result<String, auth::Failure>,
	},
	BadgeSettings {
		request: u64,
		result: Result<model::badges::BadgeSettings, auth::Failure>,
	},
	ProfileEdited {
		user: Id,
		request: u64,
		result: Result<Box<UserProfile>, auth::Failure>,
	},
	ServerProfileEdited {
		user: Id,
		guild: Id,
		request: u64,
		result: Result<Box<UserProfile>, auth::Failure>,
	},
	Voice(voice::Event),
	ChannelCreated(Channel),
	ChannelRestored(Channel),
	ChannelChanged(ChannelPatch),
	ThreadChanged {
		guild: Id,
		patch: ChannelPatch,
	},
	ThreadRemoved {
		guild: Id,
		id: Id,
	},
	ThreadsSync {
		guild: Id,
		parents: Option<Vec<Id>>,
		threads: Vec<Channel>,
		removed: Vec<Id>,
	},
	/// Membership or archive metadata of known threads.
	ThreadInfo {
		guild: Id,
		changes: Vec<model::threads::Change>,
	},
	GuildChanged(GuildPatch),
	GuildEmojis {
		guild: Id,
		emojis: Vec<CustomEmoji>,
	},
	Members(MemberList),
	DirectPresence(Vec<presence::Update>),
	/// Guild-scoped presence for DM recipients who are not friends.
	SharedGuildPresence(Vec<presence::Update>),
	/// READY and its supplement delivered every direct and shared presence they carry; anyone
	/// still shown from the startup copy without one is offline.
	PresenceBootstrapped,
	MemberPresence {
		guild: Id,
		channel: Id,
		request: u64,
		updates: Vec<MemberPresence>,
	},
	RecipientAdded {
		channel: Id,
		user: User,
	},
	RecipientRemoved {
		channel: Id,
		user: Id,
	},
	Ready {
		permissions: model::permissions::Snapshot,
		user: User,
		guilds: Vec<Guild>,
		channels: Vec<Channel>,
	},
	History {
		channel: Id,
		request: u64,
		older: bool,
		messages: Vec<Message>,
	},
	HistoryFailed {
		channel: Id,
		request: u64,
		failure: auth::Failure,
	},
	Message(Message),
	Patch(MessagePatch),
	Delete {
		channel: Id,
		id: Id,
	},
	DeleteBulk {
		channel: Id,
		ids: Vec<Id>,
	},
	/// A pin or unpin request finished; `Err` carries the service failure label.
	Edited {
		request: u64,
		channel: Id,
		message: Id,
		result: Result<Message, auth::Failure>,
	},
	Pinned {
		request: u64,
		channel: Id,
		message: Id,
		pinned: bool,
		result: Result<(), auth::Failure>,
	},
	SendResult {
		nonce: String,
		result: Result<Message, auth::Failure>,
	},
	/// Discord rate-limited this message (documented: a 429 request is not processed). The
	/// writer resends it after the service's wait, so it stays pending like on Discord.
	SendThrottled {
		nonce: String,
	},
	/// The service asked the user to solve a captcha before accepting this text message.
	SendChallenge {
		nonce: String,
		reply: Option<Reply>,
		challenge: Box<captcha::Challenge>,
	},
	Failure(auth::Failure),
	/// The service replaced this login's token in READY (unofficial). The application
	/// continues, and saves the login, with the new one; the state itself keeps no token.
	TokenRefreshed(std::sync::Arc<auth::SessionSecret>),
	Disconnected,
	Resumed,
	Resync,
	Unavailable(Id),
	PermissionsChanged,
	Permissions(permissions::Event),
}
pub struct Envelope {
	pub generation: u64,
	pub event: Event,
}
pub struct Pending {
	pub sticker: Option<Sticker>,
	pub channel: Id,
	pub content: String,
	/// The composer's raw text before send-time rewrites, when it differs
	/// from `content`, so restoring this row hands back the user's own text
	/// and the rewrites apply exactly once on the next send.
	pub draft_content: Option<String>,
	/// Filenames of the files uploaded with this message, in send order.
	pub attachments: Vec<String>,
	pub nonce: String,
	pub delivery: Delivery,
	pub confirmed: Option<Id>,
	/// The reply this send carried, so a failed row can restore it with the caption.
	pub reply: Option<Reply>,
	/// Why a rejected send was refused: a fixed local label, never remote text.
	pub reason: Option<&'static str>,
}
/// A send AutoMod blocked (documented codes 200000, 200001), in the official client's wording.
pub const AUTOMOD_BLOCKED: &str = "This can't be posted because it contains content blocked by this server. This may also be viewed by server owners.";
/// A send Discord's harmful link filter blocked (code 240000).
pub const HARMFUL_LINK_BLOCKED: &str =
	"This can't be posted because it contains a link Discord flagged as harmful.";
/// A send refused for missing channel permissions.
pub const SEND_FORBIDDEN: &str = "You do not have permission to send messages in this channel.";
impl Pending {
	/// Restoring this row would drop its reply target in favour of a different active one.
	pub fn reply_conflicts(&self, active: Option<Reply>) -> bool {
		self.reply
			.zip(active)
			.is_some_and(|(own, active)| own.target() != active.target())
	}
}
#[derive(Default)]
pub struct NavigationIndex {
	view_revisions: view_revisions::Revisions,
	invalidations: std::cell::Cell<u64>,
	bytes: std::cell::Cell<Option<(usize, usize, usize)>>,
	channels: std::cell::RefCell<BTreeMap<Id, usize>>,
	channel_stamp: std::cell::Cell<Option<(usize, usize)>>,
	guilds: std::cell::RefCell<BTreeMap<Id, usize>>,
	guild_stamp: std::cell::Cell<Option<(usize, usize)>>,
	direct_recipients: std::cell::RefCell<presence::DirectRecipients>,
}

/// The largest file Discord accepts in a channel, and what sets it.
#[derive(Clone, Copy)]
pub struct UploadLimit {
	pub bytes: u64,
	/// The server's Boost level raises the limit above the account's own.
	pub from_server: bool,
}

/// Where a text channel was left during this session.
/// `message` is absent when the reader was on the live edge.
#[derive(Clone, Copy)]
pub struct ReadingCursor {
	pub message: Option<Id>,
	pub inset: f32,
}

pub struct State {
	/// The signed-in account's Discord `premium_type`; 0 until READY reports one.
	pub premium_type: u8,
	pub stickers: stickers::Stickers,
	pub interactions: interactions::Interactions,
	pub application_commands: application_commands::Catalog,
	pub game_mentions: game_mentions::Catalog,
	pub messaging_permissions: messaging_permissions::Settings,
	pub guild_folders: Option<model::guild_folders::Settings>,
	pub folders_pending: bool,
	pub folders_error: Option<&'static str>,
	/// Discord reported a folder change since the last load.
	pub folders_stale: bool,
	pub user_actions: user_actions::Actions,
	pub server_actions: server_actions::Actions,
	pub channel_list: channel_list::ChannelList,
	pub channel_actions: channel_actions::Actions,
	pub server_settings: server_settings::Editor,
	pub onboarding: onboarding::Onboarding,
	pub server_guide: server_guide::ServerGuide,
	pub server_admin: server_admin::View,
	pub group_actions: group_actions::Actions,
	pub typing: typing::Typing,
	pub permissions: permissions::Permissions,
	pub archives: Option<archives::View>,
	pub posting: forum::Posting,
	pub posts: forum::Posts,
	/// The forum on screen, for its once-per-visit acknowledgement and card boundary.
	pub forum_visit: Option<forum::Visit>,
	pub archived_thread: Option<Id>,
	pub thread_starter: thread_starter::Starter,
	pub thread_previews: thread_previews::Previews,
	pub message_requests: message_requests::Previews,
	pub search: Option<search::SearchView>,
	pub search_request: u64,
	pub gifs: gifs::Gifs,
	pub emoji_frecency: emoji_frecency::EmojiFrecency,
	/// A pin changed in this channel; the pins view should be reloaded once.
	pub pins_changed: Option<Id>,
	pub message_actions: message_actions::MessageActions,
	pub polls: polls::Polls,
	pub search_target: Option<Id>,
	/// The next consumed `search_target` restores a saved inset instead of centering.
	pub restore_scroll: bool,
	/// A jump to the start has landed: the view opens at the conversation's top, above any
	/// thread starter. Only a landed jump sets it, so a failed request leaves nothing behind.
	pub start_jump: bool,
	/// The history request a jump to the start is waiting on. Other windows, such as an unread
	/// jump with an empty read marker, page from the same zero cursor.
	pub start_request: Option<u64>,
	/// The active range was fetched around a target, independently of its consumed scroll cue.
	pub history_targeted: bool,
	/// One exact target awaiting its history page; never a metadata cache.
	#[doc(hidden)]
	pub history_navigation: HistoryNavigation,
	/// A chat link waiting on the one bounded channel read that can admit its thread.
	#[doc(hidden)]
	pub link_resolution: LinkResolution,
	/// Session reading cursors. Missing means the channel has not been opened yet.
	pub reading: Vec<(Id, ReadingCursor)>,
	pub reply_deletions: ReplyDeletions,
	pub read_state: read_state::ReadState,
	pub startup_warnings: model::account::Warnings,
	pub notification_preferences: notifications::Preferences,
	pub reactions: reactions::Reactions,
	pub profile: Option<profile::ProfileView>,
	pub profile_request: u64,
	pub profile_cache: profile::ProfileCache,
	pub guild_tag: Option<profile::GuildTagView>,
	pub guild_tag_request: u64,
	pub guild_tag_cache: profile::GuildTagCache,
	/// Device preference for which profile cosmetics are shown and loaded.
	pub profile_cosmetics: model::CosmeticPreferences,
	pub own_profile: profile::OwnProfile,
	pub own_server_profile: profile::OwnServerProfile,
	pub badge_editor: profile::BadgeEditor,
	pub invites: invites::Cache,
	pub invite_join: invites::Join,
	pub guild_creation: guild_creation::Creation,
	pub voice: voice::State,
	pub generation: u64,
	pub auth: auth::AuthState,
	pub user: Option<User>,
	pub members: Option<MemberList>,
	pub member_chunks: MemberChunks,
	pub member_search: [member_search::View; 2],
	pub member_search_nonce: u64,
	/// Lowest member-search nonce that may reconcile a nickname block: lookups issued
	/// before an unconfirmed write cannot clear it.
	pub nickname_reconcile_after: u64,
	pub direct_presences: Vec<MemberPresence>,
	pub local_activities: Vec<model::RichActivity>,
	#[doc(hidden)]
	pub direct_presence_bytes: Option<(usize, usize)>,
	#[doc(hidden)]
	pub direct_presence_epoch: u64,
	/// A direct presence was dropped or evicted, or READY's presence was unavailable.
	#[doc(hidden)]
	pub direct_presence_lossy: bool,
	/// Users whose `direct_presences` record came from shared-guild presence, not the direct feed.
	#[doc(hidden)]
	pub shared_presence_users: BTreeSet<Id>,
	pub member_request: u64,
	pub guilds: Vec<Guild>,
	pub channels: Vec<Channel>,
	#[doc(hidden)]
	pub navigation_index: NavigationIndex,
	pub selected: Option<Id>,
	/// Session-local last opened direct or group message.
	#[doc(hidden)]
	pub last_viewed_dm: Option<Id>,
	/// Session-local guild/channel ID pairs, oldest visit first; at most 16 KiB.
	#[doc(hidden)]
	pub last_viewed_channels: Vec<(Id, Id)>,
	/// Conversation open at the last exit, until live navigation settles it or the user moves.
	#[doc(hidden)]
	pub reopening: Option<(Option<Id>, Id)>,
	/// Membership and archive metadata of known threads; one entry per thread channel.
	#[doc(hidden)]
	pub thread_info: BTreeMap<Id, model::threads::Info>,
	pub timeline: Timeline,
	pub preserve_deleted_messages: bool,
	pub resident: resident::Windows,
	/// The conversation shown beside the open one; see `beside`.
	pub beside: Option<Id>,
	pub preload: preload::Preload,
	pub freshness: Freshness,
	pub status: &'static str,
	/// User-copyable cause of the last session failure, cleared by the next READY.
	pub failure_detail: Option<Box<str>>,
	/// Stable English wording of `failure_detail` for the copied report when the detail is a
	/// Fluent key; `None` falls back to `failure_detail` itself.
	pub failure_report: Option<Box<str>>,
	pub drafts: BTreeMap<Id, String>,
	pub pending: Vec<Pending>,
	/// Discord rate-limited a send; the UI shows "sending too quickly" until dismissed.
	pub send_throttled: bool,
	/// The notice was dismissed for this burst; it returns only after the queue drains.
	#[doc(hidden)]
	pub send_throttle_seen: bool,
	#[doc(hidden)]
	pub slowmode_cooldowns: slowmode::Cooldowns,
	/// Search results run oldest first, sorted by Discord rather than per page.
	pub search_oldest: bool,
	pub send_verification: verification::SendVerification,
	pub reply: Option<Reply>,
	/// Reply targets of conversations left before sending; at most 64, session RAM only.
	#[doc(hidden)]
	pub parked_replies: ParkedReplies,
	pub send_sequence: u64,
	pub request: u64,
	pub history_before: Option<Id>,
	pub history_after: Option<Id>,
	pub newer_cursor: Option<Id>,
	pub newer_may_have_more: bool,
	pub history_pending: bool,
	pub older_exhausted: bool,
	pub gateway_connected: bool,
	/// The account shown came from the local startup copy and awaits its live READY.
	pub cached_startup: bool,
	/// Statuses shown from the startup copy that no live presence has confirmed yet.
	pub saved_presences: BTreeSet<Id>,
	pub revision: u64,
	pub demo: bool,
	#[doc(hidden)]
	pub trail: Trail,
}

const MEMBER_CHUNK: usize = 100;
const MEMBER_CACHE_BYTES: usize = 1024 * 1024;
const MEMBER_CACHE_CHUNKS: usize = 32;

/// Decoded member-list chunks for the open request. The gateway subscription stays on the
/// viewport. This cache is what the sidebar paints when the user scrolls back.
#[derive(Default)]
pub struct MemberChunks {
	request: u64,
	viewport: usize,
	anchor: Option<usize>,
	chunks: BTreeMap<usize, Vec<Option<MemberSlot>>>,
}

impl MemberChunks {
	fn clear(&mut self) {
		*self = Self::default();
	}

	pub(crate) fn set_member_nick(&mut self, user: Id, nick: Option<&str>) {
		let next = nick.map(str::to_owned);
		for slot in self.chunks.values_mut().flatten().flatten() {
			if let MemberSlot::Person(member) = slot
				&& member.user.id == user
			{
				member.nick.clone_from(&next);
			}
		}
	}

	fn slot(&self, index: usize) -> Option<&MemberSlot> {
		let start = (index / MEMBER_CHUNK) * MEMBER_CHUNK;
		self.chunks.get(&start)?.get(index - start)?.as_ref()
	}

	fn occupied(&self) -> bool {
		self.chunks
			.values()
			.any(|chunk| chunk.iter().any(|slot| slot.is_some()))
	}

	fn bytes(&self) -> usize {
		self.chunks
			.values()
			.flat_map(|chunk| chunk.iter().flatten())
			.map(MemberSlot::bytes)
			.sum()
	}

	fn merge(&mut self, list: &MemberList) {
		if !list.lazy {
			return;
		}
		if self.request != list.request {
			self.chunks.clear();
			self.anchor = None;
			self.request = list.request;
		}
		let pending_holes =
			list.freshness != Freshness::Fresh && list.slots.iter().all(|slot| slot.is_none());
		if !pending_holes {
			if self.anchor.is_none() && list.slots.iter().any(|slot| slot.is_some()) {
				self.anchor = Some((list.start / MEMBER_CHUNK) * MEMBER_CHUNK);
			}
			for (offset, slot) in list.slots.iter().enumerate() {
				let absolute = list.start.saturating_add(offset);
				let start = (absolute / MEMBER_CHUNK) * MEMBER_CHUNK;
				let chunk = self
					.chunks
					.entry(start)
					.or_insert_with(|| vec![None; MEMBER_CHUNK]);
				let relative = absolute - start;
				if relative < chunk.len() {
					chunk[relative] = slot.clone();
				}
			}
		}
	}

	fn look_at(&mut self, index: usize, ranges: &[[usize; 2]]) {
		self.viewport = index;
		self.evict(ranges);
	}

	fn evict(&mut self, ranges: &[[usize; 2]]) {
		let anchor = self.anchor;
		let protected = |start: usize| {
			anchor == Some(start)
				|| ranges
					.iter()
					.any(|[from, to]| start <= *to && start + MEMBER_CHUNK > *from)
		};
		let viewport_chunk = (self.viewport / MEMBER_CHUNK) * MEMBER_CHUNK;
		while self.chunks.len() > MEMBER_CACHE_CHUNKS || self.bytes() > MEMBER_CACHE_BYTES {
			let Some(victim) = self
				.chunks
				.keys()
				.copied()
				.filter(|start| !protected(*start))
				.max_by_key(|start| start.abs_diff(viewport_chunk))
			else {
				break;
			};
			self.chunks.remove(&victim);
		}
	}
}

/// Result of a back/forward step that landed. `command` is the optional history fetch.
pub struct NavStep {
	pub command: Option<Command>,
}

#[allow(
	clippy::large_enum_variant,
	reason = "returned once per navigation and matched at once"
)]
enum Apply {
	Opened(Option<Command>),
	AlreadyHere,
	Rejected(&'static str),
}

impl Default for State {
	fn default() -> Self {
		Self {
			premium_type: 0,
			stickers: Default::default(),
			interactions: Default::default(),
			application_commands: Default::default(),
			messaging_permissions: Default::default(),
			guild_folders: None,
			folders_pending: false,
			folders_error: None,
			folders_stale: false,
			user_actions: user_actions::Actions::default(),
			server_actions: server_actions::Actions::default(),
			channel_list: channel_list::ChannelList::default(),
			channel_actions: channel_actions::Actions::default(),
			server_settings: server_settings::Editor::default(),
			onboarding: onboarding::Onboarding::default(),
			server_guide: Default::default(),
			server_admin: server_admin::View::default(),
			group_actions: group_actions::Actions::default(),
			typing: typing::Typing::default(),
			permissions: permissions::Permissions::default(),
			archives: None,
			posting: forum::Posting::default(),
			posts: forum::Posts::default(),
			forum_visit: None,
			archived_thread: None,
			thread_starter: Default::default(),
			thread_previews: Default::default(),
			message_requests: Default::default(),
			search: None,
			search_request: 0,
			gifs: gifs::Gifs::default(),
			emoji_frecency: emoji_frecency::EmojiFrecency::default(),
			pins_changed: None,
			message_actions: Default::default(),
			polls: Default::default(),
			search_target: None,
			restore_scroll: false,
			start_jump: false,
			start_request: None,
			history_targeted: false,
			history_navigation: HistoryNavigation::default(),
			link_resolution: LinkResolution::default(),
			reading: Vec::new(),
			reply_deletions: ReplyDeletions::default(),
			read_state: read_state::ReadState::default(),
			startup_warnings: Default::default(),
			notification_preferences: notifications::Preferences::default(),
			reactions: reactions::Reactions::default(),
			profile: None,
			profile_request: 0,
			profile_cache: Default::default(),
			guild_tag: None,
			guild_tag_request: 0,
			guild_tag_cache: Default::default(),
			profile_cosmetics: Default::default(),
			own_profile: Default::default(),
			own_server_profile: Default::default(),
			badge_editor: Default::default(),
			invites: Default::default(),
			invite_join: Default::default(),
			guild_creation: Default::default(),
			voice: voice::State::default(),
			generation: 1,
			auth: auth::AuthState::Unauthenticated,
			user: None,
			members: None,
			member_chunks: MemberChunks::default(),
			member_search: Default::default(),
			member_search_nonce: 0,
			nickname_reconcile_after: 0,
			game_mentions: Default::default(),
			direct_presences: vec![],
			local_activities: Default::default(),
			direct_presence_bytes: None,
			direct_presence_epoch: 0,
			direct_presence_lossy: false,
			shared_presence_users: BTreeSet::new(),
			member_request: 0,
			guilds: vec![],
			channels: vec![],
			navigation_index: NavigationIndex::default(),
			selected: None,
			last_viewed_dm: None,
			last_viewed_channels: Vec::new(),
			reopening: None,
			thread_info: BTreeMap::new(),
			timeline: Timeline::default(),
			preserve_deleted_messages: false,
			resident: resident::Windows::default(),
			beside: None,
			preload: Default::default(),
			freshness: Freshness::Stale,
			status: "Disconnected",
			failure_detail: None,
			failure_report: None,
			drafts: BTreeMap::new(),
			pending: vec![],
			send_throttled: false,
			send_throttle_seen: false,
			slowmode_cooldowns: Default::default(),
			search_oldest: false,
			send_verification: Default::default(),
			reply: None,
			parked_replies: ParkedReplies::default(),
			send_sequence: 0,
			request: 0,
			history_before: None,
			history_after: None,
			newer_cursor: None,
			newer_may_have_more: false,
			history_pending: false,
			older_exhausted: false,
			gateway_connected: false,
			cached_startup: false,
			saved_presences: BTreeSet::new(),
			revision: 0,
			demo: false,
			trail: Trail::default(),
		}
	}
}
/// Channels the conversation pane can present: text, voice, and forum containers.
pub fn navigable(channel: &Channel) -> bool {
	channel.supports_text()
		|| channel.is_guild_voice()
		|| (channel.guild.is_some() && matches!(channel.kind, 15 | 16))
}
impl State {
	pub(crate) fn navigation_bytes(&self) -> usize {
		if let Some((channels, guilds, bytes)) = self.navigation_index.bytes.get()
			&& channels == self.channels.len()
			&& guilds == self.guilds.len()
		{
			return bytes;
		}
		let bytes = self.channels.iter().map(Channel::bytes).sum::<usize>()
			+ self.guilds.iter().map(Guild::bytes).sum::<usize>()
			+ (self.channels.capacity() - self.channels.len()) * size_of::<Channel>()
			+ (self.guilds.capacity() - self.guilds.len()) * size_of::<Guild>();
		self.set_navigation_bytes(bytes);
		bytes
	}
	fn set_navigation_bytes(&self, bytes: usize) {
		self.navigation_index
			.bytes
			.set(Some((self.channels.len(), self.guilds.len(), bytes)));
	}

	fn channel_stamp(&self) -> (usize, usize) {
		(self.channels.as_ptr() as usize, self.channels.len())
	}
	/// Index into the current channel slice; invalid after a navigation mutation.
	pub fn channel_index(&self, id: Id) -> Option<usize> {
		let stamp = self.channel_stamp();
		if self.navigation_index.channel_stamp.get() == Some(stamp) {
			let cached = self.navigation_index.channels.borrow().get(&id).copied();
			if cached.is_none_or(|index| {
				self.channels
					.get(index)
					.is_some_and(|channel| channel.id == id)
			}) {
				return cached;
			}
		}
		let mut index = self.navigation_index.channels.borrow_mut();
		*index = self
			.channels
			.iter()
			.take(MAX_NAV)
			.enumerate()
			.map(|(index, channel)| (channel.id, index))
			.collect();
		self.navigation_index.channel_stamp.set(Some(stamp));
		index.get(&id).copied()
	}
	pub fn channel(&self, id: Id) -> Option<&Channel> {
		self.channel_index(id)
			.and_then(|index| self.channels.get(index))
	}
	/// Call after replacing IDs or payloads directly in synthetic navigation vectors.
	pub fn invalidate_navigation(&self) {
		self.navigation_index
			.invalidations
			.set(self.navigation_index.invalidations.get().wrapping_add(1));
		self.navigation_index.channel_stamp.set(None);
		self.navigation_index.guild_stamp.set(None);
		self.navigation_index.guilds.borrow_mut().clear();
		self.navigation_index.direct_recipients.take();
		self.navigation_index.bytes.set(None);
	}

	pub fn guild(&self, id: Id) -> Option<&Guild> {
		let stamp = (self.guilds.as_ptr() as usize, self.guilds.len());
		if self.navigation_index.guild_stamp.get() == Some(stamp) {
			let cached = self.navigation_index.guilds.borrow().get(&id).copied();
			if cached.is_none_or(|index| self.guilds.get(index).is_some_and(|guild| guild.id == id))
			{
				return cached.and_then(|index| self.guilds.get(index));
			}
		}
		let mut index = self.navigation_index.guilds.borrow_mut();
		*index = self
			.guilds
			.iter()
			.take(MAX_NAV)
			.enumerate()
			.map(|(index, guild)| (guild.id, index))
			.collect();
		self.navigation_index.guild_stamp.set(Some(stamp));
		index.get(&id).and_then(|index| self.guilds.get(*index))
	}

	/// READY named another account than the saved copy on screen. Nothing was sent for the
	/// copy, so leave its conversation and let READY replace the rest as a first start.
	fn forget_cached_startup(&mut self) {
		if self.selected.is_some() {
			self.arrived_home();
		}
		self.timeline.clear();
		self.reopening = None;
		self.user = None;
		self.cached_startup = false;
	}
	pub fn logout(&mut self) {
		let generation = self.generation.wrapping_add(1);
		*self = Self {
			generation,
			..Self::default()
		};
	}
	pub fn has_unsent(&self) -> bool {
		self.drafts.values().any(|s| !s.is_empty())
			|| self
				.pending
				.iter()
				.any(|p| p.delivery != Delivery::Confirmed)
	}
	fn set_premium_type(&mut self, kind: u8) {
		self.premium_type = kind;
		self.stickers.external_allowed = matches!(kind, 2 | 3);
	}
	/// Longest message content Discord accepts from this account.
	pub fn content_limit(&self) -> usize {
		if matches!(self.premium_type, 1 | 2) {
			MAX_PREMIUM_CONTENT
		} else {
			MAX_CONTENT
		}
	}
	/// Largest per-message attachment total this account may send without server boosts.
	pub fn upload_limit(&self) -> u64 {
		const MIB: u64 = 1024 * 1024;
		match self.premium_type {
			2 => 1024 * MIB,
			1 | 3 => 50 * MIB,
			_ => 20 * MIB,
		}
	}
	/// Effective limit in `channel`: the higher of the account band and the server's
	/// Boost-level band (documented: tier 2 = 50 MB, tier 3 = 100 MB for all members).
	/// Trusts the sent `premium_tier`; never recomputed from the boost count, which
	/// includes boosts allocated to additional perks.
	pub fn upload_limit_in(&self, channel: Id) -> UploadLimit {
		const MIB: u64 = 1024 * 1024;
		let server = self
			.channel(channel)
			.and_then(|c| c.guild)
			.and_then(|guild| self.guild(guild))
			.and_then(|g| g.premium_tier)
			.map_or(0, |tier| match tier {
				3 => 100 * MIB,
				2 => 50 * MIB,
				_ => 0,
			});
		let account = self.upload_limit();
		UploadLimit {
			bytes: account.max(server),
			from_server: server > account,
		}
	}
	pub fn draft_bytes(&self) -> usize {
		self.drafts.values().map(String::capacity).sum::<usize>()
			+ self
				.pending
				.iter()
				.map(|p| {
					p.content.capacity()
						+ p.draft_content.as_ref().map_or(0, String::capacity)
						+ p.nonce.capacity()
						+ p.sticker.as_ref().map_or(0, Sticker::heap_bytes)
						+ p.attachments.iter().map(String::capacity).sum::<usize>()
						+ p.attachments.capacity() * size_of::<String>()
						+ size_of::<Pending>()
				})
				.sum::<usize>()
	}
	fn remember_channel(&mut self, channel: Id) {
		if self
			.channel(channel)
			.is_some_and(|c| c.guild.is_none() && matches!(c.kind, 1 | 3))
		{
			self.last_viewed_dm = Some(channel);
			return;
		}
		let Some(guild) = self.channel(channel).and_then(|c| c.guild) else {
			return;
		};
		self.last_viewed_channels.retain(|(id, _)| *id != guild);
		if self.last_viewed_channels.len() == MAX_VIEWED_SERVERS {
			self.last_viewed_channels.remove(0);
		}
		self.last_viewed_channels.push((guild, channel));
	}
	/// Restores saved server visits (oldest first) behind the ones made this session.
	pub fn seed_viewed_channels(&mut self, saved: &[(Id, Id)]) {
		let room = MAX_VIEWED_SERVERS.saturating_sub(self.last_viewed_channels.len());
		let mut fresh: Vec<_> = saved
			.iter()
			.rev()
			.filter(|(guild, _)| !self.last_viewed_channels.iter().any(|(id, _)| id == guild))
			.take(room)
			.copied()
			.collect();
		fresh.reverse();
		self.last_viewed_channels.splice(0..0, fresh);
	}
	/// Saved conversation to open again, unless this session already went somewhere.
	pub fn seed_last_open(&mut self, saved: Option<(Option<Id>, Id)>) {
		self.reopening = saved.filter(|_| self.selected.is_none() && self.trail.is_empty());
	}
	/// Opens the seeded conversation as a click would. The startup copy may show it before
	/// READY; one that READY no longer offers gives way to its server's own target, or Friends.
	pub fn reopen_last(&mut self) -> Option<Command> {
		let saved @ (guild, channel) = self.reopening?;
		let available = self
			.channel(channel)
			.is_some_and(|c| c.guild == guild && navigable(c))
			&& self.can_view(channel);
		if self.cached_startup {
			if !available || self.selected.is_some() {
				return None;
			}
			let command = self.select(channel);
			self.reopening = Some(saved);
			return command;
		}
		self.reopening = None;
		if available {
			return self.select(channel);
		}
		let command = match guild.and_then(|guild| self.guild_target(guild)) {
			Some(target) => self.select(target),
			None => {
				if self.selected.is_some() {
					self.arrived_home();
				}
				None
			}
		};
		self.status = "";
		command
	}
	pub fn select_guild(&mut self, guild: Id) -> Option<Command> {
		let channel = self.guild_target(guild)?;
		self.select(channel)
	}
	/// The channel a server icon opens: the current one, the last viewed, or the first text one.
	pub fn guild_target(&self, guild: Id) -> Option<Id> {
		self.guild(guild)?;
		let available = |id| {
			self.channel(id).is_some_and(|channel| {
				channel.guild == Some(guild) && navigable(channel) && self.can_view(id)
			})
		};
		self.selected
			.filter(|id| available(*id))
			.or_else(|| {
				self.last_viewed_channels
					.iter()
					.find(|(id, channel)| *id == guild && available(*channel))
					.map(|(_, id)| *id)
			})
			.or_else(|| {
				self.channels
					.iter()
					.filter(|c| c.guild == Some(guild) && available(c.id))
					// Prefer ordinary text/forum channels over threads, voice, or stages on first visit.
					.min_by_key(|c| (matches!(c.kind, 2 | 10..=13), c.position, c.id))
					.map(|c| c.id)
			})
	}
	pub fn select(&mut self, channel: Id) -> Option<Command> {
		self.cancel_invite_navigation(channel);
		// Reselecting the open conversation is still the user's own navigation.
		self.link_resolution.clear();
		// Keep the current conversation intact, but allow a restored channel to load again.
		if self.selected == Some(channel) && self.freshness != Freshness::Unavailable {
			return None;
		}
		match self.apply_channel(channel) {
			Apply::Opened(command) => {
				self.record(Place::Channel(channel));
				command
			}
			Apply::AlreadyHere => None,
			Apply::Rejected(status) => {
				self.status = status;
				None
			}
		}
	}

	fn cancel_invite_navigation(&mut self, channel: Id) {
		// Choosing another server's channel while a join is pending cancels its navigation.
		if let Some((_, target)) = self.invite_join.navigate
			&& self.channel(channel).is_some_and(|c| match target {
				model::JoinedTarget::Guild(guild) => c.guild != Some(guild),
				model::JoinedTarget::Channel(group) => c.id != group,
			}) {
			self.invite_join.navigate = None;
		}
	}

	fn select_chat_link_channel(&mut self, channel: Id, target: Id) -> Result<(), &'static str> {
		self.cancel_invite_navigation(channel);
		match self.apply_channel_with_target(channel, Some(target)) {
			Apply::Opened(_) => {
				self.record(Place::Channel(channel));
				Ok(())
			}
			Apply::AlreadyHere => Ok(()),
			Apply::Rejected(status) => Err(status),
		}
	}

	/// Leaves every conversation; an open voter list belongs to the one being left.
	fn deselect(&mut self) {
		self.selected = None;
		self.polls.voters = None;
	}

	fn record(&mut self, place: Place) {
		self.reopening = None;
		if self.trail.is_empty() && !matches!(place, Place::Home) {
			self.trail.visit(Place::Home);
		}
		self.trail.visit(place);
	}

	fn apply_channel(&mut self, channel: Id) -> Apply {
		self.apply_channel_with_target(channel, None)
	}

	fn apply_channel_with_target(&mut self, channel: Id, target: Option<Id>) -> Apply {
		if self.selected == Some(channel) && self.freshness != Freshness::Unavailable {
			return Apply::AlreadyHere;
		}
		// The user's own navigation wins over a link still waiting for its bounded read.
		self.link_resolution.clear();
		if !self.channel(channel).is_some_and(navigable) {
			return Apply::Rejected("This channel kind is unsupported");
		}
		if !self.can_view(channel) {
			return Apply::Rejected("Channel permissions are unavailable or access was revoked");
		}
		if let Some(previous) = self.selected {
			self.remember_channel(previous);
		}
		let parked_reply = self.swap_parked_reply(channel);
		self.remember_channel(channel);
		self.retire_archived_thread(Some(channel));
		self.typing.clear();
		let trusted = self.select_resident(channel);
		self.history_targeted = false;
		self.history_navigation.clear();
		if self.shared_member_list_id(channel).is_none() {
			self.members = None;
		}
		self.member_search = Default::default();
		self.selected = Some(channel);
		self.clear_search();
		self.reset_thread_starter();
		self.search_target = None;
		self.restore_scroll = false;
		self.start_jump = false;
		self.reactions.reset();
		self.polls.reset();
		self.interactions.reset();
		let scope = self.application_command_scope(channel);
		self.application_commands.retain(scope);
		self.older_exhausted = false;
		self.restore_reply(channel, parked_reply);
		self.revision += 1;
		if self.channel(channel).is_some_and(|c| !c.supports_text()) {
			self.cancel_history();
			self.freshness = Freshness::Fresh;
			return Apply::Opened(None);
		}
		if let Some(target) = target {
			self.cancel_history();
			self.history_before = None;
			// A restored resident is a session-local, previously fresh window;
			// live mutations and permission/identity changes already evict it. Only a
			// window holding the live target is presented as loaded: a deletion-only or
			// unrelated window stays Stale, and the caller requests the target's page.
			self.freshness = if self
				.timeline
				.get(target)
				.is_some_and(|message| message.channel == channel)
				&& !self.timeline.is_deleted(target)
			{
				Freshness::Fresh
			} else {
				Freshness::Stale
			};
			return Apply::Opened(None);
		}
		if let Some(message) = self.reading(channel).and_then(|cursor| cursor.message) {
			if self.timeline.get(message).is_some() && !self.timeline.is_deleted(message) {
				self.cancel_history();
				self.history_before = None;
				self.history_targeted = false;
				self.search_target = Some(message);
				self.restore_scroll = true;
				self.revision += 1;
				if self.gateway_connected {
					self.freshness = Freshness::Fresh;
				}
				return Apply::Opened(None);
			}
			if let Some(command) = self.open_scrolled_window(message) {
				return Apply::Opened(Some(command));
			}
		}
		if let Some(trusted) = trusted {
			self.cancel_history();
			self.history_before = None;
			self.older_exhausted = trusted.older_exhausted;
			self.freshness = Freshness::Fresh;
			return Apply::Opened(self.call_sync(channel));
		}
		let command = self.history(None);
		if let Command::History { request, .. } = command
			&& self
				.preload
				.conversations
				.adopt(channel, request, std::time::Instant::now())
		{
			// The page this click needs is already on its way.
			return Apply::Opened(self.call_sync(channel));
		}
		Apply::Opened(Some(command))
	}
	/// Opening without a page request still synchronizes a direct call's state, as the host
	/// does alongside a recent-page request.
	fn call_sync(&self, channel: Id) -> Option<Command> {
		(self.channel(channel).is_some_and(|c| c.guild.is_none()) && self.can_call(channel))
			.then_some(Command::Voice(voice::Command::Sync { channel }))
	}

	/// Return to the last available direct message, or Friends when none remains.
	pub fn open_messages(&mut self) -> Option<Command> {
		if let Some(channel) = self.last_viewed_dm.filter(|id| {
			self.channel(*id)
				.is_some_and(|c| c.guild.is_none() && matches!(c.kind, 1 | 3))
				&& self.can_view(*id)
		}) {
			return self.select(channel);
		}
		self.open_home();
		None
	}

	/// Shows a server page (Server Guide, Channels & Roles) in place of the open conversation.
	pub fn leave_conversation(&mut self) {
		if let Some(previous) = self.selected {
			self.remember_channel(previous);
		}
		self.reopening = None;
		self.park_reply();
		self.link_resolution.clear();
		self.application_commands.clear();
		self.deselect();
		self.history_navigation.clear();
		self.search_target = None;
		self.restore_scroll = false;
	}

	/// Open Friends / Home. Does not clear the timeline or emit a command.
	pub fn open_home(&mut self) {
		self.park_reply();
		self.link_resolution.clear();
		self.last_viewed_dm = None;
		self.application_commands.clear();
		self.deselect();
		self.history_navigation.clear();
		self.search_target = None;
		self.restore_scroll = false;
		self.record(Place::Home);
	}

	/// Land on Home because the open channel is gone.
	pub fn arrived_home(&mut self) {
		self.application_commands.clear();
		if let Some(Place::Channel(id)) = self.trail.current()
			&& self.selected == Some(id)
		{
			self.trail.drop_current();
		}
		self.deselect();
		self.link_resolution.clear();
		self.history_navigation.clear();
		self.search_target = None;
		self.restore_scroll = false;
		self.record(Place::Home);
	}

	pub fn navigate_back(&mut self) -> Option<NavStep> {
		self.navigate(true)
	}

	pub fn navigate_forward(&mut self) -> Option<NavStep> {
		self.navigate(false)
	}

	fn navigate(&mut self, back: bool) -> Option<NavStep> {
		let mut blocked = None;
		loop {
			let Some(place) = (if back {
				self.trail.peek_back()
			} else {
				self.trail.peek_forward()
			}) else {
				if let Some(status) = blocked {
					self.status = status;
				}
				return None;
			};
			let apply = match place {
				Place::Home => {
					self.park_reply();
					self.application_commands.clear();
					self.deselect();
					self.link_resolution.clear();
					self.history_navigation.clear();
					self.search_target = None;
					self.restore_scroll = false;
					Apply::Opened(None)
				}
				Place::Channel(channel) => self.apply_channel(channel),
			};
			match apply {
				Apply::Opened(command) => {
					self.commit_nav(back);
					match place {
						Place::Channel(channel) => self.cancel_invite_navigation(channel),
						Place::Home => self.invite_join.navigate = None,
					}
					return Some(NavStep { command });
				}
				Apply::AlreadyHere => {
					self.commit_nav(back);
					match place {
						Place::Channel(channel) => self.cancel_invite_navigation(channel),
						Place::Home => self.invite_join.navigate = None,
					}
					return Some(NavStep { command: None });
				}
				Apply::Rejected(status) => {
					blocked = Some(status);
					if back {
						self.trail.drop_back();
					} else {
						self.trail.drop_forward();
					}
				}
			}
		}
	}
	fn commit_nav(&mut self, back: bool) {
		self.reopening = None;
		if back {
			self.trail.commit_back();
		} else {
			self.trail.commit_forward();
		}
	}

	fn shared_member_list_id(&self, next: Id) -> Option<String> {
		if self.freshness == Freshness::Unavailable {
			return None;
		}
		let list = self.members.as_ref()?;
		if list.channel == next || !list.lazy || list.freshness == Freshness::Unavailable {
			return None;
		}
		let next_channel = self.channel(next)?.clone();
		if next_channel.guild != list.guild || matches!(next_channel.kind, 10..=12) {
			return None;
		}
		let next_id = self.member_list_id(&next_channel)?;
		let current = self.channel(list.channel)?.clone();
		self.member_list_id(&current)
			.filter(|current| current == &next_id)
	}

	/// Drops another member from a DM group with their call, ringing and member-list rows,
	/// as the gateway's removal does. A confirmed removal applies the same.
	pub(crate) fn remove_dm_recipient(&mut self, channel: Id, user: Id) {
		let Some(index) = self
			.channel_index(channel)
			.filter(|&index| self.channels[index].guild.is_none())
		else {
			return;
		};
		self.channels[index].recipients.retain(|u| u.id != user);
		for (id, participants) in &mut self.voice.dm_participants {
			if *id == channel {
				participants.retain(|p| p.user != user);
			}
		}
		for (id, ringing) in &mut self.voice.dm_ringing {
			if *id == channel {
				ringing.retain(|id| *id != user);
			}
		}
		if let Some(call) = &mut self.voice.active
			&& call.channel == channel
		{
			call.participants.retain(|p| p.user != user);
			call.unwatch(user);
		}
		if self.selected == Some(channel) && self.members.is_some() {
			let _ = self.request_members();
		}
	}
	pub(crate) fn apply_dm_recipient_added(&mut self, channel: Id, user: User) -> bool {
		let Some(index) = self
			.channel_index(channel)
			.filter(|&index| self.channels[index].guild.is_none())
		else {
			return true;
		};
		let previous = self.channels[index].clone();
		let c = &mut self.channels[index];
		if let Some(old) = c.recipients.iter_mut().find(|u| u.id == user.id) {
			*old = user;
		} else if c.recipients.len() < 64 {
			c.recipients.push(user);
		} else {
			self.fail(auth::Failure::Capacity);
			return false;
		}
		self.navigation_index.bytes.set(None);
		if self.navigation_bytes() + self.permissions.bytes() > model::account::MAX_BYTES {
			self.channels[index] = previous;
			self.navigation_index.bytes.set(None);
			self.fail(auth::Failure::Capacity);
			return false;
		}
		if self.selected == Some(channel) && self.members.is_some() {
			let _ = self.request_members();
		}
		true
	}

	pub fn request_members(&mut self) -> Option<Command> {
		let index = self.channel_index(self.selected?)?;
		let channel_id = self.channels[index].id;
		if let Some(list_id) = self.shared_member_list_id(channel_id) {
			let (request, ranges, guild) = {
				let list = self.members.as_mut()?;
				list.channel = channel_id;
				(list.request, list.ranges.clone(), list.guild)
			};
			return Some(Command::Members {
				thread: false,
				guild,
				channel: Some(channel_id),
				request,
				list_id: Some(list_id),
				ranges,
			});
		}
		let channel = &self.channels[index];
		self.member_request = self.member_request.wrapping_add(1);
		self.member_chunks.clear();
		if !self.can_view(channel.id) {
			return None;
		}
		let thread = matches!(channel.kind, 10..=12);
		let list_id = self.member_list_id(channel);
		let lazy = channel.guild.is_some() && !thread;
		let ranges = if lazy && list_id.is_some() && self.freshness != Freshness::Unavailable {
			vec![[0, 99]]
		} else {
			vec![]
		};
		let slots = if channel.guild.is_none() && self.freshness != Freshness::Unavailable {
			let mut users = channel.recipients.clone();
			if let Some(user) = &self.user
				&& !users.iter().any(|u| u.id == user.id)
			{
				users.push(user.clone());
			}
			users
				.into_iter()
				.map(|user| {
					Some(MemberSlot::Person(Member {
						roles: vec![],
						nick: None,
						status: None,
						custom_status: None,
						activities: vec![],
						clients: model::ClientPlatforms::default(),
						user,
					}))
				})
				.collect()
		} else {
			vec![]
		};
		let freshness = if self.freshness == Freshness::Unavailable {
			Freshness::Unavailable
		} else if channel.guild.is_none() {
			Freshness::Fresh
		} else if !thread && list_id.is_none() {
			Freshness::Unavailable
		} else {
			Freshness::Loading
		};
		self.members = Some(MemberList {
			guild: channel.guild,
			channel: channel.id,
			request: self.member_request,
			start: 0,
			total: if lazy { 0 } else { slots.len() as u64 },
			slots,
			lazy,
			freshness,
			groups: vec![],
			ranges: ranges.clone(),
		});
		let command = Command::Members {
			thread,
			guild: channel.guild.filter(|_| {
				(thread || list_id.is_some()) && self.freshness != Freshness::Unavailable
			}),
			channel: Some(channel.id),
			request: self.member_request,
			list_id,
			ranges,
		};
		self.apply_direct_presence(&[]);
		Some(command)
	}
	pub fn close_members(&mut self) -> Command {
		self.member_request = self.member_request.wrapping_add(1);
		self.member_chunks.clear();
		self.members = None;
		Command::Members {
			thread: false,
			guild: None,
			channel: None,
			request: self.member_request,
			list_id: None,
			ranges: vec![],
		}
	}
	pub fn member_slot(&self, index: usize) -> Option<&MemberSlot> {
		let list = self.members.as_ref()?;
		if !list.lazy || self.member_chunks.request != list.request {
			return None;
		}
		self.member_chunks.slot(index)
	}
	pub fn members_cached(&self) -> bool {
		self.members.as_ref().is_some_and(|list| {
			list.lazy && self.member_chunks.request == list.request && self.member_chunks.occupied()
		})
	}
	pub fn focus_member_ranges(&mut self, first: usize, last: usize) -> Option<Command> {
		let list = self.members.as_ref()?;
		if !list.lazy
			|| Some(list.channel) != self.selected
			|| list.freshness == Freshness::Unavailable
			|| !self.can_view(list.channel)
			|| self.freshness == Freshness::Unavailable
		{
			return None;
		}
		let index = self.channel_index(list.channel)?;
		let channel = &self.channels[index];
		if channel.guild.is_none() || matches!(channel.kind, 10..=12) {
			return None;
		}
		let list_id = self.member_list_id(channel)?;
		let max_idx = if list.total > 0 {
			(list.total as usize).saturating_sub(1)
		} else {
			0
		};
		let first = first.min(max_idx);
		let last = last.min(max_idx).max(first);
		let chunk = |i: usize| -> [usize; 2] {
			let start = (i / 100) * 100;
			[start, start + 99]
		};
		let mut ranges = vec![chunk(first)];
		let last_chunk = chunk(last);
		if last_chunk != ranges[0] {
			if last_chunk[0] > ranges[0][1].saturating_add(1) {
				let start = last_chunk[0] - 100;
				ranges = vec![[start, start + 99], last_chunk];
			} else {
				ranges.push(last_chunk);
			}
		}
		let unchanged = ranges == list.ranges;
		if unchanged {
			self.member_chunks.look_at(first, &ranges);
			return None;
		}
		let request = list.request;
		let guild = list.guild;
		let channel_id = list.channel;
		self.members.as_mut()?.ranges = ranges.clone();
		self.member_chunks.look_at(first, &ranges);
		Some(Command::Members {
			thread: false,
			guild,
			channel: Some(channel_id),
			request,
			list_id: Some(list_id),
			ranges,
		})
	}
	pub fn history(&mut self, before: Option<Id>) -> Command {
		if let Some(parent) = self.selected.filter(|id| self.is_forum(*id)) {
			self.reload_forum_posts(parent);
			return self
				.request_forum_posts(parent, false)
				.unwrap_or(Command::CancelSearch);
		}
		self.history_range(before, None)
	}
	fn open_scrolled_window(&mut self, message: Id) -> Option<Command> {
		if message.0 <= 1 || self.timeline.is_deleted(message) {
			return None;
		}
		let after = Id(message.0 - 1);
		self.timeline.clear_window_preserving_deletions();
		self.newer_cursor = None;
		self.newer_may_have_more = false;
		self.revision += 1;
		let command = self.history_range(None, Some(after));
		self.timeline.begin_page(false);
		self.history_targeted = true;
		self.search_target = Some(message);
		self.restore_scroll = true;
		self.enforce_resident_budget();
		Some(command)
	}
	const MAX_READING_CURSORS: usize = 64;
	pub fn reading(&self, channel: Id) -> Option<ReadingCursor> {
		self.reading
			.iter()
			.find(|(id, _)| *id == channel)
			.map(|(_, cursor)| *cursor)
	}
	pub fn remember_reading(&mut self, channel: Id, cursor: ReadingCursor) {
		if channel.0 == 0 {
			return;
		}
		self.reading.retain(|(id, _)| *id != channel);
		self.reading.push((channel, cursor));
		if self.reading.len() > Self::MAX_READING_CURSORS {
			self.reading.remove(0);
		}
	}
	fn history_range(&mut self, before: Option<Id>, after: Option<Id>) -> Command {
		if self.selected.is_some_and(|channel| {
			self.history_navigation
				.target(channel, self.request)
				.is_some()
		}) {
			self.search_target = None;
			self.restore_scroll = false;
		}
		self.history_navigation.clear();
		self.typing.clear();
		if before.is_none() {
			self.newer_cursor = None;
			self.newer_may_have_more = false;
		}
		if before.is_none() && after.is_none() {
			self.history_targeted = false;
		}
		let Some(channel) = self.selected.filter(|id| {
			self.channels
				.iter()
				.any(|channel| channel.id == *id && channel.supports_text())
		}) else {
			self.arrived_home();
			self.search_target = None;
			self.reply = None;
			self.invalidate_members();
			self.timeline.clear();
			self.cancel_history();
			self.freshness = Freshness::Unavailable;
			self.status = "Conversation no longer available in navigation";
			return self.clear_search();
		};
		if !self.can_read_history(channel) {
			self.cancel_history();
			self.timeline.clear();
			self.reply = None;
			self.freshness = if self.can_view(channel) && self.gateway_connected {
				Freshness::Fresh
			} else {
				Freshness::Unavailable
			};
			self.status = "Message history is unavailable with the current permissions";
			return self.clear_search();
		}
		if self.search.as_ref().is_some_and(|s| s.loading)
			|| self.archives.as_ref().is_some_and(|s| s.loading)
		{
			self.clear_search();
		}
		if before.is_none() {
			self.search_target = None;
		}
		self.reactions.cancel_read();
		self.request += 1;
		self.history_before = before;
		self.history_after = after;
		self.history_pending = true;
		self.freshness = Freshness::Loading;
		if before.is_none() && after.is_some() {
			self.timeline.begin_append();
		} else {
			self.timeline.begin_page(before.is_some());
		}
		Command::History {
			channel,
			before,
			after,
			request: self.request,
		}
	}
	pub fn can_load_older(&self) -> bool {
		self.selected
			.is_some_and(|channel| self.can_read_history(channel))
			&& self.gateway_connected
			&& self.freshness == Freshness::Fresh
			&& !self.history_pending
			&& !self.older_exhausted
			&& self.timeline.row_count() != 0
	}
	pub fn older_history(&mut self) -> Option<Command> {
		if !self.can_load_older() {
			return None;
		}
		let before = self.timeline.row_ids().next()?;
		Some(self.history(Some(before)))
	}
	/// Closes the "sending too quickly" notice for the rest of this burst.
	pub fn dismiss_send_throttle(&mut self) {
		self.send_throttled = false;
		// A drained queue already ended the burst; the next one must be told again.
		self.send_throttle_seen = self.pending.iter().any(|p| p.delivery == Delivery::Sending);
	}
	pub fn prepare_send(&mut self) -> Option<Command> {
		self.prepare_send_with_attachment(None)
	}
	/// Queue explicit text without consuming the composer draft or reply target.
	pub fn prepare_text_send(&mut self, content: &str) -> Option<Command> {
		self.prepare_message_content(&[], None, true, Some(content), None)
	}
	/// Queue an explicit reply without consuming the composer draft or its reply target.
	pub fn prepare_reply_send(
		&mut self,
		target: Id,
		content: &str,
		mention: bool,
	) -> Option<Command> {
		let channel = self.selected?;
		let message = self.timeline.get(target)?;
		if message.channel != channel || message.ephemeral || !self.accepts_reply_source(message) {
			self.status = "This message is unavailable for replies";
			return None;
		}
		let mut reply = Reply::to(target);
		reply.mention = mention;
		self.prepare_message_content(&[], None, true, Some(content), Some(reply))
	}
	pub fn prepare_send_with_attachment(&mut self, filename: Option<&str>) -> Option<Command> {
		self.prepare_send_with_attachments(filename.as_slice())
	}
	/// Queue the draft with up to ten attachment filenames; an empty slice sends text only.
	pub fn prepare_send_with_attachments(&mut self, filenames: &[&str]) -> Option<Command> {
		self.prepare_message(filenames, None, false)
	}
	/// Send a compact link while retaining the original artwork for recovery.
	pub fn prepare_artwork_link(&mut self, link: &str) -> Option<Command> {
		self.prepare_message_content(&[], None, false, Some(link), None)
	}
	/// Send explicitly submitted artwork without consuming a newer text draft.
	pub fn prepare_image_send(&mut self, filenames: &[&str]) -> Option<Command> {
		self.prepare_message(filenames, None, true)
	}
	pub(crate) fn prepare_message(
		&mut self,
		filenames: &[&str],
		sticker: Option<&Sticker>,
		preserve_draft: bool,
	) -> Option<Command> {
		self.prepare_message_content(filenames, sticker, preserve_draft, None, None)
	}
	fn prepare_message_content(
		&mut self,
		filenames: &[&str],
		sticker: Option<&Sticker>,
		preserve_draft: bool,
		explicit_content: Option<&str>,
		explicit_reply: Option<Reply>,
	) -> Option<Command> {
		let channel = self.selected?;
		if !self.can_send(channel) || (!filenames.is_empty() && !self.can_attach(channel)) {
			self.status = "Sending is unavailable with the current connection or permissions";
			return None;
		}
		if self
			.slowmode_remaining(channel, std::time::Instant::now())
			.is_some()
		{
			self.status = "Slowmode is on; wait before sending again";
			return None;
		}
		if filenames.len() > MAX_ATTACHMENTS {
			self.status = "Attach up to 10 files per message";
			return None;
		}
		if filenames.iter().any(|name| {
			name.trim().is_empty()
				|| name.len() > 256
				|| matches!(*name, "." | "..")
				|| name
					.chars()
					.any(|c| c.is_control() || matches!(c, '/' | '\\' | ':'))
		}) {
			self.status = "Attachment filename is invalid or too long";
			return None;
		}
		let content = if let Some(content) = explicit_content {
			content
		} else if sticker.is_some() || preserve_draft {
			""
		} else {
			self.drafts.get(&channel).map_or("", String::as_str)
		};
		if !model::message_options::valid(
			content,
			self.content_limit(),
			!filenames.is_empty() || sticker.is_some(),
		) || self.pending.len() >= 64
			|| self.draft_bytes()
				+ content.len()
				+ filenames
					.iter()
					.map(|name| name.len() + size_of::<String>())
					.sum::<usize>()
				+ size_of::<Pending>()
				+ sticker.map_or(0, Sticker::heap_bytes)
				+ 32
				> MAX_DRAFT_BYTES
		{
			self.status = "Send exceeds the session input budget";
			return None;
		}
		let content = content.to_owned();
		self.send_sequence += 1;
		let epoch = std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.unwrap_or_default()
			.as_millis();
		let nonce = fingerprint::nonce(epoch, self.send_sequence);
		let reply = if explicit_content.is_some() && preserve_draft {
			explicit_reply
		} else {
			self.reply.take()
		};
		self.pending.push(Pending {
			sticker: sticker.cloned(),
			channel,
			content: content.clone(),
			draft_content: None,
			attachments: filenames.iter().map(|name| (*name).to_owned()).collect(),
			nonce: nonce.clone(),
			delivery: Delivery::Sending,
			confirmed: None,
			reply,
			reason: None,
		});
		if sticker.is_none()
			&& !preserve_draft
			&& let Some(draft) = self.drafts.remove(&channel)
			&& explicit_content.is_some()
		{
			// Admission counted the original draft and the link together.
			self.remember_pending_draft(&nonce, draft);
		}
		self.search_target = None;
		Some(Command::Send {
			sticker: sticker.map(|s| s.id),
			channel,
			content,
			nonce,
			reply,
		})
	}
	/// Remembers the composer's raw text for a queued send whose payload
	/// was rewritten at send time, keyed by the send's nonce.
	pub fn remember_pending_draft(&mut self, nonce: &str, draft: String) {
		// Admission counted only the payload; retaining the raw draft must
		// not push retained state past the draft cap. When it would, the row
		// keeps payload-only restore (the pre-retention behavior) this once.
		if self.draft_bytes() + draft.capacity() > MAX_DRAFT_BYTES {
			return;
		}
		if let Some(pending) = self
			.pending
			.iter_mut()
			.find(|pending| pending.nonce == nonce && pending.draft_content.is_none())
			&& draft != pending.content
		{
			pending.draft_content = Some(draft);
		}
	}
	/// Hands a send the desktop stopped before any transport back to the composer: the
	/// caption returns to an empty draft and the reply to an idle reply bar, so a retry
	/// keeps both. When the composer has moved on, the row fails with `failure` instead
	/// and keeps both for Restore. Returns whether the draft was restored.
	pub fn return_unsent(&mut self, command: Command, failure: &'static str) -> bool {
		let Command::Send {
			channel,
			nonce,
			sticker: None,
			..
		} = command
		else {
			self.command_rejected(command);
			return false;
		};
		let index = self.pending.iter().position(|p| {
			p.nonce == nonce
				&& p.channel == channel
				&& p.delivery == Delivery::Sending
				&& p.sticker.is_none()
		});
		let composer_idle = self.selected == Some(channel)
			&& self.drafts.get(&channel).is_none_or(String::is_empty)
			&& (self.drafts.contains_key(&channel) || self.drafts.len() < 64);
		// Never swap a reply target: a newer reply keeps the composer, the row keeps its own.
		let Some(index) = index
			.filter(|index| composer_idle && !self.pending[*index].reply_conflicts(self.reply))
		else {
			self.apply(Envelope {
				generation: self.generation,
				event: Event::SendResult {
					nonce,
					result: Err(auth::Failure::ProtocolAt(failure)),
				},
			});
			return false;
		};
		// Moving the caption from the row to the draft never grows the draft budget.
		let pending = self.pending.remove(index);
		// Return the raw composer text when the payload was rewritten, so a
		// retry applies the rewrites once, not twice.
		let restored = pending.draft_content.unwrap_or(pending.content);
		if !restored.is_empty() {
			self.drafts.insert(channel, restored);
		}
		if self.reply.is_none() {
			self.reply = pending
				.reply
				.filter(|reply| !self.timeline.is_deleted(reply.target()));
		}
		if !self.pending.iter().any(|p| p.delivery == Delivery::Sending) {
			self.send_throttle_seen = false;
		}
		self.status = failure;
		true
	}
	/// Deleted targets must not come back through Restore or a returned send.
	pub(crate) fn forget_pending_replies(&mut self, channel: Id, deleted: &[Id]) {
		for pending in self.pending.iter_mut().filter(|p| p.channel == channel) {
			if pending
				.reply
				.is_some_and(|reply| deleted.contains(&reply.target()))
			{
				pending.reply = None;
			}
		}
	}
	/// Removes a failed or unconfirmed own row without restoring it, returning its channel.
	pub fn discard_pending(&mut self, nonce: &str) -> Option<Id> {
		let index = self
			.pending
			.iter()
			.position(|p| p.nonce == nonce && p.delivery != Delivery::Sending)?;
		Some(self.pending.remove(index).channel)
	}
	/// Reports a command the transport could not accept as a bounded outcome error.
	pub fn command_rejected(&mut self, command: Command) {
		if let Command::Polls(request) = command {
			let _ = self.apply_poll(polls::Event::Result {
				channel: request.channel,
				message: request.message,
				request: request.request,
				result: Err(WRITE_QUEUE_FULL),
			});
			return;
		}
		match &command {
			Command::ApplicationCommands {
				channel, request, ..
			} => {
				self.apply_application_commands(
					*channel,
					*request,
					Err(auth::Failure::ProtocolAt(
						"Application commands were not queued; try again",
					)),
				);
				return;
			}
			Command::StickerPacks => {
				self.stickers.loading = false;
				self.stickers.error = Some("Sticker packs were not queued; try again");
				return;
			}
			Command::Sticker(_) => {
				self.stickers.detail_loading = None;
				self.stickers.detail_error = Some("Sticker details were not queued; try again");
				return;
			}
			_ => {}
		}
		if let Command::Interaction(request) = command {
			let _ = self.apply_interaction(interactions::Event::Submitted {
				nonce: request.nonce,
				result: Err(auth::Failure::Network),
			});
			return;
		}
		if let Command::MemberSearch(request) = command {
			self.searched_members(
				request,
				Err(auth::Failure::ProtocolAt("Member lookup was not queued")),
			);
			return;
		}
		if let Command::MessagingPermissions { request, .. } = command {
			self.apply_messaging_permissions(
				request,
				Err(auth::Failure::ProtocolAt(
					"Messaging permissions were not queued; try again",
				)),
			);
			return;
		}
		if let Command::ServerAdmin { guild, request, .. } = command {
			let _ = self.apply_server_admin(server_admin::Event {
				guild,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Server administration was not queued; try again",
				)),
			});
			return;
		}
		if let Command::Onboarding {
			guild,
			request,
			action: onboarding::Action::Guide(_),
		} = command
		{
			self.apply_server_guide(
				guild,
				request,
				Err(auth::Failure::ProtocolAt(
					"Server guide was not queued; try again",
				)),
			);
			return;
		}
		if let Command::Onboarding { guild, request, .. } = command {
			let _ = self.apply_onboarding(onboarding::Event::Loaded {
				guild,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Server onboarding was not queued; try again",
				)),
			});
			let _ = self.apply_onboarding(onboarding::Event::Submitted {
				guild,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Server onboarding was not queued; try again",
				)),
			});
			return;
		}
		if let Command::ServerSettings { guild, request, .. } = command {
			let _ = self.apply_server_settings(server_settings::Event {
				guild,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Server settings were not queued; reload to continue",
				)),
				refreshed: None,
			});
			return;
		}
		if let Command::EditProfile { user, request, .. } = command {
			self.reject_own_profile(user, request);
			return;
		}
		if let Command::EditServerProfile {
			user,
			guild,
			request,
			..
		} = command
		{
			self.reject_own_server_profile(user, guild, request);
			return;
		}
		if let Command::BadgeSettings { request, .. } = command {
			self.apply_badge_settings(
				request,
				Err(auth::Failure::ProtocolAt(
					"Badge settings were not queued; try again",
				)),
			);
			return;
		}
		if matches!(command, Command::GuildFolders(_)) {
			self.apply_guild_folders(Err(auth::Failure::ProtocolAt(
				"Server organization was not queued; try again",
			)));
			return;
		}
		if let Command::GroupAction { action, request } = command {
			let _ = self.apply_group_action(group_actions::Event::Written {
				channel: action.channel(),
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Group action was not queued; try again",
				)),
			});
			return;
		}
		if let Command::SendServerInvite {
			guild,
			user,
			request,
			..
		} = command
		{
			let _ = self.apply_server_action(server_actions::Event::InviteSent {
				guild,
				user,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Invite was not queued; try again",
				)),
			});
			return;
		}
		if let Command::ChannelAction {
			guild,
			channel,
			request,
			..
		} = command
		{
			let _ = self.apply_channel_action(channel_actions::Event::Finished {
				guild,
				channel,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Channel action was not queued; try again",
				)),
			});
			return;
		}
		if let Command::ServerAction { action, request } = command {
			let _ = self.apply_server_action(server_actions::Event::Written {
				action,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Server action was not queued; try again",
				)),
			});
			return;
		}
		if let Command::ChannelList { request, write, .. } = command {
			let _ = self.apply_channel_list(channel_list::Event::Written {
				guild: write.guild,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"Channel list change was not queued; try again",
				)),
			});
			return;
		}
		if let Command::UserAction {
			action, request, ..
		} = command
		{
			let _ = self.apply_user_action(user_actions::Event::Written {
				action,
				request,
				result: Err(auth::Failure::ProtocolAt(
					"User action was not queued; try again",
				)),
			});
			return;
		}
		if let Command::CreatePost {
			parent, request, ..
		} = command
		{
			self.apply_post(parent, request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::Archives {
			parent, request, ..
		} = command
		{
			self.apply_archives(parent, request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::ThreadStarter {
			thread, request, ..
		} = command
		{
			self.apply_thread_starter(thread, request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::ThreadPreview {
			thread, request, ..
		} = command
		{
			self.apply_thread_preview(thread, request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::MessageRequestPreviews { channels, request } = command {
			self.apply_message_request_previews(&channels, request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::ForumSummaries { channels, request } = command {
			self.apply_forum_summaries(
				request,
				channels
					.into_iter()
					.map(|channel| (channel, Err(auth::Failure::Capacity)))
					.collect(),
			);
			return;
		}
		if let Command::ForumPosts {
			parent, request, ..
		} = command
		{
			self.apply_forum_posts(parent, request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::Search {
			channel, request, ..
		}
		| Command::Pins {
			channel, request, ..
		} = command
		{
			self.apply_search(channel, request, Err(auth::Failure::Capacity));
			return;
		}
		if matches!(command, Command::CancelSearch | Command::CancelGifs) {
			return;
		}
		if let Command::Gifs { request, .. } = command {
			self.apply_gifs(request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::GifFavorites { request, .. } = command {
			self.apply_gif_favorites(request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::EmojiFrecency { request, .. } = command {
			self.apply_emoji_frecency(request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::Edit {
			channel,
			message,
			request,
			..
		} = command
		{
			self.apply_edit_result(channel, message, request, Err(WRITE_QUEUE_FULL));
			return;
		}
		if let Command::ClearEmbeds {
			channel,
			message,
			request,
			..
		} = command
		{
			self.apply_edit_result(channel, message, request, Err(WRITE_QUEUE_FULL));
			return;
		}
		if let Command::Pin {
			request,
			channel,
			message,
			pinned,
		} = command
		{
			self.apply(Envelope {
				generation: self.generation,
				event: Event::Pinned {
					request,
					channel,
					message,
					pinned,
					result: Err(WRITE_QUEUE_FULL),
				},
			});
			return;
		}
		if let Command::MarkRead {
			channel,
			message,
			request,
			..
		} = command
		{
			let _ = self.apply_read_state(read_state::Event::Result {
				channel,
				message,
				request,
				result: Err(auth::Failure::RateLimited),
			});
			self.read_state.status = Some((channel, "Work queue full; read marker was not sent"));
			return;
		}
		if let Command::MarkGuildRead { guild, request } = command {
			let _ = self.apply_read_state(read_state::Event::GuildAck {
				guild,
				request,
				result: Err(auth::Failure::RateLimited),
			});
			return;
		}
		if let Command::MarkAllRead { request, .. } = command {
			let _ = self.apply_read_state(read_state::Event::AllAck {
				request,
				acked: 0,
				result: Err(auth::Failure::RateLimited),
			});
			return;
		}
		if let Command::PollVoters(request) = command {
			let _ = self.apply_poll_voters(polls::VotersPage {
				channel: request.channel,
				message: request.message,
				answer: request.answer,
				request: request.request,
				result: Err(auth::Failure::RateLimited),
			});
			return;
		}
		if let Command::Reactions(command) = command {
			let event = match command {
				reactions::Command::Read {
					channel,
					message,
					request,
				} => reactions::Event::Read {
					channel,
					message,
					request,
					result: Err(auth::Failure::RateLimited),
				},
				reactions::Command::Set {
					channel,
					message,
					request,
					..
				} => reactions::Event::Written {
					channel,
					message,
					request,
					result: Err(auth::Failure::RateLimited),
				},
				reactions::Command::Users {
					channel,
					message,
					emoji,
					request,
					..
				} => reactions::Event::Users {
					channel,
					message,
					emoji,
					request,
					result: Err(auth::Failure::RateLimited),
				},
			};
			let _ = self.apply_reactions(event);
			self.status = "Work queue full; reaction action was not sent";
			return;
		}
		if let Command::JoinInvite { request, .. } = command {
			self.apply_invite_join(
				request,
				Err(auth::Failure::ProtocolAt(
					"Join was not sent · work queue full",
				)),
			);
			return;
		}
		if let Command::CreateGuild { sequence, .. } = command {
			self.apply_guild_created(
				sequence,
				Err(auth::Failure::ProtocolAt(
					"Server creation was not queued; check Discord before retrying",
				)),
			);
			return;
		}
		if let Command::Invite { code } = command {
			self.apply_invite(code, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::Profile {
			user,
			guild,
			request,
			..
		} = command
		{
			self.apply_profile(user, guild, request, Err(auth::Failure::Capacity));
			return;
		}
		if matches!(command, Command::CancelProfile) {
			return;
		}
		if let Command::GuildTagProfile { guild, request } = command {
			self.apply_guild_tag(guild, request, Err(auth::Failure::Capacity));
			return;
		}
		if let Command::StreamPreview {
			guild,
			channel,
			user,
			request,
		} = command
		{
			self.apply_stream_preview(guild, channel, user, request, Err(auth::Failure::Capacity));
			return;
		}

		if let Command::Stage(cmd) = command {
			self.apply_voice(voice::Event::StageActionResult {
				request: cmd.request(),
				result: Err(auth::Failure::ProtocolAt(
					"Stage action was not queued; try again",
				)),
			});
			return;
		}
		if let Command::Voice(control) = command {
			match control {
				voice::Command::RingRecipient {
					channel, request, ..
				} => self.apply_voice(voice::Event::RingFailed {
					channel,
					request,
					message: "Recipient ringing was not sent; the work queue is full",
				}),
				voice::Command::Sync { .. } => {
					self.status = "Call status could not refresh; reopen the DM to retry"
				}
				voice::Command::Join {
					channel, request, ..
				}
				| voice::Command::ConfirmSession {
					channel, request, ..
				}
				| voice::Command::Ring { channel, request } => self.apply_voice(voice::Event::Failed {
					channel,
					request,
					message: "Call action was not sent; the work queue is full",
				}),
				voice::Command::SetCamera {
					channel, request, ..
				} => {
					if let Some(call) = &mut self.voice.active
						&& call.channel == channel
						&& call.request == request
					{
						call.camera = false;
						self.status = "Camera control was not sent; camera is off locally";
					}
				}
				_ => self.status = "Call control was not sent; local mute/hangup still applies",
			}
			return;
		}
		if matches!(&command, Command::Members { .. }) {
			self.invalidate_members();
			return;
		}
		if let Command::Prefetch(command) = command {
			// The click that adopted a rejected preload fails as its own request would.
			match *command {
				Command::History {
					channel, request, ..
				} => {
					if let preload::Arrival::Adopted(own, _) = self.preload.conversations.arrived(
						request,
						false,
						std::time::Instant::now(),
					) {
						self.command_rejected(Command::History {
							channel,
							before: None,
							after: None,
							request: own,
						});
					}
				}
				Command::Profile {
					user,
					guild,
					request,
					..
				} => self.apply_profile(user, guild, request, Err(auth::Failure::Capacity)),
				_ => {}
			}
			return;
		}
		if let Command::History {
			channel, request, ..
		} = &command
		{
			if self.selected != Some(*channel) || *request != self.request || !self.history_pending
			{
				return;
			}
			self.cancel_history();
			self.status = "Work queue full; action was not sent";
			self.freshness = Freshness::Stale;
			return;
		}
		if let Command::Send { nonce, .. }
		| Command::VerifiedSend { nonce, .. }
		| Command::VerifiedUpload { nonce, .. }
		| Command::Forward { nonce, .. } = command
		{
			self.apply(Envelope {
				generation: self.generation,
				event: Event::SendResult {
					nonce,
					result: Err(SENDING_TOO_FAST),
				},
			});
			return;
		}
		self.status = "Work queue full; action was not sent";
		// Nothing was sent, so a refused delete leaves the shown history accurate.
		if !matches!(command, Command::Delete { .. }) {
			self.freshness = Freshness::Stale;
		}
	}
	/// Apply an incoming event envelope to update local state and reconciliation caches.
	pub fn apply(&mut self, envelope: Envelope) {
		self.apply_with_permissions(envelope, None);
	}
	/// Apply an event envelope with optional precalculated permission caches.
	fn apply_with_permissions(
		&mut self,
		envelope: Envelope,
		prepared_permissions: Option<permissions::Permissions>,
	) {
		self.reply_deletions.0.clear();
		if envelope.generation != self.generation {
			return;
		}
		if self.handle_private_message_event(&envelope.event) {
			return;
		}
		if let Event::Startup(startup) = envelope.event {
			if startup.bytes() > model::account::MAX_BYTES {
				self.cancel_history();
				self.auth = auth::AuthState::Failed;
				self.status = "Account startup exceeds safe capacity";
				return;
			}
			let cached = startup.cached;
			if cached
				&& (self.auth != auth::AuthState::Authenticating
					|| self.user.is_some()
					|| self.cached_startup)
			{
				// Only a session still waiting for its first READY may show the saved copy.
				return;
			}
			if !cached
				&& self.cached_startup
				&& self
					.user
					.as_ref()
					.is_some_and(|shown| shown.id != startup.user.id)
			{
				self.forget_cached_startup();
			}
			// The live READY's own relationship, gate and presence events follow it; until they
			// arrive, the saved ones stay on screen instead of flashing empty.
			let carried = (!cached && self.cached_startup).then(|| self.saved_account_state());
			let PreparedStartup {
				data,
				permissions: prepared,
				..
			} = *startup;
			let Startup {
				premium_type,
				user,
				guilds,
				channels,
				permissions,
				read_state,
				notifications,
				session_dnd,
				mut warnings,
				threads,
			} = data;
			self.apply_with_permissions(
				Envelope {
					generation: envelope.generation,
					event: Event::Ready {
						user,
						guilds,
						channels,
						permissions,
					},
				},
				Some(prepared),
			);
			if self.auth != auth::AuthState::Authenticated {
				return;
			}
			self.set_premium_type(premium_type);
			self.thread_info.clear();
			self.apply_thread_changes(None, threads);
			warnings.read_state |= self.apply_read_state(read_state).is_err();
			if let Some(settings) = notifications {
				warnings.notifications |= self.apply_notification_preferences(settings).is_err();
			}
			let _ =
				self.apply_notification_preferences(notifications::Event::Presence(session_dnd));
			self.cached_startup = cached;
			if let Some(carried) = carried {
				self.restore_saved_account_state(carried);
			}
			if cached {
				// Shown, not connected: actions that need the Gateway stay blocked until READY.
				self.gateway_connected = false;
				self.status = "Connecting to Discord…";
				return;
			}
			self.apply(Envelope {
				generation: envelope.generation,
				event: Event::StartupWarnings(warnings),
			});
			return;
		}
		if matches!(envelope.event, Event::Ready { .. } | Event::Resync) {
			self.startup_warnings = Default::default();
			self.failure_detail = None;
			self.failure_report = None;
		}
		if matches!(envelope.event, Event::Resync) {
			self.read_state.reset();
			self.notification_preferences = Default::default();
		}
		if matches!(
			envelope.event,
			Event::Ready { .. } | Event::Disconnected | Event::Resync
		) {
			if matches!(envelope.event, Event::Ready { .. } | Event::Resync) {
				self.set_premium_type(0);
			}
			self.interrupt_preloads();
			self.interrupt_stickers();
			self.posts.clear_summaries();
			self.interactions.reset();
			self.application_commands.clear();
			self.local_activities.clear();
			self.invalidate_messaging_permissions(None);
			self.interrupt_own_profile();
			self.interrupt_own_server_profile();
		}
		if let Event::Typing(signal) = &envelope.event {
			self.observe_typing_at(
				*signal,
				std::time::SystemTime::now(),
				std::time::Instant::now(),
			);
			return;
		}
		if let Event::MemberPresence {
			guild,
			channel,
			request,
			updates,
		} = &envelope.event
		{
			if envelope.event.bytes() <= MAX_MEMBER_PRESENCE_BYTES {
				self.apply_member_presence(*guild, *channel, *request, updates);
			}
			return;
		}
		if matches!(envelope.event, Event::TypingSent(_)) {
			return;
		}
		if let Event::DirectPresence(updates) = &envelope.event {
			if envelope.event.bytes() <= MAX_MEMBER_PRESENCE_BYTES {
				self.apply_direct_presence(updates);
			} else {
				self.direct_presence_lossy = true;
			}
			return;
		}
		if matches!(envelope.event, Event::PresenceBootstrapped) {
			self.settle_saved_presences();
			return;
		}
		if let Event::SharedGuildPresence(updates) = &envelope.event {
			// Only a fallback: an oversized batch is dropped without marking friends lossy.
			if envelope.event.bytes() <= MAX_MEMBER_PRESENCE_BYTES {
				self.apply_shared_guild_presence(updates);
			}
			return;
		}
		// Preserve the running total through channel-create/permission bursts at guild admission.
		if !matches!(
			&envelope.event,
			Event::ChannelCreated(_) | Event::ChannelRestored(_) | Event::Permissions(_)
		) {
			self.navigation_index.bytes.set(None);
		}
		let access_changed = envelope.event.changes_access();
		// Command permissions are evaluated live from `permissions`; member, role and channel
		// updates keep the index. Only a lost bot conversation invalidates its own index.
		if let Event::Unavailable(channel) = &envelope.event
			&& self.application_commands.scope == Some(*channel)
		{
			self.application_commands.clear();
		}
		// Ephemeral names must not outlive navigation identity/permission replacement.
		if access_changed {
			self.typing.clear_all();
		}
		let previous_access = access_changed.then(|| self.permission_access()).flatten();
		let previous_member_list = (access_changed && self.members.is_some()).then(|| {
			self.selected
				.and_then(|id| self.channel(id))
				.and_then(|channel| self.member_list_id(channel))
		});
		if let Event::ChannelRestored(channel) = &envelope.event
			&& (channel.id.0 == 0
				|| !matches!(channel.kind, 0 | 2 | 4 | 5 | 13..=16)
				|| !channel.guild.is_some_and(|guild| {
					guild.0 != 0 && self.guilds.iter().any(|known| known.id == guild)
				})
				|| self.channel(channel.id).is_some())
		{
			return;
		}
		let archive_mutation = match &envelope.event {
			Event::ThreadRemoved { guild, id } => Some((*guild, *id)),
			Event::ThreadChanged { guild, patch } => Some((*guild, patch.id)),
			_ => None,
		};
		if let Some((_, id)) = archive_mutation {
			self.forget_channel_reference_name(id);
		}
		if archive_mutation.is_some_and(|(guild, id)| {
			self.archives.as_ref().is_some_and(|view| {
				view.guild == guild
					&& (view.loading
						|| view
							.page
							.as_ref()
							.is_some_and(|page| page.threads.iter().any(|thread| thread.id == id)))
			})
		}) {
			self.clear_archives();
		}
		if let Event::ThreadChanged { guild, patch } = &envelope.event
			&& !self
				.channel(patch.id)
				.is_some_and(|c| c.guild == Some(*guild) && matches!(c.kind, 10..=12))
		{
			return;
		}
		if let Event::ThreadRemoved { guild, id } = &envelope.event
			&& !self
				.channel(*id)
				.is_some_and(|c| c.guild == Some(*guild) && matches!(c.kind, 10..=12))
		{
			return;
		}
		self.timeline
			.set_preserve_deleted_messages(self.preserve_deleted_messages);
		self.invalidate_resident_event(&envelope.event);
		self.observe_channel_action(&envelope.event);
		if let Event::ChannelCreated(channel) = &envelope.event {
			self.observe_dm_reopened(channel.id);
			self.observe_group_change(channel.id, true);
		}
		if let Event::ChannelChanged(patch) = &envelope.event
			&& (!matches!(patch.name, Patch::Absent)
				|| !matches!(patch.icon, Patch::Absent)
				|| !matches!(patch.kind, Patch::Absent))
		{
			self.observe_group_change(patch.id, false);
		}
		self.filter_view_revisions(&envelope.event);
		self.revision += 1;
		if matches!(
			&envelope.event,
			Event::Disconnected | Event::Resync | Event::PermissionsChanged | Event::Ready { .. }
		) || matches!(&envelope.event,Event::Unavailable(id) if Some(*id)==self.selected)
			|| matches!(&envelope.event,Event::RecipientRemoved{channel,user} if Some(*channel)==self.selected && self.user.as_ref().is_some_and(|u|u.id==*user))
		{
			self.clear_search();
			self.search_target = None;
		}
		self.observe_thread_starter(&envelope.event);
		// Search is a snapshot. A mutation can race an in-flight index response; invalidate
		// its snippets instead of restoring deleted/edited text from an older index.
		if matches!(&envelope.event,Event::Patch(p) if Some(p.channel)==self.selected)
			|| matches!(&envelope.event,Event::Delete{channel,..}|Event::DeleteBulk{channel,..} if Some(*channel)==self.selected)
		{
			self.clear_search();
		}
		let previous_channel = self.selected;
		let previous_tail = matches!(
			&envelope.event,
			Event::History { .. } | Event::Message(_) | Event::Patch(_) | Event::SendResult { .. }
		)
		.then(|| self.timeline.iter().next_back().map(|message| message.id))
		.flatten();
		let incoming_tail = match &envelope.event {
			Event::Message(message)
				if !self.history_targeted && Some(message.channel) == self.selected =>
			{
				Some(message.id)
			}
			Event::SendResult {
				nonce,
				result: Ok(message),
			} if !self.history_targeted
				&& Some(message.channel) == self.selected
				&& self.pending.iter().any(|pending| {
					pending.nonce == *nonce && pending.channel == message.channel
				}) =>
			{
				Some(message.id)
			}
			_ => None,
		};
		let result = match envelope.event {
			Event::Startup(_) => {
				unreachable!("startup is applied atomically before ordinary events")
			}
			Event::StartupWarnings(warnings) => {
				self.startup_warnings.read_state |= warnings.read_state;
				self.startup_warnings.notifications |= warnings.notifications;
				self.startup_warnings.sessions |= warnings.sessions;
				self.startup_warnings.presence |= warnings.presence;
				self.startup_warnings.emojis |= warnings.emojis;
				self.startup_warnings.stickers |= warnings.stickers;
				self.startup_warnings.entries |= warnings.entries;
				if warnings.read_state {
					self.read_state.reset();
				}
				if warnings.notifications || warnings.sessions {
					self.invalidate_startup_preferences(warnings.notifications, warnings.sessions);
				}
				if warnings.presence {
					self.clear_direct_presences();
					// Without READY's presence, a missing record no longer means offline.
					self.direct_presence_lossy = true;
				}
				Ok(())
			}
			Event::GuildFolders(result) => {
				self.apply_guild_folders(result);
				Ok(())
			}
			Event::AccountSettings { folders, .. } => {
				self.folders_stale |= folders && self.guild_folders.is_some();
				Ok(())
			}
			Event::Typing(_) => unreachable!("typing is handled before timeline invalidation"),
			Event::Permissions(mut event) => {
				let known = |id: Id| self.guild(id).is_some();
				match &mut event {
					permissions::Event::Snapshot(snapshot)
						if snapshot.guilds.iter().any(|guild| !known(guild.id)) =>
					{
						return;
					}
					permissions::Event::Guild(guild) if !known(guild.id) => return,
					permissions::Event::Members(members) => {
						members.retain(|(guild, _, _)| known(*guild))
					}
					permissions::Event::Role { guild, .. }
					| permissions::Event::RoleRemoved { guild, .. }
					| permissions::Event::Member { guild, .. }
					| permissions::Event::Owner { guild, .. }
					| permissions::Event::UnavailableGuild(guild)
					| permissions::Event::TemporarilyUnavailableGuild(guild)
						if !known(*guild) =>
					{
						return;
					}
					permissions::Event::Channel {
						guild: Some(guild), ..
					} if !known(*guild) => return,
					_ => {}
				}
				if let permissions::Event::Channel { channel, guild, .. } = &mut event {
					let actual = self.channel(*channel).and_then(|c| c.guild);
					if guild.is_some() && actual.is_some() && *guild != actual {
						return;
					}
					if guild.is_none() {
						*guild = actual;
					}
				}
				if let permissions::Event::UnavailableGuild(guild)
				| permissions::Event::TemporarilyUnavailableGuild(guild) = &event
				{
					if matches!(&event, permissions::Event::TemporarilyUnavailableGuild(_)) {
						self.suspend_server_onboarding(*guild);
					} else {
						self.forget_server_onboarding(*guild);
					}
					self.voice
						.stage_instances
						.retain(|inst| inst.guild_id != *guild);
				}
				self.server_admin.permissions_changed(&event);
				self.update_permissions(event)
			}
			Event::Archives {
				parent,
				request,
				result,
			} => {
				self.apply_archives(parent, request, result);
				Ok(())
			}
			Event::ThreadStarter {
				thread,
				request,
				result,
			} => {
				self.apply_thread_starter(thread, request, result);
				Ok(())
			}
			Event::ThreadPreview {
				thread,
				request,
				result,
			} => {
				self.apply_thread_preview(thread, request, result);
				Ok(())
			}
			Event::MessageRequestPreviews {
				channels,
				request,
				result,
			} => {
				self.apply_message_request_previews(&channels, request, result);
				Ok(())
			}
			Event::ForumSummaries { request, results } => {
				self.apply_forum_summaries(request, results);
				Ok(())
			}
			Event::ForumPosts {
				parent,
				request,
				result,
			} => {
				self.apply_forum_posts(parent, request, result);
				Ok(())
			}
			Event::PostCreated {
				parent,
				request,
				result,
			} => {
				self.apply_post(parent, request, result);
				Ok(())
			}
			Event::Search {
				channel,
				request,
				result,
			} => {
				self.apply_search(channel, request, result);
				Ok(())
			}
			Event::StickerEntitlement { user, premium_type } => {
				if self.user.as_ref().is_some_and(|own| own.id == user) {
					match premium_type {
						Patch::Absent => {}
						Patch::Null => self.set_premium_type(0),
						Patch::Value(kind) => self.set_premium_type(kind),
					}
				}
				Ok(())
			}
			Event::StickerPacks(result) => {
				self.apply_sticker_packs(result);
				Ok(())
			}
			Event::Sticker { id, result } => {
				self.apply_sticker(id, result);
				Ok(())
			}
			Event::GuildStickers { guild, stickers } => {
				if let Some(index) = self.guilds.iter().position(|g| g.id == guild) {
					let previous = self.guilds[index]
						.stickers
						.as_ref()
						.map_or(0, sticker_bytes);
					if !valid_stickers(&stickers, MAX_GUILD_STICKERS)
						|| stickers.iter().any(|s| s.guild_id != Some(guild))
						|| self.navigation_bytes().saturating_sub(previous)
							+ sticker_bytes(&stickers)
							+ self.permissions.bytes()
							> model::account::MAX_BYTES
					{
						self.guilds[index].stickers = None;
						self.navigation_index.bytes.set(None);
						self.fail(auth::Failure::Capacity);
						return;
					}
					self.guilds[index].stickers = Some(stickers);
					self.navigation_index.bytes.set(None);
				}
				Ok(())
			}
			Event::Gifs { request, result } => {
				self.apply_gifs(request, result);
				Ok(())
			}
			Event::GifFavorites {
				request,
				result,
				frequent_emoji,
			} => {
				if result.is_ok() && self.gifs.sync_pending == Some(request) {
					self.apply_emoji_ranking(frequent_emoji);
				}
				self.apply_gif_favorites(request, result);
				Ok(())
			}
			Event::EmojiFrecency { request, result } => {
				self.apply_emoji_frecency(request, result);
				Ok(())
			}
			Event::ReadState(event) => self.apply_read_state(event),
			Event::NotificationPreferences(event) => self.apply_notification_preferences(event),
			Event::MessagingPermissions { request, result } => {
				self.apply_messaging_permissions(request, result);
				Ok(())
			}
			Event::UserAction(event) => {
				let friendship = matches!(
					&event,
					user_actions::Event::Friends(_)
						| user_actions::Event::Friend { .. }
						| user_actions::Event::Relationship { .. }
				);
				let result = self.apply_user_action(event);
				// A new friend's direct presence is authoritative; drop any shared-guild stand-in.
				if friendship && !self.shared_presence_users.is_empty() {
					self.prune_direct_presence();
				}
				result
			}
			Event::ServerAction(event) => self.apply_server_action(event),
			Event::ChannelList(event) => self.apply_channel_list(event),
			Event::ChannelAction(event) => self.apply_channel_action(event),
			Event::ServerSettings(event) => self.apply_server_settings(event),
			Event::Onboarding(event) => self.apply_onboarding(event),
			Event::ServerAdmin(event) => self.apply_server_admin(event),
			Event::GroupAction(event) => self.apply_group_action(event),
			Event::ThreadsSync {
				guild,
				parents,
				threads,
				removed,
			} => self.apply_threads_sync(guild, parents, threads, removed),
			Event::ThreadInfo { guild, changes } => {
				self.apply_thread_changes(Some(guild), changes);
				Ok(())
			}
			Event::Interaction(event) => self.apply_interaction(event),
			Event::ApplicationCommands {
				channel,
				request,
				result,
			} => {
				self.apply_application_commands(channel, request, result);
				Ok(())
			}
			Event::ApplicationCommandsChanged { guild, application } => {
				self.invalidate_application_commands(guild, application);
				Ok(())
			}
			Event::Polls(event) => self.apply_poll(event),
			Event::PollVoters(page) => self.apply_poll_voters(page),
			Event::Reactions(event) => self.apply_reactions(event),
			Event::InviteChallenge { request, challenge } => {
				self.apply_invite_challenge(request, *challenge);
				Ok(())
			}
			Event::JoinInvite { request, result } => {
				self.apply_invite_join(request, result);
				Ok(())
			}
			Event::GuildCreated { sequence, result } => {
				self.apply_guild_created(sequence, result);
				Ok(())
			}
			Event::GuildJoined(guild) => {
				self.observe_server_joined(guild.id);
				if !self.guilds.iter().any(|g| g.id == guild.id) {
					let capacity = self.guilds.capacity();
					let mut bytes = self.navigation_bytes() + guild.bytes() - size_of::<Guild>();
					if guild.id.0 == 0
						|| guild.name.len() > 512
						|| self.guilds.len() + self.channels.len() >= MAX_NAV
						|| bytes + self.permissions.bytes() > model::account::MAX_BYTES
					{
						self.fail(auth::Failure::Capacity);
						return;
					}
					self.guilds.insert(0, guild);
					bytes += (self.guilds.capacity() - capacity) * size_of::<Guild>();
					if bytes + self.permissions.bytes() > model::account::MAX_BYTES {
						self.guilds.remove(0);
						self.guilds.shrink_to_fit();
						self.invalidate_navigation();
						self.fail(auth::Failure::Capacity);
						return;
					}
					self.set_navigation_bytes(bytes);
				}
				Ok(())
			}
			Event::Invite { code, result } => {
				self.apply_invite(code, result.map(|embed| *embed));
				Ok(())
			}
			Event::ProfileEdited {
				user,
				request,
				result,
			} => {
				self.apply_own_profile(user, request, result);
				Ok(())
			}
			Event::ServerProfileEdited {
				user,
				guild,
				request,
				result,
			} => {
				self.apply_own_server_profile(user, guild, request, result);
				Ok(())
			}
			Event::Profile {
				user,
				guild,
				request,
				result,
			} => {
				self.apply_profile(user, guild, request, result);
				Ok(())
			}
			Event::GuildTagProfile {
				guild,
				request,
				result,
			} => {
				self.apply_guild_tag(guild, request, result);
				Ok(())
			}
			Event::StreamPreview {
				guild,
				channel,
				user,
				request,
				result,
			} => {
				self.apply_stream_preview(guild, channel, user, request, result);
				Ok(())
			}
			Event::BadgeSettings { request, result } => {
				self.apply_badge_settings(request, result);
				Ok(())
			}

			Event::GuildEmojis { guild, emojis } => {
				if let Some(index) = self.guilds.iter().position(|g| g.id == guild) {
					let previous = self.guilds[index]
						.emojis
						.as_ref()
						.map_or(0, custom_emoji_bytes);
					let navigation_bytes = self.navigation_bytes();
					if !valid_custom_emojis(&emojis)
						|| navigation_bytes - previous
							+ custom_emoji_bytes(&emojis)
							+ self.permissions.bytes()
							> model::account::MAX_BYTES
					{
						self.guilds[index].emojis = None;
						self.navigation_index.bytes.set(None);
						self.fail(auth::Failure::Capacity);
						return;
					}
					self.guilds[index].emojis = Some(emojis);
					self.navigation_index.bytes.set(None);
					if self.guilds.iter().all(|guild| guild.emojis.is_some()) {
						self.startup_warnings.emojis = false;
					}
				}
				Ok(())
			}
			Event::GuildChanged(patch) => {
				if !matches!(patch.default_message_notifications, Patch::Absent)
					&& self.server_settings.guild == Some(patch.id)
					&& self.server_settings.pending
				{
					self.server_settings.notification_default_changed = true;
				}
				if let Some(index) = self.guilds.iter().position(|guild| guild.id == patch.id) {
					let previous = self.guilds[index].clone();
					let guild = &mut self.guilds[index];
					match patch.default_message_notifications {
						Patch::Value(level) => {
							guild.default_message_notifications = (level <= 1).then_some(level)
						}
						Patch::Null => guild.default_message_notifications = None,
						Patch::Absent => {}
					}
					match patch.name {
						Patch::Value(name) => guild.name = name.chars().take(128).collect(),
						Patch::Null => guild.name.clear(),
						Patch::Absent => {}
					}
					match patch.icon {
						Patch::Value(icon) => guild.icon = valid_avatar_hash(&icon).then_some(icon),
						Patch::Null => guild.icon = None,
						Patch::Absent => {}
					}
					match patch.banner {
						Patch::Value(banner) => {
							guild.banner = valid_avatar_hash(&banner).then_some(banner)
						}
						Patch::Null => guild.banner = None,
						Patch::Absent => {}
					}
					match patch.premium_tier {
						Patch::Value(tier) if tier <= 3 => guild.premium_tier = Some(tier),
						Patch::Value(_) | Patch::Null => guild.premium_tier = None,
						Patch::Absent => {}
					}
					match patch.premium_subscription_count {
						Patch::Value(count) if count <= 1_000_000 => {
							guild.premium_subscription_count = Some(count)
						}
						Patch::Value(_) | Patch::Null => guild.premium_subscription_count = None,
						Patch::Absent => {}
					}
					match patch.premium_progress_bar_enabled {
						Patch::Value(enabled) => guild.premium_progress_bar_enabled = Some(enabled),
						Patch::Null => guild.premium_progress_bar_enabled = None,
						Patch::Absent => {}
					}
					if self.navigation_bytes() + self.permissions.bytes()
						> model::account::MAX_BYTES
					{
						self.guilds[index] = previous;
						self.navigation_index.bytes.set(None);
						self.fail(auth::Failure::Capacity);
						return;
					}
				}
				Ok(())
			}
			Event::ChannelCreated(channel) | Event::ChannelRestored(channel) => {
				if self.archived_thread == Some(channel.id)
					&& self.channel(channel.id).is_some_and(|old| {
						old.id == channel.id
							&& (old.guild != channel.guild
								|| old.parent_id != channel.parent_id
								|| old.kind != channel.kind)
					}) {
					return;
				}
				if matches!(channel.kind, 10..=12)
					&& (!channel
						.guild
						.is_some_and(|guild| self.guild(guild).is_some())
						|| self.channel(channel.id).is_some_and(|old| {
							old.id == channel.id
								&& (old.guild != channel.guild || !matches!(old.kind, 10..=12))
						})) {
					return;
				}
				let old = self.channel_index(channel.id);
				let capacity = self.channels.capacity();
				let mut navigation_bytes = self.navigation_bytes()
					- old.map_or(0, |index| self.channels[index].bytes())
					+ channel.bytes()
					- if old.is_none() {
						size_of::<Channel>()
					} else {
						0
					};
				if channel.recipients.len() > 64
					|| (old.is_none() && self.channels.len() + self.guilds.len() >= MAX_NAV)
					|| navigation_bytes + self.permissions.bytes() > model::account::MAX_BYTES
				{
					self.fail(auth::Failure::Capacity);
					return;
				}
				if self
					.archives
					.as_ref()
					.is_some_and(|view| view.parent == channel.id)
				{
					self.clear_archives();
				}
				let channel_id = channel.id;
				let channel_is_stage = channel.is_stage();
				if let Some(index) = old {
					if self.archived_thread == Some(channel.id)
						&& self.channels[index].guild == channel.guild
						&& self.channels[index].parent_id == channel.parent_id
						&& self.channels[index].kind == channel.kind
					{
						self.archived_thread = None;
					}
					if let Some(latest) = self.channels[index].last_message {
						self.read_state.activity.observe_latest(channel.id, latest);
					}
					self.channels[index] = channel;
				} else {
					let id = channel.id;
					self.navigation_index
						.channels
						.get_mut()
						.insert(id, self.channels.len());
					self.channels.push(channel);
					navigation_bytes +=
						(self.channels.capacity() - capacity) * size_of::<Channel>();
					if navigation_bytes + self.permissions.bytes() > model::account::MAX_BYTES {
						self.channels.pop();
						self.channels.shrink_to_fit();
						self.invalidate_navigation();
						self.fail(auth::Failure::Capacity);
						return;
					}
					self.navigation_index
						.channel_stamp
						.set(Some(self.channel_stamp()));
				}
				self.set_navigation_bytes(navigation_bytes);
				if let Some(call) = &mut self.voice.active
					&& call.channel == channel_id
				{
					if channel_is_stage {
						if call.stage_listen_only() {
							call.camera = false;
						}
					} else {
						call.suppressed = false;
						call.request_to_speak = false;
					}
				}
				Ok(())
			}
			Event::ChannelChanged(patch) | Event::ThreadChanged { patch, .. } => {
				if self
					.archives
					.as_ref()
					.is_some_and(|view| view.parent == patch.id)
				{
					self.clear_archives();
				}
				if let Some(index) = self.channel_index(patch.id) {
					let previous = self.channels[index].clone();
					let channel = &mut self.channels[index];
					if let Some(latest) = channel.last_message {
						self.read_state.activity.observe_latest(channel.id, latest);
					}
					match patch.last_message {
						Patch::Value(id) => channel.last_message = Some(id),
						Patch::Null => channel.last_message = None,
						Patch::Absent => {}
					}
					match patch.name {
						Patch::Value(name) => channel.name = name.chars().take(128).collect(),
						Patch::Null => channel.name.clear(),
						Patch::Absent => {}
					}
					match patch.icon {
						Patch::Value(hash) => {
							channel.icon = model::valid_avatar_hash(&hash).then_some(hash)
						}
						Patch::Null => channel.icon = None,
						Patch::Absent => {}
					}
					match patch.parent_id {
						Patch::Value(id) => channel.parent_id = Some(id),
						Patch::Null => channel.parent_id = None,
						Patch::Absent => {}
					}
					if let Patch::Value(position) = patch.position {
						channel.position = position;
					}
					if let Patch::Value(kind) = patch.kind {
						channel.kind = kind;
					}
					if let Patch::Value(count) = patch.message_count {
						channel.message_count = Some(count);
					}
					match patch.user_limit {
						Patch::Value(limit) => channel.user_limit = Some(limit),
						Patch::Null => channel.user_limit = None,
						Patch::Absent => {}
					}
					match patch.bitrate {
						Patch::Value(bits) => channel.bitrate = Some(bits),
						Patch::Null => channel.bitrate = None,
						Patch::Absent => {}
					}
					match patch.topic {
						Patch::Value(topic) => channel.topic = Some(topic),
						Patch::Null => channel.topic = None,
						Patch::Absent => {}
					}
					if let Patch::Value(seconds) = patch.slowmode {
						channel.slowmode = seconds;
					}
					match patch.tags {
						Patch::Value(tags) => channel.tags = Some(tags),
						Patch::Null => channel.tags = None,
						Patch::Absent => {}
					}
					match patch.owner {
						Patch::Value(owner) => channel.owner = Some(owner),
						Patch::Null => channel.owner = None,
						Patch::Absent => {}
					}
					if self.navigation_bytes() + self.permissions.bytes()
						> model::account::MAX_BYTES
					{
						self.channels[index] = previous;
						self.navigation_index.bytes.set(None);
						self.fail(auth::Failure::Capacity);
						return;
					}
					if self.selected == Some(self.channels[index].id)
						&& !navigable(&self.channels[index])
					{
						self.arrived_home();
						self.invalidate_members();
						self.timeline.clear();
						self.cancel_history();
						self.freshness = Freshness::Unavailable;
					}
				}
				Ok(())
			}
			Event::Voice(event) => {
				self.apply_voice(event);
				Ok(())
			}
			Event::RecipientAdded { channel, user } => {
				self.observe_group_recipient(channel, user.id, true);
				if !self.apply_dm_recipient_added(channel, user) {
					return;
				}
				Ok(())
			}
			Event::RecipientRemoved { channel, user } => {
				self.observe_group_recipient(channel, user, false);
				if self.user.as_ref().is_some_and(|u| u.id == user) {
					self.end_voice_channel(channel);
					self.read_state.forget(channel);
					self.forget_direct_inbox(channel);
					self.channels.retain(|c| c.id != channel);
					self.prune_direct_presence();
					if self.selected == Some(channel) {
						self.invalidate_members();
						self.timeline.clear();
						self.freshness = Freshness::Unavailable;
						self.cancel_history();
						self.status = "Conversation unavailable; account removed";
					}
					return;
				}
				self.remove_dm_recipient(channel, user);
				Ok(())
			}
			Event::MemberPresence { .. }
			| Event::DirectPresence(_)
			| Event::SharedGuildPresence(_)
			| Event::PresenceBootstrapped
			| Event::TypingSent(_) => {
				unreachable!("presence handled before timeline revision")
			}
			Event::MemberSearch { request, result } => {
				self.searched_members(request, result);
				Ok(())
			}
			Event::Members(list) => {
				if !self.gateway_connected
					|| self.freshness == Freshness::Unavailable
					|| !self.can_view(list.channel)
					|| self.selected != Some(list.channel)
					|| self
						.members
						.as_ref()
						.is_none_or(|m| m.request != list.request || m.guild != list.guild)
				{
					return;
				}
				let ranges_left = self.members.as_ref().is_some_and(|current| {
					!current.ranges.is_empty()
						&& !list.ranges.is_empty()
						&& current.ranges != list.ranges
				});
				let invalid = list.slots.len() > 200
					|| list.slots.iter().flatten().any(|slot| match slot {
						MemberSlot::Person(row) => {
							!row.valid() || row.roles.len() > model::permissions::MAX_MEMBER_ROLES
						}
						MemberSlot::Group(id) => id.is_empty() || id.len() > 32,
					})
					|| list.slot_bytes() > 256 * 1024
					|| list.groups.len() > model::permissions::MAX_ROLES + 2;
				if invalid {
					if !ranges_left {
						self.members.as_mut().unwrap().freshness = Freshness::Unavailable;
					}
				} else if ranges_left {
					if list.freshness == Freshness::Fresh {
						let protect = self
							.members
							.as_ref()
							.map(|current| current.ranges.clone())
							.unwrap_or_default();
						self.member_chunks.merge(&list);
						self.member_chunks.evict(&protect);
					}
				} else {
					let kept_ranges = self.members.as_ref().map(|m| m.ranges.clone());
					for slot in list.slots.iter().flatten() {
						if let MemberSlot::Person(member) = slot {
							self.timeline.apply_author_membership(
								member.user.id,
								&member.roles,
								member.nick.as_deref(),
							);
						}
					}
					let mut list = list;
					if list.ranges.is_empty()
						&& let Some(ranges) = kept_ranges.filter(|ranges| !ranges.is_empty())
					{
						list.ranges = ranges;
					}
					self.member_chunks.merge(&list);
					self.member_chunks.evict(&list.ranges);
					self.members = Some(list);
				}
				Ok(())
			}
			Event::Ready {
				permissions,
				user,
				guilds,
				channels,
			} => {
				self.clear_direct_presences();
				// READY starts a complete snapshot; a presence warning may follow it.
				self.direct_presence_lossy = false;
				if self
					.user
					.as_ref()
					.is_some_and(|previous| previous.id != user.id)
				{
					self.cancel_history();
					self.auth = auth::AuthState::Failed;
					self.reset_onboarding();
					self.status = "Different account rejected; log out before switching accounts";
					return;
				}
				let permission_state = match prepared_permissions.map(Ok).unwrap_or_else(|| {
					let spare_bytes = (guilds.capacity() - guilds.len()) * size_of::<Guild>()
						+ (channels.capacity() - channels.len()) * size_of::<Channel>();
					prepare_navigation(&user, &guilds, &channels, permissions, spare_bytes)
				}) {
					Ok(permissions) => permissions,
					Err(status) => {
						self.cancel_history();
						self.auth = auth::AuthState::Failed;
						self.status = status;
						return;
					}
				};
				let mut current: Vec<_> = channels.iter().collect();
				current.sort_unstable_by_key(|channel| channel.id);
				let current_channel = |id| {
					current
						.binary_search_by_key(&id, |channel| channel.id)
						.ok()
						.map(|index| current[index])
				};
				let mut removed: BTreeSet<_> = self
					.channels
					.iter()
					.filter(|old| {
						current_channel(old.id).is_none_or(|channel| {
							(navigable(old) && !navigable(channel))
								|| (old.supports_text() != channel.supports_text())
						})
					})
					.map(|channel| channel.id)
					.collect();
				let unavailable = self.selected.is_some_and(|id| {
					current_channel(id).is_none_or(|channel| !navigable(channel))
				});
				if unavailable && let Some(selected) = self.selected {
					removed.insert(selected);
				}
				drop(current);
				self.remove_channels(&removed);
				self.cancel_history();
				if unavailable {
					let reopening = self.reopening;
					self.arrived_home();
					self.reopening = reopening;
					self.freshness = Freshness::Unavailable;
				} else {
					self.freshness = Freshness::Stale;
				}
				self.voice.roster.clear();
				self.voice.own_stage_participant = None;
				self.voice.stage_instances.clear();
				self.voice.stage_pending = false;
				self.voice.stage_request = 0;
				self.voice.stage_ending = None;
				self.voice.stage_write_target = None;
				self.voice.stage_write_superseded = false;
				self.voice.stage_error = None;
				self.voice.preview = None;
				self.voice.dm_calls.clear();
				self.voice.dm_participants.clear();
				self.voice.dm_ringing.clear();
				self.voice.ring_error = None;
				self.members = None;
				self.member_search = Default::default();
				self.clear_profile();
				self.profile_cache.clear();
				self.clear_guild_tag();
				self.guild_tag_cache.clear();
				self.read_state.reset();
				self.notification_preferences = notifications::Preferences::default();
				self.cancel_user_action();
				self.cancel_server_action();
				self.cancel_channel_list();
				self.cancel_channel_action();
				self.cancel_server_settings();
				self.cancel_onboarding();
				self.cancel_server_admin();
				self.cancel_group_action();
				self.cancel_invite_join();
				self.cancel_guild_creation();
				self.user_actions.reset();
				self.server_actions.reset();
				self.channel_list.reset();
				self.channel_actions.reset();
				self.server_settings.reset();
				if !self.cached_startup
					&& self.auth == auth::AuthState::Authenticated
					&& self
						.user
						.as_ref()
						.is_some_and(|previous| previous.id == user.id)
				{
					self.reconnect_onboarding(&guilds);
				} else {
					self.reset_onboarding();
				}
				self.server_admin.reset();
				self.server_admin.preserve_cancelled_nickname();
				self.group_actions.reset();
				self.clear_own_profile();
				self.clear_own_server_profile();
				self.user = Some(user);
				self.guilds = guilds;
				self.channels = channels;
				self.permissions = permission_state;
				self.archived_thread = None;
				self.interrupt_gif_favorites();
				self.auth = auth::AuthState::Authenticated;
				self.gateway_connected = true;
				self.status = if unavailable {
					"Conversation no longer available in navigation"
				} else {
					""
				};
				Ok(())
			}
			Event::History {
				channel,
				mut request,
				older,
				mut messages,
			} => {
				if preload::is_preload(request) {
					match self.preload.conversations.arrived(
						request,
						true,
						std::time::Instant::now(),
					) {
						preload::Arrival::Adopted(own, _) => request = own,
						preload::Arrival::Keep => return self.park_preloaded(channel, messages),
						preload::Arrival::Drop => return,
					}
				}
				if self.selected != Some(channel)
					|| request != self.request
					|| !self.history_pending
					|| !self.can_read_history(channel)
					|| !self
						.channels
						.iter()
						.any(|loaded| loaded.id == channel && loaded.supports_text())
				{
					return;
				}
				messages.retain(|message| !message.ephemeral);
				let mut ids = BTreeSet::new();
				let has_deleted_reference = messages.iter().any(|message| message.reply_deleted);
				if older != self.history_before.is_some()
					|| messages.len() > 50
					|| messages.iter().any(|message| {
						message.channel != channel
							|| (has_deleted_reference && !Timeline::valid_message(message))
							|| self
								.history_before
								.is_some_and(|before| message.id >= before)
							|| self.history_after.is_some_and(|after| message.id <= after)
							|| !ids.insert(message.id)
					}) {
					self.cancel_history();
					self.fail(auth::Failure::Protocol);
					return;
				}
				for message in &messages {
					self.record_reply_deletion(message);
				}
				self.history_pending = false;
				if !older
					&& self.history_after.is_none()
					&& let Some(latest) = messages.iter().map(|m| m.id).max()
				{
					self.observe_last_message(channel, latest);
				}
				for message in &mut messages {
					if self.reactions.invalidated(message.id) {
						// Keep newer live counts without retaining stale message content.
						message.reactions = self
							.timeline
							.get(message.id)
							.and_then(|current| current.reactions.clone());
					}
				}
				self.older_exhausted = if older {
					// A short page of older messages is the conversation's start.
					messages.len() < 50
				} else if let Some(after) = self.history_after {
					// A newer page extends the loaded window; it keeps a start already reached.
					after.0 == 0 || (self.older_exhausted && !self.timeline.is_empty())
				} else if self.history_targeted {
					// A page fetched around a target can be short on its newer side, so it never
					// proves the start; scrolling up loads older pages that do.
					false
				} else {
					messages.len() < 50
				};
				if self.history_after.is_some() {
					self.newer_cursor = messages.iter().map(|m| m.id).max();
					self.newer_may_have_more = messages.len() == 50;
				}
				let jump = self.history_after.is_some() && self.timeline.is_empty();
				if self.older_exhausted {
					self.timeline.mark_start_loaded();
				}
				let r = self.timeline.finish_page(messages, older);
				let start = self.start_request.take() == Some(request);
				if r.is_ok() && start {
					// Even an empty page is the start: the view shows what sits above it.
					self.start_jump = true;
				} else if r.is_ok() && jump {
					self.search_target = self.timeline.iter().next().map(|m| m.id);
					if self.search_target.is_none() {
						self.status = "No messages returned after this boundary; use Jump to present to reload";
					}
				}
				if r.is_ok() {
					self.finish_history_navigation(channel, request);
					self.freshness = if self.gateway_connected {
						Freshness::Fresh
					} else {
						Freshness::Stale
					};
				}
				r
			}
			Event::HistoryFailed {
				channel,
				mut request,
				failure,
			} => {
				let mut adopted = false;
				if preload::is_preload(request) {
					let preload::Arrival::Adopted(own, _) = self.preload.conversations.arrived(
						request,
						false,
						std::time::Instant::now(),
					) else {
						return;
					};
					request = own;
					adopted = true;
				}
				if self.selected != Some(channel)
					|| request != self.request
					|| !self.history_pending
				{
					return;
				}
				if failure == auth::Failure::Capacity && adopted {
					// Preloads give way to clicks and never reached the service: ask for the
					// page as the click would have.
					self.preload.retry = Some(self.history(None));
					return;
				}
				if failure == auth::Failure::Capacity {
					self.command_rejected(Command::History {
						channel,
						request,
						before: None,
						after: None,
					});
					return;
				}
				self.cancel_history();
				if failure == auth::Failure::Forbidden {
					self.clear_search();
					self.application_commands.clear();
					self.invalidate_members();
					self.timeline.clear();
					self.freshness = Freshness::Unavailable;
					self.status = "Channel unavailable or permission denied";
				} else {
					self.fail(failure);
				}
				Ok(())
			}
			Event::Message(mut m) => {
				let channel = m.channel;
				let category_unread_before = self.category_message_unread(channel);
				if self.timeline.get(m.id).is_some_and(|old| {
					old.edited_at
						.is_none_or(|at| m.edited_at.is_some_and(|new| new >= at))
				}) {
					self.message_actions.observe_content(m.channel, m.id);
					if m.embeds.is_empty() && m.embeds_suppressed {
						self.message_actions.observe_embeds(m.channel, m.id);
					}
				}
				self.typing_message(&m);
				if let Some(post) = self
					.channel_index(m.channel)
					.and_then(|index| self.channels.get_mut(index))
					.filter(|c| matches!(c.kind, 10..=12))
				{
					post.message_count = post.message_count.map(|n| n.saturating_add(1));
				}
				let deletion = if m.reply_deleted && self.accepts_reply_source(&m) {
					self.record_reply_deletion(&m);
					if self.selected == Some(m.channel) {
						self.timeline.observe_deleted_reference(&m)
					} else {
						Ok(())
					}
				} else {
					Ok(())
				};
				self.observe_notification(&m);
				self.observe_last_message(m.channel, m.id);
				if self.selected == Some(m.channel)
					&& self.reactions.invalidated(m.id)
					&& m.reactions.is_some()
				{
					self.queue_reaction_read(m.id);
				}
				if self.reactions.invalidated(m.id) {
					m.reactions = self
						.timeline
						.get(m.id)
						.and_then(|old| old.reactions.clone());
				}
				self.confirm(&m);
				let result = if deletion.is_err() {
					deletion
				} else if self.selected == Some(m.channel)
                    && self.can_view(m.channel)
                    && self.freshness != Freshness::Unavailable
                    // Do not splice a new live tail into a deliberately browsed history page.
                    // Loaded edits still reconcile; navigation/read state continues to observe it.
                    && (!self.history_targeted || self.timeline.get(m.id).is_some())
				{
					self.timeline.insert(m, true, false)
				} else {
					Ok(())
				};
				if let Some(before) = category_unread_before {
					self.refresh_category_activity(channel, before);
				}
				result
			}
			Event::Patch(mut p) => {
				if self.timeline.get(p.id).is_some_and(
					|old| !matches!(p.edited, Patch::Value(at) if old.edited_at.is_some_and(|old| at < old)),
				) {
					if !matches!(p.content, Patch::Absent) {
						self.message_actions.observe_content(p.channel, p.id);
					}
					if matches!(&p.embeds, Patch::Value(embeds) if embeds.is_empty())
						|| matches!(p.embeds_suppressed, Patch::Value(true))
					{
						self.message_actions.observe_embeds(p.channel, p.id);
					}
				}
				// A card's cache holds a copy, so an edit must make it read the reply again.
				if !matches!(p.content, Patch::Absent) || !matches!(p.edited, Patch::Absent) {
					self.thread_previews.mark_stale(p.channel, p.id);
				}
				if self.selected == Some(p.channel)
					&& self.reactions.invalidated(p.id)
					&& !matches!(p.reactions, Patch::Absent)
				{
					self.queue_reaction_read(p.id);
				}
				if self.reactions.invalidated(p.id) {
					p.reactions = Patch::Absent;
				}
				if self.selected == Some(p.channel)
					&& self.can_view(p.channel)
					&& self.freshness != Freshness::Unavailable
				{
					self.timeline.patch(p)
				} else {
					Ok(())
				}
			}
			Event::Delete { channel, id } => {
				self.parked_replies.forget_targets(channel, &[id]);
				self.read_state.activity.delete(channel, id);
				self.forget_pending_replies(channel, &[id]);
				// A card must never keep showing a reply that no longer exists.
				self.thread_previews.forget(channel, &[id]);
				if let Some(channel) = self
					.channels
					.iter_mut()
					.find(|c| c.id == channel && c.last_message == Some(id))
				{
					self.read_state.activity.observe_latest(channel.id, id);
					channel.last_message = None;
				}
				if self.selected == Some(channel) {
					self.deleted_navigation_target(channel, id);
					if self.reply_target() == Some(id) {
						self.reply = None;
					}
					self.timeline.delete(id)
				} else {
					Ok(())
				}
			}
			Event::Edited {
				channel,
				message,
				request,
				result,
			} => {
				self.apply_edit_result(channel, message, request, result);
				Ok(())
			}
			Event::Pinned {
				channel,
				message,
				pinned,
				request,
				result,
			} => {
				self.apply_pin_result(channel, message, pinned, request, result);
				Ok(())
			}
			Event::DeleteBulk { channel, ids } => {
				self.parked_replies.forget_targets(channel, &ids);
				self.thread_previews.forget(channel, &ids);
				if ids.len() <= 100 {
					for id in &ids {
						self.read_state.activity.delete(channel, *id);
					}
					self.forget_pending_replies(channel, &ids);
				}
				if let Some(channel) = self
					.channels
					.iter_mut()
					.find(|c| c.id == channel && c.last_message.is_some_and(|id| ids.contains(&id)))
					&& let Some(id) = channel.last_message.take()
				{
					self.read_state.activity.observe_latest(channel.id, id);
				}
				if ids.len() > 100 {
					Err("Bulk deletion exceeds safe capacity")
				} else if self.selected == Some(channel) {
					for id in &ids {
						self.deleted_navigation_target(channel, *id);
					}
					if self.reply_target().is_some_and(|id| ids.contains(&id)) {
						self.reply = None;
					}
					ids.into_iter().try_for_each(|id| self.timeline.delete(id))
				} else {
					Ok(())
				}
			}
			Event::SendResult { nonce, result } => {
				let mut reconciliation = Ok(());
				match result {
					Ok(m) => {
						let correlated = self
							.user
							.as_ref()
							.is_some_and(|user| user.id == m.author.id)
							&& (self.pending.iter().any(|pending| {
								pending.nonce == nonce && pending.channel == m.channel
							}) || self.timeline.get(m.id).is_some_and(|known| {
								known.channel == m.channel
									&& known.author.id == m.author.id
									&& known.nonce.as_deref() == Some(nonce.as_str())
							}));
						if correlated {
							if let Some(sticker) = self
								.pending
								.iter()
								.find(|p| p.nonce == nonce && p.channel == m.channel)
								.and_then(|p| p.sticker.clone())
							{
								self.remember_sticker(sticker);
							}
							self.observe_notification(&m);
							self.observe_last_message(m.channel, m.id);
							self.start_slowmode(m.channel);
							self.guide_message_sent(m.channel);
						}
						let accepted_reference = correlated && self.accepts_reply_source(&m);
						if accepted_reference {
							self.record_reply_deletion(&m);
						}
						if let Some(p) = self.pending.iter_mut().find(|p| p.nonce == nonce) {
							p.delivery = Delivery::Confirmed;
							p.confirmed = Some(m.id);
						}
						if accepted_reference
							&& self.selected == Some(m.channel)
							&& let Err(status) = self.timeline.observe_deleted_reference(&m)
						{
							reconciliation = Err(status);
						}
						if reconciliation.is_ok()
							&& self.selected == Some(m.channel)
							&& self.can_view(m.channel)
							&& self.freshness != Freshness::Unavailable
							&& self.timeline.get(m.id).is_none()
							&& !self.history_targeted
							&& (!m.reply_deleted || accepted_reference)
							&& self.timeline.insert(m, false, false).is_err()
						{
							reconciliation = Err("Message exceeds safe capacity");
						}
					}
					Err(f) => {
						if let Some(p) = self
							.pending
							.iter_mut()
							.find(|p| p.nonce == nonce && p.delivery != Delivery::Confirmed)
						{
							(p.delivery, p.reason) = match f {
								auth::Failure::Ambiguous => (Delivery::Ambiguous, None),
								auth::Failure::Forbidden => {
									(Delivery::Rejected, Some(SEND_FORBIDDEN))
								}
								f => (Delivery::Rejected, Some(f.label())),
							};
						}
						if f.ends_session() {
							self.fail(f);
						} else {
							self.status = f.label();
						}
					}
				}
				self.pending.retain(|p| p.delivery != Delivery::Confirmed);
				if !self.pending.iter().any(|p| p.delivery == Delivery::Sending) {
					self.send_throttle_seen = false;
				}
				reconciliation
			}
			Event::SendThrottled { nonce } => {
				// Once per burst, like Discord: a dismissed notice stays away until every queued
				// message has gone out.
				if !self.send_throttle_seen
					&& self
						.pending
						.iter()
						.any(|p| p.nonce == nonce && p.delivery == Delivery::Sending)
				{
					self.send_throttled = true;
				}
				Ok(())
			}
			Event::SendChallenge {
				nonce,
				reply,
				challenge,
			} => {
				self.apply_send_challenge(nonce, reply, *challenge);
				Ok(())
			}
			Event::Failure(f) => {
				self.fail(f);
				Ok(())
			}
			Event::FailureDetail(detail) => {
				self.failure_detail = Some(detail);
				self.failure_report = None;
				Ok(())
			}
			Event::Rejected(command) => {
				self.command_rejected(*command);
				Ok(())
			}
			Event::TokenRefreshed(_) => Ok(()),
			Event::Disconnected => {
				self.release_message_challenge(
					"Verification ended by disconnect; retry the message",
				);
				self.member_search = Default::default();
				self.cancel_message_actions();
				self.cancel_user_action();
				self.cancel_server_action();
				self.cancel_channel_list();
				self.cancel_channel_action();
				self.cancel_server_settings();
				self.cancel_onboarding();
				self.cancel_server_admin();
				self.cancel_group_action();
				self.cancel_invite_join();
				self.cancel_guild_creation();
				self.read_state.cancel();
				self.clear_profile();
				// The voice socket is independent and a RESUME replays roster changes, so the call,
				// roster and known DM calls all stay. Only a fresh READY invalidates the voice state.
				self.voice.incoming = None;
				if std::mem::replace(&mut self.gateway_connected, false) {
					self.cancel_history();
					self.freshness = Freshness::Stale;
				}
				// Retry notifications must not invalidate a REST reload started during the outage.
				self.status = "Reconnecting…";
				Ok(())
			}
			Event::Resumed => {
				self.member_search = Default::default();
				self.gateway_connected = true;
				self.cancel_history();
				self.freshness = Freshness::Stale;
				self.status = "";
				Ok(())
			}
			Event::Resync | Event::PermissionsChanged => {
				self.cancel_message_actions();
				self.cancel_user_action();
				self.cancel_server_action();
				self.cancel_channel_list();
				self.cancel_channel_action();
				self.cancel_server_settings();
				self.cancel_onboarding();
				self.cancel_server_admin();
				self.cancel_group_action();
				self.cancel_invite_join();
				self.cancel_guild_creation();
				self.clear_direct_presences();
				// Until the next READY, a missing record is unknown, not offline.
				self.direct_presence_lossy = true;
				self.permissions = permissions::Permissions::default();
				self.read_state.cancel();
				self.clear_profile();
				self.profile_cache.clear();
				self.clear_guild_tag();
				self.guild_tag_cache.clear();
				self.disconnect_voice(
					"Discord session or permissions changed; rejoin after refreshing",
				);
				self.member_search = Default::default();
				self.members = None;
				self.timeline.clear();
				// Missed edits and deletes are not replayed, and lost access must not keep
				// the copy, so it is read again like the timeline.
				self.reset_thread_starter();
				self.freshness = Freshness::Stale;
				self.cancel_history();
				self.status = "";
				Ok(())
			}
			Event::Unavailable(channel) | Event::ThreadRemoved { id: channel, .. } => {
				let mut removed = BTreeSet::from([channel]);
				removed.extend(
					self.channels
						.iter()
						.filter(|c| matches!(c.kind, 10..=12) && c.parent_id == Some(channel))
						.map(|c| c.id),
				);
				self.remove_channels(&removed);
				self.status = "Channel unavailable or permission denied";
				Ok(())
			}
		};
		// Older-page retention can evict the live tail, including an arrival racing the
		// page. Once detached, later live messages must not bridge the missing range.
		if result.is_ok()
			&& self.selected == previous_channel
			&& self.history_before.is_some()
			&& let Some(tail) = previous_tail.max(incoming_tail)
			&& !self.timeline.is_deleted(tail)
			&& self
				.timeline
				.iter()
				.next_back()
				.is_none_or(|message| message.id < tail)
		{
			self.history_targeted = true;
			self.newer_cursor = None;
			self.newer_may_have_more = false;
		}
		if let Err(status) = result {
			self.clear_cached_history();
			self.status = status;
			self.freshness = Freshness::Stale;
			self.timeline.clear();
			self.cancel_history();
		}
		if self
			.reply_target()
			.is_some_and(|target| self.timeline.is_deleted(target))
		{
			self.reply = None;
		}
		if self
			.polls
			.voters
			.as_ref()
			.is_some_and(|voters| self.timeline.is_deleted(voters.message))
		{
			self.polls.voters = None;
		}
		if access_changed {
			self.reconcile_permissions(previous_access);
			if self
				.channel_actions
				.member_lookup
				.request
				.as_ref()
				.is_some_and(|r| !self.can_lookup_channel_members(r.channel))
			{
				self.channel_actions.member_lookup = Default::default();
			}
			if let Some(previous) = previous_member_list {
				let current = self
					.selected
					.and_then(|id| self.channel(id))
					.and_then(|channel| self.member_list_id(channel));
				if previous != current {
					// Let the visible pane request the new list; late snapshots lose their request scope.
					self.close_members();
				}
			}
			self.reconcile_notifications();
			self.prune_resident();
			self.prune_post_summaries();
		}
		if self.search.is_some() && !self.can_search() {
			self.clear_search();
		}
		if self
			.archives
			.as_ref()
			.is_some_and(|view| !self.can_archive(view.parent, view.kind))
		{
			self.clear_archives();
		}
		if access_changed {
			self.prune_direct_presence();
		}
		if self
			.server_settings
			.guild
			.is_some_and(|guild| !self.can_manage_guild(guild))
		{
			self.server_settings.reset();
		}
		if let Some(guild) = self.server_admin.guild {
			self.prune_integration_access(guild);
			if !self.can_open_audit_log_settings(guild) {
				self.server_admin.revoke_audit_access();
			}
			if !self.can_open_emoji_settings(guild)
				&& !self.can_open_member_settings(guild)
				&& !self.can_open_role_settings(guild)
				&& !self.can_open_integration_settings(guild)
				&& !self.can_retain_channel_integrations(guild)
				&& !self.can_open_audit_log_settings(guild)
				&& !self.can_moderate_guild(guild)
			{
				let unconfirmed = self.server_admin.nickname_in_flight();
				// Record a still-pending target before the sequence bump drops its response.
				// (Cancelled writes are already recorded by `cancel_server_admin`.)
				if let Some((pending_guild, pending_user)) = self.pending_nickname_target() {
					self.mark_nickname_uncertain(pending_guild, pending_user);
				}
				self.server_admin.reset();
				if unconfirmed {
					// The settings data stays cleared and access stays revoked, but the request
					// was sent and may apply: leave a failed, unconfirmed result for the editor.
					self.server_admin.error =
						Some("Could not confirm the nickname change; reload and check");
					self.server_admin.needs_refresh = true;
				}
			} else {
				if !self.can_open_emoji_settings(guild) {
					self.server_admin.emojis = None;
				}
				if !self.can_open_member_settings(guild) {
					self.server_admin.members = None;
					self.server_admin.revoke_invite_access();
				}
				if !self.can_open_role_settings(guild) {
					self.server_admin.roles = None;
					self.server_admin.selected_role = None;
				}
				if !self.can_open_sticker_settings(guild) {
					// Sticker data follows its own grant, not the shared view's lifetime: a
					// nickname-only moderator must not retain a loaded expressions catalog.
					self.server_admin.stickers = None;
				}
			}
		}
		self.enforce_resident_budget();
	}
	fn invalidate_members(&mut self) {
		self.member_search = Default::default();
		self.member_request = self.member_request.wrapping_add(1);
		self.member_chunks.clear();
		if let Some(list) = &mut self.members {
			list.request = self.member_request;
			list.slots.clear();
			list.start = 0;
			list.groups.clear();
			list.ranges.clear();
			list.freshness = Freshness::Unavailable;
		}
	}
	fn remove_channels(&mut self, removed: &BTreeSet<Id>) {
		self.invalidate_navigation();
		self.thread_info.retain(|id, _| !removed.contains(id));
		for id in removed {
			self.resident.remove(*id);
		}
		if self
			.archives
			.as_ref()
			.is_some_and(|view| removed.contains(&view.parent))
		{
			self.clear_archives();
		}
		if self.archived_thread.is_some_and(|id| removed.contains(&id)) {
			self.archived_thread = None;
		}
		self.channels.retain(|c| !removed.contains(&c.id));
		self.parked_replies.forget_channels(removed);
		self.permissions.forget_channels(removed);
		for id in removed {
			self.permissions.channels.remove(id);
			self.end_voice_channel(*id);
			self.read_state.forget(*id);
			self.forget_direct_inbox(*id);
		}
		if self.selected.is_some_and(|id| removed.contains(&id)) {
			self.clear_search();
			self.search_target = None;
			self.reply = None;
			self.invalidate_members();
			self.timeline.clear();
			self.freshness = Freshness::Unavailable;
			self.cancel_history();
			self.status = "Conversation no longer available in navigation";
		}
	}
	fn confirm(&mut self, message: &Message) {
		if self.user.as_ref().map(|u| u.id) != Some(message.author.id) {
			return;
		}
		if let Some(nonce) = &message.nonce {
			if let Some(sticker) = self
				.pending
				.iter()
				.find(|p| p.nonce == *nonce && p.channel == message.channel)
				.and_then(|p| p.sticker.clone())
			{
				self.remember_sticker(sticker);
			}
			self.pending
				.retain(|p| !(p.nonce == *nonce && p.channel == message.channel));
		}
	}
	fn fail(&mut self, failure: auth::Failure) {
		self.typing.clear_all();
		self.status = failure.label();
		match failure {
			auth::Failure::Expired => self.auth = auth::AuthState::Expired,
			auth::Failure::Challenged => self.auth = auth::AuthState::Challenged,
			_ => {}
		}
		if failure.ends_session() {
			self.application_commands.clear();
			self.interrupt_stickers();
			self.interrupt_gif_favorites();
			self.invalidate_messaging_permissions(Some(failure));
			self.interrupt_own_profile();
			self.interrupt_own_server_profile();
			self.interrupt_badge_settings();
			self.local_activities.clear();
			self.cancel_message_actions();
			if self.folders_pending {
				self.folders_pending = false;
				self.folders_error = Some(failure.label());
			}
			self.cancel_user_action();
			self.cancel_server_action();
			self.cancel_channel_list();
			self.cancel_channel_action();
			self.cancel_server_settings();
			self.cancel_onboarding();
			self.cancel_server_admin();
			self.cancel_group_action();
			self.cancel_invite_join();
			self.cancel_guild_creation();
			self.clear_direct_presences();
			self.clear_cached_history();
			self.clear_search();
			self.search_target = None;
			self.read_state.cancel();
			self.clear_profile();
			self.profile_cache.clear();
			self.clear_guild_tag();
			self.guild_tag_cache.clear();
			self.disconnect_voice(failure.label());
			self.gateway_connected = false;
			self.invalidate_members();
			self.cancel_history();
		}
		self.freshness = Freshness::Stale;
	}
	fn cancel_history(&mut self) {
		self.history_navigation.clear();
		self.typing.clear();
		self.reactions.reset();
		self.polls.reset();
		self.interactions.reset();
		self.search_target = None;
		self.restore_scroll = false;
		self.start_jump = false;
		self.start_request = None;
		self.request += 1;
		self.history_pending = false;
		self.history_after = None;
		self.newer_cursor = None;
		self.newer_may_have_more = false;
		self.timeline.cancel_page();
	}
}

impl Event {
	pub fn ready_navigation(&self) -> Option<(&User, &[Guild], &[Channel])> {
		match self {
			Self::Ready {
				user,
				guilds,
				channels,
				..
			} => Some((user, guilds, channels)),
			Self::Startup(startup) => Some((&startup.user, &startup.guilds, &startup.channels)),
			_ => None,
		}
	}
	/// Events that can change channel scope or permission inputs.
	pub fn changes_access(&self) -> bool {
		matches!(
			self,
			Event::Ready { .. }
				| Event::Startup(_)
				| Event::GroupAction(group_actions::Event::Written {
					result: Ok(None),
					..
				})
				| Event::UserAction(user_actions::Event::Written {
					action: user_actions::Action::CloseDm(_)
						| user_actions::Action::MessageRequest { accept: false, .. },
					result: Ok(()),
					..
				})
				| Event::ServerAction(server_actions::Event::Written {
					action: server_actions::Action::Leave(_) | server_actions::Action::Delete(_),
					result: Ok(None),
					..
				})
				| Event::ServerAdmin(server_admin::Event {
					result: Ok(model::server_admin::Result::Roles(
						model::server_roles::Result::Catalog { .. }
					) | model::server_admin::Result::Member(_)),
					..
				})
				| Event::ChannelAction(channel_actions::Event::Finished {
					result: Ok(channel_actions::Outcome::Channel { .. }
						| channel_actions::Outcome::Deleted),
					..
				})
				| Event::Permissions(_)
				| Event::Resync
				| Event::PermissionsChanged
				| Event::Unavailable(_)
				| Event::ChannelCreated(_)
				| Event::ChannelRestored(_)
				| Event::ChannelChanged(_)
				| Event::ThreadChanged { .. }
				| Event::ThreadRemoved { .. }
				| Event::ThreadsSync { .. }
				| Event::RecipientAdded { .. }
				| Event::RecipientRemoved { .. }
		)
	}

	/// Admission estimate for heap-owned fields; rejects oversized items before entering the UI queue.
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ match self {
				Self::Interaction(event) => event.bytes(),
				Self::ApplicationCommands { result, .. } => {
					result.as_ref().map_or(0, |(commands, _)| {
						commands.capacity() * size_of::<model::application_commands::Command>()
							+ commands
								.iter()
								.map(|command| {
									command.bytes()
										- size_of::<model::application_commands::Command>()
								})
								.sum::<usize>()
					})
				}
				Self::Startup(startup) => startup.bytes(),
				Self::MessagingPermissions { result, .. } => result
					.as_ref()
					.map_or(0, model::messaging_permissions::Snapshot::bytes),
				Self::InviteChallenge { challenge, .. } => challenge.bytes(),
				Self::GroupAction(group_actions::Event::Written {
					result: Ok(Some(patch)),
					..
				}) => [&patch.name, &patch.icon]
					.into_iter()
					.map(|p| match p {
						Patch::Value(s) => s.capacity(),
						_ => 0,
					})
					.sum(),
				Self::ChannelAction(channel_actions::Event::Finished { result, .. }) => {
					result.as_ref().map_or(0, channel_actions::Outcome::bytes)
				}
				Self::Edited { result, .. } => result.as_ref().map_or(0, Message::bytes),
				Self::ServerSettings(event) => {
					event.result.as_ref().map_or(0, |value| {
						size_of::<model::server_settings::Settings>() + value.heap_bytes()
					}) + event.refreshed.as_ref().map_or(0, |value| {
						size_of::<model::server_settings::Settings>() + value.heap_bytes()
					})
				}
				Self::Onboarding(event) => event.bytes(),
				Self::ServerAdmin(event) => event
					.result
					.as_ref()
					.map_or(0, model::server_admin::Result::bytes),
				Self::GuildFolders(result) => result
					.as_ref()
					.map_or(0, model::guild_folders::Settings::heap_bytes),
				Self::ServerAction(server_actions::Event::Written {
					result: Ok(Some(code)),
					..
				}) => code.capacity(),
				Self::ServerAction(server_actions::Event::InviteSent {
					result: Ok(sent), ..
				}) => sent.0.bytes() + sent.1.bytes(),
				Self::UserAction(user_actions::Event::Friends(entries)) => {
					entries.as_ref().map_or(0, |entries| {
						entries.capacity() * size_of::<(User, String)>()
							+ entries
								.iter()
								.map(|(u, n)| u.heap_bytes() + n.capacity())
								.sum::<usize>()
					})
				}
				Self::UserAction(user_actions::Event::DmOpened { result, .. }) => {
					result.as_ref().map_or(0, |channel| channel.bytes())
				}
				Self::UserAction(user_actions::Event::GroupCreated {
					recipients, result, ..
				}) => {
					recipients.capacity() * size_of::<Id>()
						+ result.as_ref().map_or(0, |channel| channel.bytes())
				}
				Self::UserAction(user_actions::Event::Requests(entries)) => {
					entries.as_ref().map_or(0, |e| {
						e.capacity() * size_of::<(User, String, bool)>()
							+ e.iter()
								.map(|(u, n, _)| u.heap_bytes() + n.capacity())
								.sum::<usize>()
					})
				}
				Self::UserAction(user_actions::Event::Request { profile, .. }) => profile
					.as_ref()
					.map_or(0, |(u, n)| u.heap_bytes() + n.capacity()),
				Self::UserAction(user_actions::Event::Written {
					action: user_actions::Action::AddFriend { username },
					..
				}) => username.capacity(),
				Self::UserAction(user_actions::Event::Written {
					action:
						user_actions::Action::Note { text, .. }
						| user_actions::Action::Nickname { text, .. },
					..
				}) => text.capacity(),
				Self::UserAction(user_actions::Event::NoteChanged { text, .. }) => text.capacity(),
				Self::UserAction(user_actions::Event::NoteLoaded { result, .. }) => {
					result.as_ref().map_or(0, String::capacity)
				}
				Self::UserAction(user_actions::Event::Nickname { text, .. }) => text.capacity(),
				Self::UserAction(user_actions::Event::Nicknames(entries)) => {
					entries.capacity() * size_of::<(Id, String)>()
						+ entries
							.iter()
							.map(|(_, text)| text.capacity())
							.sum::<usize>()
				}
				Self::UserAction(user_actions::Event::Friend { profile, .. }) => profile
					.as_ref()
					.map_or(0, |(u, n)| u.heap_bytes() + n.capacity()),
				Self::UserAction(user_actions::Event::FriendProfile((u, n))) => {
					u.heap_bytes() + n.capacity()
				}
				Self::UserAction(user_actions::Event::Challenge { challenge, .. }) => {
					challenge.bytes()
				}
				Self::UserAction(user_actions::Event::Relationships(entries)) => entries
					.as_ref()
					.map_or(0, |e| e.capacity() * size_of::<(Id, bool)>()),
				Self::UserAction(user_actions::Event::MessageRequests(entries)) => entries
					.as_ref()
					.map_or(0, |e| e.capacity() * size_of::<Id>()),
				Self::UserAction(user_actions::Event::MessageRequest { .. }) => size_of::<Id>(),
				Self::UserAction(user_actions::Event::MessageSpams(entries)) => entries
					.as_ref()
					.map_or(0, |e| e.capacity() * size_of::<Id>()),
				Self::UserAction(user_actions::Event::MessageSpam { .. }) => size_of::<Id>(),
				Self::UserAction(user_actions::Event::RequestSpams(entries)) => entries
					.as_ref()
					.map_or(0, |e| e.capacity() * size_of::<Id>()),
				Self::UserAction(user_actions::Event::RequestSpam { .. }) => size_of::<Id>(),
				Self::Archives { result, .. } => {
					result.as_ref().map_or(0, model::archives::Page::bytes)
				}
				Self::ThreadStarter { result, .. } => result.as_ref().map_or(0, Message::bytes),
				Self::ThreadPreview { result, .. } => {
					result.as_ref().map_or(0, thread_previews::Loaded::bytes)
				}
				Self::MessageRequestPreviews {
					channels, result, ..
				} => {
					channels.capacity() * size_of::<Id>()
						+ result
							.as_ref()
							.map_or(0, |messages| messages.iter().map(Message::bytes).sum())
				}
				Self::ForumSummaries { results, .. } => {
					results.capacity()
						* size_of::<(Id, Result<model::forum::Summary, auth::Failure>)>()
						+ results
							.iter()
							.map(|(_, result)| {
								result.as_ref().map_or(0, model::forum::Summary::bytes)
							})
							.sum::<usize>()
				}
				Self::ForumPosts { result, .. } => {
					result.as_ref().map_or(0, model::forum::Page::bytes)
				}
				Self::PostCreated { result, .. } => result.as_ref().map_or(0, Channel::bytes),
				Self::Search {
					result: Ok(search::Outcome::Page(page) | search::Outcome::Pins(page)),
					..
				} => page.bytes(),
				Self::Gifs {
					result: Ok(page), ..
				} => page.bytes(),
				Self::GifFavorites {
					result,
					frequent_emoji,
					..
				} => {
					result.as_ref().map_or(0, |favorites| {
						favorites.capacity() * size_of::<model::Gif>()
							+ favorites
								.iter()
								.map(|gif| gif.bytes() - size_of::<model::Gif>())
								.sum::<usize>()
					}) + frequent_emoji.bytes()
				}
				Self::EmojiFrecency {
					result: Ok(ranking),
					..
				} => ranking.bytes(),
				Self::ReadState(read_state::Event::Snapshot { entries, .. }) => entries
					.as_ref()
					.map_or(0, |e| e.capacity() * size_of::<(Id, Option<Id>, u32)>()),
				Self::NotificationPreferences(event) => event.bytes(),
				Self::ReadState(read_state::Event::Latest(entries)) => {
					entries.capacity() * size_of::<(Id, Patch<Id>)>()
				}
				Self::Reactions(
					reactions::Event::Delta { emoji, .. }
					| reactions::Event::Cleared {
						emoji: Some(emoji), ..
					},
				) => emoji.name.as_ref().map_or(0, String::capacity),
				Self::Reactions(reactions::Event::Read { result, .. }) => {
					result.as_ref().map_or(0, |r| model::reaction_bytes(r))
				}
				Self::PollVoters(page) => page.result.as_ref().map_or(0, |users| {
					users.capacity() * size_of::<User>()
						+ users.iter().map(User::heap_bytes).sum::<usize>()
				}),
				Self::GuildJoined(guild) => guild.bytes(),
				Self::Invite { code, result } => {
					code.capacity() + result.as_ref().map_or(0, |embed| embed.bytes())
				}
				Self::Profile { result, .. }
				| Self::ProfileEdited { result, .. }
				| Self::ServerProfileEdited { result, .. } => result.as_ref().map_or(0, |p| p.bytes()),
				Self::GuildTagProfile { result, .. } => result.as_ref().map_or(0, |p| p.bytes()),
				Self::StreamPreview { result, .. } => result.as_ref().map_or(0, String::capacity),
				Self::BadgeSettings { result, .. } => result
					.as_ref()
					.map_or(0, |s| (s.order.capacity() + s.hidden.capacity()) * 4),
				Self::Voice(event) => event.bytes(),
				Self::Permissions(event) => event.bytes(),
				Self::GuildEmojis { emojis, .. } => custom_emoji_bytes(emojis),
				Self::GuildStickers { stickers, .. } => sticker_bytes(stickers),
				Self::StickerPacks(result) => result.as_ref().map_or(0, stickers::pack_bytes),
				Self::Sticker { result, .. } => result.as_ref().map_or(0, Sticker::heap_bytes),
				Self::GuildChanged(patch) => [&patch.name, &patch.icon, &patch.banner]
					.into_iter()
					.map(|value| match value {
						Patch::Value(value) => value.capacity(),
						_ => 0,
					})
					.sum(),
				Self::ChannelCreated(channel) | Self::ChannelRestored(channel) => channel.bytes(),
				Self::ThreadInfo { changes, .. } => {
					changes.capacity() * size_of::<model::threads::Change>()
				}
				Self::ThreadsSync {
					parents,
					threads,
					removed,
					..
				} => {
					removed.capacity() * size_of::<Id>()
						+ parents
							.as_ref()
							.map_or(0, |p| p.capacity() * size_of::<Id>())
						+ threads.capacity().saturating_sub(threads.len()) * size_of::<Channel>()
						+ threads.iter().map(Channel::bytes).sum::<usize>()
				}
				Self::ChannelChanged(patch) | Self::ThreadChanged { patch, .. } => {
					[&patch.name, &patch.icon]
						.into_iter()
						.map(|p| match p {
							Patch::Value(s) => s.capacity(),
							_ => 0,
						})
						.sum()
				}
				Self::Ready {
					user,
					guilds,
					channels,
					permissions,
				} => {
					permissions.bytes()
						+ user.heap_bytes()
						+ guilds.iter().map(Guild::bytes).sum::<usize>()
						+ channels.iter().map(Channel::bytes).sum::<usize>()
				}
				Self::MemberPresence { updates, .. } => {
					updates.capacity() * size_of::<MemberPresence>()
						+ updates
							.iter()
							.map(MemberPresence::heap_bytes)
							.sum::<usize>()
				}
				Self::DirectPresence(updates) | Self::SharedGuildPresence(updates) => {
					updates.capacity() * size_of::<presence::Update>()
						+ updates
							.iter()
							.map(presence::Update::heap_bytes)
							.sum::<usize>()
				}
				Self::MemberSearch { request, result } => {
					request.query.capacity()
						+ request.users.capacity() * size_of::<Id>()
						+ result.as_ref().map_or(0, |rows| {
							rows.capacity() * size_of::<Member>()
								+ rows.iter().map(Member::bytes).sum::<usize>()
						})
				}
				Self::Members(list) => {
					list.slots.capacity() * size_of::<Option<MemberSlot>>()
						+ list.slot_bytes()
						+ list
							.groups
							.iter()
							.map(|(id, _)| id.capacity())
							.sum::<usize>()
				}
				Self::RecipientAdded { user, .. } => user.heap_bytes(),
				Self::History { messages, .. } => messages.iter().map(Message::bytes).sum(),
				Self::Polls(polls::Event::Result { result, .. }) => {
					result.as_ref().map_or(0, |message| message.bytes())
				}
				Self::Message(m) => m.bytes(),
				Self::Patch(p) => {
					let content = match &p.content {
						Patch::Value(s) => s.capacity(),
						_ => 0,
					};
					content
						+ match &p.poll {
							Patch::Value(Some(poll)) => poll.bytes(),
							_ => 0,
						}
						+ match &p.sticker_items {
							Patch::Value(stickers) => model::sticker_bytes(stickers),
							_ => 0,
						}
						+ match &p.reactions {
							Patch::Value(r) => model::reaction_bytes(r),
							_ => 0,
						}
						+ match &p.mentions {
							Patch::Value(users) => model::mention_bytes(users),
							_ => 0,
						}
						+ match &p.attachments {
							Patch::Value(attachments) => model::attachment_bytes(attachments),
							_ => 0,
						}
						+ match &p.embeds {
							Patch::Value(embeds) => model::embed_bytes(embeds),
							_ => 0,
						}
				}
				Self::DeleteBulk { ids, .. } => ids.capacity() * size_of::<Id>(),
				Self::SendResult { nonce, result } => {
					nonce.capacity() + result.as_ref().map_or(0, Message::bytes)
				}
				Self::SendChallenge {
					nonce, challenge, ..
				} => nonce.capacity() + challenge.bytes(),
				Self::SendThrottled { nonce } => nonce.capacity(),
				// The command keeps its payload; charge the largest one admitted instead of
				// walking every command shape. Sends are reported by nonce instead.
				Self::Rejected(command) => match **command {
					Command::Edit { .. }
					| Command::ClearEmbeds { .. }
					| Command::Delete { .. }
					| Command::Pin { .. }
					| Command::MarkRead { .. }
					| Command::MarkGuildRead { .. }
					| Command::MarkAllRead { .. }
					| Command::Reactions(_)
					| Command::PollVoters(_)
					| Command::Polls(polls::Request {
						action: polls::Action::Vote(_) | polls::Action::End | polls::Action::Read,
						..
					}) => REJECTED_SMALL_COMMAND_BYTES,
					_ => REJECTED_COMMAND_BYTES,
				},
				_ => 0,
			}
	}
}

#[cfg(test)]
mod tests {

	pub(crate) fn grant_permissions(state: &mut State) {
		let Some(user) = &state.user else {
			return;
		};
		state
			.permissions
			.replace(model::permissions::Snapshot {
				guilds: state
					.guilds
					.iter()
					.map(|guild| model::permissions::Guild {
						id: guild.id,
						owner: Some(user.id),
						roles: Some(vec![]),
						member: None,
					})
					.collect(),
				channels: state
					.channels
					.iter()
					.filter_map(|channel| {
						channel.guild.map(|guild| model::permissions::Channel {
							id: channel.id,
							guild,
							overwrites: Some(vec![]),
						})
					})
					.collect(),
			})
			.unwrap();
	}
	#[test]
	fn boost_tier_raises_the_upload_limit_in_its_guild_only() {
		const MIB: u64 = 1024 * 1024;
		let mut state = State {
			guilds: vec![
				Guild {
					premium_tier: Some(2),
					premium_subscription_count: Some(7),
					premium_progress_bar_enabled: Some(true),
					default_message_notifications: None,
					stickers: None,
					emojis: None,
					id: Id(10),
					name: "Level two".into(),
					icon: None,
					banner: None,
				},
				Guild {
					premium_tier: Some(3),
					premium_subscription_count: Some(500),
					premium_progress_bar_enabled: Some(false),
					default_message_notifications: None,
					stickers: None,
					emojis: None,
					id: Id(11),
					name: "Level three".into(),
					icon: None,
					banner: None,
				},
			],
			channels: vec![
				Channel {
					id: Id(20),
					guild: Some(Id(10)),
					parent_id: None,
					kind: 0,
					position: 0,
					name: "synthetic".into(),
					recipients: vec![],
					last_message: None,
					icon: None,
					member_list_id: None,
					message_count: None,
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					tags: None,
					owner: None,
				},
				Channel {
					id: Id(21),
					guild: Some(Id(11)),
					parent_id: None,
					kind: 0,
					position: 0,
					name: "synthetic".into(),
					recipients: vec![],
					last_message: None,
					icon: None,
					member_list_id: None,
					message_count: None,
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					tags: None,
					owner: None,
				},
				Channel {
					id: Id(22),
					guild: None,
					parent_id: None,
					kind: 1,
					position: 0,
					name: "Synthetic DM".into(),
					recipients: vec![],
					last_message: None,
					icon: None,
					member_list_id: None,
					message_count: None,
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					tags: None,
					owner: None,
				},
			],
			..State::default()
		};
		// Free account: server band lifts the cap in guild channels, DM stays at 20 MiB.
		let limit = |state: &State, channel| {
			let limit = state.upload_limit_in(Id(channel));
			(limit.bytes, limit.from_server)
		};
		assert_eq!(limit(&state, 20), (50 * MIB, true));
		assert_eq!(limit(&state, 21), (100 * MIB, true));
		assert_eq!(limit(&state, 22), (20 * MIB, false));
		// Nitro Basic: a server band that only equals the account band is not the reason.
		state.premium_type = 3;
		assert_eq!(limit(&state, 20), (50 * MIB, false));
		assert_eq!(limit(&state, 21), (100 * MIB, true));
		// Full Nitro: account band (1 GiB) is never lowered by a server tier.
		state.premium_type = 2;
		assert_eq!(limit(&state, 20), (1024 * MIB, false));
		// A GuildChanged patch updates tier/count/bar and validates them.
		apply(
			&mut state,
			Event::GuildChanged(GuildPatch {
				banner: Patch::Absent,
				default_message_notifications: Patch::Absent,
				id: Id(10),
				name: Patch::Absent,
				icon: Patch::Absent,
				premium_tier: Patch::Value(9),
				premium_subscription_count: Patch::Value(2_000_000),
				premium_progress_bar_enabled: Patch::Null,
			}),
		);
		// Out-of-range *values* reaching client-core still clear (protocol maps
		// flat out-of-range to Absent before this point; nested clears as Null).
		let guild = state.guild(Id(10)).unwrap();
		assert_eq!(guild.premium_tier, None);
		assert_eq!(guild.premium_subscription_count, None);
		assert_eq!(guild.premium_progress_bar_enabled, None);
		// Absent patches (the flat-invalid protocol mapping) keep stored values.
		apply(
			&mut state,
			Event::GuildChanged(GuildPatch {
				banner: Patch::Absent,
				default_message_notifications: Patch::Absent,
				id: Id(11),
				name: Patch::Absent,
				icon: Patch::Absent,
				premium_tier: Patch::Absent,
				premium_subscription_count: Patch::Absent,
				premium_progress_bar_enabled: Patch::Absent,
			}),
		);
		let guild = state.guild(Id(11)).unwrap();
		assert_eq!(guild.premium_tier, Some(3));
		assert_eq!(guild.premium_subscription_count, Some(500));
		assert_eq!(guild.premium_progress_bar_enabled, Some(false));
	}

	#[test]
	fn rate_limited_sends_stay_pending_and_raise_the_slow_down_notice() {
		let mut state = State {
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: None,
				parent_id: None,
				kind: 1,
				name: "Synthetic DM".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			selected: Some(Id(1)),
			auth: auth::AuthState::Authenticated,
			freshness: Freshness::Fresh,
			gateway_connected: true,
			..State::default()
		};
		let mut queue = || {
			state.drafts.insert(Id(1), "e".into());
			let Command::Send { nonce, .. } = state.prepare_send().unwrap() else {
				panic!()
			};
			nonce
		};
		let (first, second) = (queue(), queue());
		let throttle = |nonce: &str| Event::SendThrottled {
			nonce: nonce.into(),
		};
		apply(&mut state, throttle(&first));
		assert!(state.send_throttled);
		assert_eq!(state.pending[0].delivery, Delivery::Sending);
		// Dismissed once, the notice stays away for the rest of the burst.
		state.dismiss_send_throttle();
		apply(&mut state, throttle(&second));
		assert!(!state.send_throttled);
		// A throttle for a message that is no longer pending raises nothing.
		apply(&mut state, throttle("gone"));
		assert!(!state.send_throttled);
		// Once the queue drains, the next burst is told again.
		state.user = Some(tests::message(1).author);
		for (id, nonce) in [(10, &first), (11, &second)] {
			let mut sent = tests::message(id);
			sent.nonce = Some(nonce.clone());
			apply(
				&mut state,
				Event::SendResult {
					nonce: nonce.clone(),
					result: Ok(sent),
				},
			);
		}
		assert!(state.pending.is_empty());
		state.drafts.insert(Id(1), "e".into());
		let Command::Send { nonce: third, .. } = state.prepare_send().unwrap() else {
			panic!()
		};
		apply(&mut state, throttle(&third));
		assert!(state.send_throttled);
		// Closing a notice after its burst has drained does not hide the next burst's notice.
		let mut sent = tests::message(12);
		sent.nonce = Some(third.clone());
		apply(
			&mut state,
			Event::SendResult {
				nonce: third,
				result: Ok(sent),
			},
		);
		assert!(state.pending.is_empty());
		state.dismiss_send_throttle();
		state.drafts.insert(Id(1), "e".into());
		let Command::Send { nonce: fourth, .. } = state.prepare_send().unwrap() else {
			panic!()
		};
		apply(&mut state, throttle(&fourth));
		assert!(state.send_throttled);
	}
	#[test]
	fn rejected_sends_do_not_invalidate_a_healthy_conversation() {
		let mut state = State {
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: None,
				parent_id: None,
				kind: 1,
				name: "Synthetic DM".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			selected: Some(Id(1)),
			auth: auth::AuthState::Authenticated,
			freshness: Freshness::Fresh,
			gateway_connected: true,
			..State::default()
		};
		let command = state.prepare_send_with_attachment(Some("a.txt")).unwrap();
		let Command::Send { nonce, .. } = &command else {
			panic!()
		};
		let nonce = nonce.clone();
		state.selected = Some(Id(2));
		// The connection's full write queue bounces the send as an event; a send burst must
		// not sign the session out (regression: #1297).
		apply(&mut state, Event::Rejected(Box::new(command)));
		// A delete turned away in the same burst leaves the shown history fresh.
		apply(
			&mut state,
			Event::Rejected(Box::new(Command::Delete {
				channel: Id(1),
				message: Id(9),
			})),
		);
		assert_eq!(state.pending[0].delivery, Delivery::Rejected);
		assert_eq!(state.freshness, Freshness::Fresh);
		assert_eq!(state.auth, auth::AuthState::Authenticated);
		assert!(state.gateway_connected);
		apply(
			&mut state,
			Event::SendResult {
				nonce: nonce.clone(),
				result: Err(auth::Failure::ProtocolAt(
					"Upload cancelled; no message was sent",
				)),
			},
		);
		assert_eq!(state.freshness, Freshness::Fresh);
		assert!(state.gateway_connected);
		apply(
			&mut state,
			Event::SendResult {
				nonce,
				result: Err(auth::Failure::Expired),
			},
		);
		assert_eq!(state.auth, auth::AuthState::Expired);
		assert_eq!(state.freshness, Freshness::Stale);
		assert!(!state.gateway_connected);
	}
	#[test]
	fn attachment_sends_from_an_older_window_keep_caption_and_reply() {
		let mut state = State {
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: None,
				parent_id: None,
				kind: 1,
				name: "Synthetic DM".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			selected: Some(Id(1)),
			auth: auth::AuthState::Authenticated,
			gateway_connected: true,
			..State::default()
		};
		state.history(None);
		let request = state.request;
		apply(
			&mut state,
			Event::History {
				channel: Id(1),
				request,
				older: false,
				messages: (51..101).map(message).collect(),
			},
		);
		state.older_history().unwrap();
		let request = state.request;
		apply(
			&mut state,
			Event::History {
				channel: Id(1),
				request,
				older: true,
				messages: (1..51).map(message).collect(),
			},
		);
		assert!(state.history_before.is_some() && state.freshness == Freshness::Fresh);
		// Reply to an old message with a captioned image.
		state.reply = Some(Reply::to(Id(10)));
		state.drafts.insert(Id(1), "Caption".into());
		let command = state.prepare_send_with_attachments(&["photo.png"]).unwrap();
		assert!(state.reply.is_none() && !state.drafts.contains_key(&Id(1)));
		assert_eq!(state.pending[0].reply, Some(Reply::to(Id(10))));
		// Send jumps to the latest page before the desktop dispatches the upload. That
		// reload is not a channel state, so the attachment gate stays open.
		state.history(None);
		assert_eq!(state.freshness, Freshness::Loading);
		assert!(state.can_attach(Id(1)));
		assert!(matches!(
			&command,
			Command::Send { reply: Some(reply), .. } if reply.target() == Id(10)
		));
		// A send stopped before transport goes back to the composer intact.
		assert!(state.return_unsent(command, "File not sent"));
		assert!(state.pending.is_empty());
		assert_eq!(state.drafts[&Id(1)], "Caption");
		assert_eq!(state.reply, Some(Reply::to(Id(10))));
		assert_eq!(state.status, "File not sent");
		// A rewritten payload returns the raw draft, so a retry rewrites once.
		state.drafts.insert(Id(1), "Caption!".into());
		let command = state.prepare_send_with_attachments(&["photo.png"]).unwrap();
		let Command::Send { nonce, .. } = &command else {
			panic!()
		};
		state.remember_pending_draft(nonce, "Caption".into());
		assert!(state.return_unsent(command, "File not sent"));
		assert!(state.pending.is_empty());
		assert_eq!(state.drafts[&Id(1)], "Caption");
		// A raw draft that would pass the retained cap is not kept.
		let command = state.prepare_send_with_attachments(&["photo.png"]).unwrap();
		let Command::Send { nonce, .. } = &command else {
			panic!()
		};
		state.remember_pending_draft(nonce, "x".repeat(MAX_DRAFT_BYTES));
		assert!(state.pending[0].draft_content.is_none());
		assert!(state.return_unsent(command, "File not sent"));
		assert_eq!(state.drafts[&Id(1)], "Caption");
		// A composer that moved on keeps its newer draft; the row fails and keeps the reply.
		let command = state.prepare_send_with_attachments(&["photo.png"]).unwrap();
		state.drafts.insert(Id(1), "Newer".into());
		assert!(!state.return_unsent(command, "File not sent"));
		assert_eq!(state.drafts[&Id(1)], "Newer");
		assert_eq!(state.pending[0].delivery, Delivery::Rejected);
		assert_eq!(state.pending[0].content, "Caption");
		assert_eq!(state.pending[0].reply, Some(Reply::to(Id(10))));
		// Failed rows can be dismissed; a row still sending cannot.
		let nonce = state.pending[0].nonce.clone();
		assert_eq!(state.discard_pending(&nonce), Some(Id(1)));
		assert!(state.pending.is_empty());
		// A reply started meanwhile is never swapped: the row fails and keeps its own target.
		state.drafts.remove(&Id(1));
		state.reply = Some(Reply::to(Id(10)));
		let command = state.prepare_send_with_attachments(&["photo.png"]).unwrap();
		state.reply = Some(Reply::to(Id(20)));
		assert!(!state.return_unsent(command, "File not sent"));
		assert_eq!(state.reply, Some(Reply::to(Id(20))));
		assert!(!state.drafts.contains_key(&Id(1)));
		assert_eq!(state.pending[0].delivery, Delivery::Rejected);
		assert_eq!(state.pending[0].reply, Some(Reply::to(Id(10))));
		// Deleting a target outside the loaded window still forgets it on failed rows.
		state.selected = Some(Id(2));
		apply(
			&mut state,
			Event::Delete {
				channel: Id(1),
				id: Id(10),
			},
		);
		assert_eq!(state.pending[0].reply, None);
		state.pending[0].reply = Some(Reply::to(Id(11)));
		apply(
			&mut state,
			Event::DeleteBulk {
				channel: Id(3),
				ids: vec![Id(11)],
			},
		);
		assert_eq!(
			state.pending[0].reply,
			Some(Reply::to(Id(11))),
			"other channel"
		);
		apply(
			&mut state,
			Event::DeleteBulk {
				channel: Id(1),
				ids: vec![Id(9), Id(11)],
			},
		);
		assert_eq!(state.pending[0].reply, None);
		state.selected = Some(Id(1));
		state.pending.clear();
		state.drafts.insert(Id(1), "Text".into());
		let Command::Send { nonce, .. } = state.prepare_send().unwrap() else {
			panic!()
		};
		state.discard_pending(&nonce);
		assert_eq!(state.pending.len(), 1);
	}
	#[test]
	fn attachment_only_sends_are_bounded_and_keep_existing_confirmation() {
		let mut state = State {
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: None,
				parent_id: None,
				kind: 1,
				name: "Synthetic DM".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			selected: Some(Id(1)),
			auth: auth::AuthState::Authenticated,
			freshness: Freshness::Fresh,
			gateway_connected: true,
			..State::default()
		};
		assert!(state.prepare_send().is_none());
		state.drafts.insert(Id(1), "@silent".into());
		state.reply = Some(Reply::to(Id(7)));
		assert!(state.prepare_send().is_none());
		assert_eq!(state.drafts[&Id(1)], "@silent");
		assert!(state.pending.is_empty() && state.reply.is_some());
		let full = format!("@silent {}", "é".repeat(MAX_CONTENT));
		state.drafts.insert(Id(1), full.clone());
		assert!(
			matches!(state.prepare_send(), Some(Command::Send { content, .. }) if content == full)
		);
		assert_eq!(state.pending[0].content, full);
		state.pending.clear();
		state
			.drafts
			.insert(Id(1), format!("@silent {}", "x".repeat(MAX_CONTENT + 1)));
		assert!(state.prepare_send().is_none());
		assert!(!state.drafts[&Id(1)].is_empty() && state.pending.is_empty());
		state.drafts.clear();
		for invalid in [
			"",
			" ",
			".",
			"..",
			"../secret.txt",
			"C:\\secret.txt",
			"a\nb",
		] {
			assert!(state.prepare_send_with_attachment(Some(invalid)).is_none());
		}
		assert!(
			state
				.prepare_send_with_attachment(Some(&"é".repeat(129)))
				.is_none()
		);
		assert!(
			state
				.prepare_send_with_attachments(&["a.txt"; MAX_ATTACHMENTS + 1])
				.is_none()
		);
		assert!(
			state
				.prepare_send_with_attachments(&["a.txt", "../b.txt"])
				.is_none()
		);
		assert!(state.pending.is_empty());
		let batch = state
			.prepare_send_with_attachments(&["a.png", "b.png", "c.pdf"])
			.unwrap();
		assert_eq!(state.pending[0].attachments, ["a.png", "b.png", "c.pdf"]);
		state.command_rejected(batch);
		state.pending.clear();
		state.reply = Some(Reply::to(Id(4)));
		let Command::Send {
			content,
			nonce,
			reply,
			..
		} = state
			.prepare_send_with_attachment(Some("résumé.txt"))
			.unwrap()
		else {
			panic!()
		};
		assert!(content.is_empty());
		assert_eq!(reply, Some(Reply::to(Id(4))));
		assert_eq!(state.pending[0].attachments, ["résumé.txt"]);
		assert!(state.draft_bytes() >= "résumé.txt".len() + nonce.len() + size_of::<Pending>());
		apply(
			&mut state,
			Event::SendResult {
				nonce: nonce.clone(),
				result: Err(auth::Failure::Ambiguous),
			},
		);
		assert_eq!(state.pending[0].delivery, Delivery::Ambiguous);
		let mut confirmed = message(10);
		confirmed.nonce = Some(nonce.clone());
		apply(
			&mut state,
			Event::SendResult {
				nonce,
				result: Ok(confirmed),
			},
		);
		assert!(state.pending.is_empty());
		state.freshness = Freshness::Fresh;
		state.drafts.insert(
			Id(2),
			"x".repeat(MAX_DRAFT_BYTES - size_of::<Pending>() - 32),
		);
		assert!(state.prepare_send_with_attachment(Some("a.txt")).is_none());
		state.logout();
		assert!(!state.has_unsent());
	}
	use super::*;

	#[test]
	fn server_selection_restores_viewed_channels_and_revalidates_access() {
		{
			use model::permissions as p;
			let mut state = State {
				user: Some(message(1).author),
				guilds: (1..=2)
					.map(|id| Guild {
						banner: None,
						default_message_notifications: None,
						stickers: None,
						id: Id(id),
						name: "Synthetic".into(),
						icon: None,
						emojis: None,
						premium_tier: None,
						premium_subscription_count: None,
						premium_progress_bar_enabled: None,
					})
					.collect(),
				channels: [(10, 1, 0), (11, 1, 0), (12, 1, 2), (20, 2, 0), (30, 0, 1)]
					.into_iter()
					.map(|(id, guild, kind)| Channel {
						user_limit: None,
						bitrate: None,
						topic: None,
						slowmode: 0,
						id: Id(id),
						guild: (guild != 0).then_some(Id(guild)),
						kind,
						name: "Synthetic".into(),
						position: id as i32,
						parent_id: None,
						recipients: vec![],
						last_message: None,
						icon: None,
						member_list_id: None,
						tags: None,
						message_count: None,
						owner: None,
					})
					.collect(),
				..State::default()
			};
			state
				.permissions
				.replace(p::Snapshot {
					guilds: (1..=2)
						.map(|id| p::Guild {
							id: Id(id),
							owner: Some(Id(999)),
							member: Some(p::Member {
								roles: vec![],
								timeout_until: None,
							}),
							roles: Some(vec![p::Role {
								id: Id(id),
								name: String::new(),
								color: 0,
								secondary_color: None,
								tertiary_color: None,
								position: 0,
								hoist: false,
								managed: false,
								bits: p::VIEW_CHANNEL | p::READ_MESSAGE_HISTORY,
							}]),
						})
						.collect(),
					channels: state
						.channels
						.iter()
						.filter_map(|c| {
							c.guild.map(|guild| p::Channel {
								id: c.id,
								guild,
								overwrites: Some(vec![]),
							})
						})
						.collect(),
				})
				.unwrap();
			assert!(matches!(
				state.select_guild(Id(1)),
				Some(Command::History {
					channel: Id(10),
					..
				})
			));
			// A joined server opens once delivered; choosing another server cancels that.
			state.invite_join.navigate =
				Some((std::time::Instant::now(), model::JoinedTarget::Guild(Id(2))));
			assert!(state.navigate_after_join().is_some());
			assert_eq!(
				state
					.selected
					.and_then(|id| state.channel(id))
					.and_then(|c| c.guild),
				Some(Id(2))
			);
			assert!(state.navigate_after_join().is_none());
			state.invite_join.navigate =
				Some((std::time::Instant::now(), model::JoinedTarget::Guild(Id(2))));
			state.select(Id(11));
			assert!(state.navigate_after_join().is_none());
			assert_eq!(state.selected, Some(Id(11)));
			state.select(Id(20));
			assert!(matches!(
				state.select_guild(Id(1)),
				Some(Command::History {
					channel: Id(11),
					..
				})
			));
			state.drafts.insert(Id(11), "Unsent draft".into());
			let request = state.request;
			assert!(state.select_guild(Id(1)).is_none());
			assert_eq!(state.request, request);
			assert_eq!(state.drafts[&Id(11)], "Unsent draft");
			state.select(Id(30));
			assert_eq!(
				state.last_viewed_channels.len(),
				2,
				"DMs are not server history"
			);
			assert!(matches!(
				state.select_guild(Id(1)),
				Some(Command::History {
					channel: Id(11),
					..
				})
			));
			state.select(Id(20));
			state
				.permissions
				.channels
				.get_mut(&Id(11))
				.unwrap()
				.overwrites = Some(vec![p::Overwrite {
				id: Id(1),
				kind: 0,
				allow: 0,
				deny: p::VIEW_CHANNEL,
			}]);
			state.permissions.clear_cache();
			assert!(matches!(
				state.select_guild(Id(1)),
				Some(Command::History {
					channel: Id(10),
					..
				})
			));
			state.select(Id(20));
			state.channels.retain(|c| c.id != Id(10));
			state.invalidate_navigation();
			assert!(matches!(
				state.select_guild(Id(1)),
				Some(Command::History {
					channel: Id(12),
					..
				})
			));
			assert!(state.voice.active.is_none());
			assert_eq!(
				state.selected,
				Some(Id(12)),
				"voice is only viewed, never joined"
			);
			state.select(Id(20));
			assert!(matches!(
				state.select_guild(Id(1)),
				Some(Command::History {
					channel: Id(12),
					..
				})
			));
			assert!(state.voice.active.is_none());
			assert_eq!(
				state.selected,
				Some(Id(12)),
				"remember a viewed voice channel too"
			);
			state.select(Id(20));
			state.permissions.guilds.remove(&Id(1));
			state.permissions.clear_cache();
			assert!(state.select_guild(Id(1)).is_none());
			assert_eq!(
				state.selected,
				Some(Id(20)),
				"no accessible channel leaves the conversation intact"
			);
			state.last_viewed_channels = (100..100 + MAX_VIEWED_SERVERS as u64)
				.map(|id| (Id(id), Id(id)))
				.collect();
			state.remember_channel(Id(20));
			assert_eq!(state.last_viewed_channels.len(), MAX_VIEWED_SERVERS);
			assert!(state.last_viewed_channels.capacity() * size_of::<(Id, Id)>() <= 16 * 1024);
			assert!(
				!state
					.last_viewed_channels
					.iter()
					.any(|(id, _)| *id == Id(100))
			);
			state.logout();
			assert!(state.last_viewed_channels.is_empty());
		}
		{
			let guild = |id| Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				id: Id(id),
				name: "Synthetic".into(),
				icon: None,
				emojis: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			};
			let mut state = State {
				guilds: vec![guild(1)],
				..State::default()
			};
			assert!(state.guild(Id(2)).is_none());
			{
				// A cached miss must not rebuild (and mutably borrow) the index.
				let _index = state.navigation_index.guilds.borrow();
				for _ in 0..3 {
					assert!(state.guild(Id(2)).is_none());
					assert_eq!(state.guild(Id(1)).unwrap().id, Id(1));
				}
			}
			apply(&mut state, Event::GuildJoined(guild(2)));
			assert_eq!(state.guild(Id(2)).unwrap().id, Id(2));
			assert_eq!(state.guild(Id(1)).unwrap().id, Id(1));
			state.guilds.swap(0, 1);
			assert_eq!(state.guild(Id(2)).unwrap().id, Id(2));
			state.guilds[0] = guild(3);
			state.invalidate_navigation();
			assert!(state.guild(Id(1)).is_none());
			assert_eq!(state.guild(Id(3)).unwrap().id, Id(3));
			state.guilds.retain(|guild| guild.id != Id(3));
			assert!(state.guild(Id(3)).is_none());
			assert_eq!(state.guild(Id(2)).unwrap().id, Id(2));
		}
		{
			let channel = Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: Some(Id(10)),
				parent_id: None,
				kind: 0,
				name: "Original".into(),
				position: 7,
				recipients: vec![],
				last_message: Some(Id(80)),
				icon: None,
				member_list_id: Some("known-list".into()),
				tags: None,
				message_count: None,
				owner: None,
			};
			let mut state = State {
				user: Some(message(1).author),
				channels: vec![channel.clone()],
				guilds: vec![Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: Id(10),
					name: "Synthetic".into(),
					icon: None,
					emojis: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
				}],
				selected: Some(Id(1)),
				auth: auth::AuthState::Authenticated,
				gateway_connected: true,
				freshness: Freshness::Fresh,
				..State::default()
			};
			grant_permissions(&mut state);
			let candidate = Channel {
				name: "Restored".into(),
				position: 0,
				last_message: None,
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				..channel.clone()
			};
			apply(&mut state, Event::ChannelRestored(candidate.clone()));
			assert!(
				state.channels[0] == channel,
				"A candidate cannot replace a known channel's absent fields"
			);
			apply(
				&mut state,
				Event::ChannelChanged(ChannelPatch {
					user_limit: Patch::Absent,
					bitrate: Patch::Absent,
					topic: Patch::Absent,
					slowmode: Patch::Absent,
					icon: model::Patch::Absent,
					id: Id(1),
					name: Patch::Value("Renamed".into()),
					last_message: Patch::Absent,
					parent_id: Patch::Absent,
					position: Patch::Absent,
					kind: Patch::Absent,
					message_count: Patch::Absent,
					tags: Patch::Absent,
					owner: Patch::Value(Id(4)),
				}),
			);
			assert_eq!(state.channels[0].name, "Renamed");
			assert_eq!(state.channels[0].owner, Some(Id(4)));
			assert_eq!(state.channels[0].last_message, Some(Id(80)));
			assert_eq!(
				state.channels[0].member_list_id.as_deref(),
				Some("known-list")
			);
			apply(
				&mut state,
				Event::ChannelChanged(ChannelPatch {
					user_limit: Patch::Absent,
					bitrate: Patch::Absent,
					topic: Patch::Absent,
					slowmode: Patch::Absent,
					icon: model::Patch::Absent,
					id: Id(1),
					name: Patch::Absent,
					last_message: Patch::Absent,
					parent_id: Patch::Absent,
					position: Patch::Absent,
					kind: Patch::Absent,
					message_count: Patch::Absent,
					tags: Patch::Absent,
					owner: Patch::Null,
				}),
			);
			assert_eq!(state.channels[0].owner, None);
			state.drafts.insert(Id(1), "Preserved draft".into());
			state.history(None);
			let old_request = state.request;
			apply(&mut state, Event::Unavailable(Id(1)));
			for invalid in [
				Channel {
					guild: None,
					..candidate.clone()
				},
				Channel {
					guild: Some(Id(99)),
					..candidate.clone()
				},
				Channel {
					guild: Some(Id(0)),
					..candidate.clone()
				},
				Channel {
					id: Id(0),
					..candidate.clone()
				},
				Channel {
					kind: 1,
					..candidate.clone()
				},
				Channel {
					kind: 10,
					..candidate.clone()
				},
				Channel {
					kind: 11,
					..candidate.clone()
				},
				Channel {
					kind: 12,
					..candidate.clone()
				},
				Channel {
					kind: 255,
					..candidate.clone()
				},
			] {
				apply(&mut state, Event::ChannelRestored(invalid));
				assert!(state.channels.is_empty());
			}
			apply(&mut state, Event::ChannelRestored(candidate.clone()));
			assert!(state.channels[0] == candidate);
			assert_eq!(state.freshness, Freshness::Unavailable);
			assert!(!state.history_pending);
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request: old_request,
					older: false,
					messages: vec![message(99)],
				},
			);
			assert!(state.timeline.is_empty());
			assert_eq!(state.drafts[&Id(1)], "Preserved draft");
			assert!(matches!(state.select(Id(1)), Some(Command::History { .. })));
			let request = state.request;
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: false,
					messages: vec![message(100)],
				},
			);
			assert_eq!(state.freshness, Freshness::Fresh);
			assert!(state.timeline.get(Id(100)).is_some());
		}
	}

	#[test]
	fn reaction_readback_coalesces_races_and_never_replays_uncertain_writes() {
		use reactions::{Command as R, Event as E};
		let channel = Id(1);
		let id = Id(10);
		let emoji = ReactionEmoji {
			id: None,
			name: Some("👍".into()),
		};
		let values = vec![Reaction {
			emoji: emoji.clone(),
			count: 3,
			me: true,
			me_burst: false,
		}];
		let mut state = State {
			selected: Some(channel),
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: channel,
				guild: None,
				parent_id: None,
				kind: 1,
				name: "Synthetic reaction conversation".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			gateway_connected: true,
			auth: auth::AuthState::Authenticated,
			freshness: Freshness::Fresh,
			..State::default()
		};
		state.timeline.insert(message(10), false, false).unwrap();
		let Command::Reactions(R::Set { request, add, .. }) =
			state.prepare_reaction(id, emoji.clone()).unwrap()
		else {
			panic!()
		};
		assert!(add);
		assert!(state.prepare_reaction(id, emoji.clone()).is_none());
		apply(
			&mut state,
			Event::Reactions(E::Written {
				channel,
				message: id,
				request,
				result: Err(auth::Failure::Ambiguous),
			}),
		);
		assert!(state.reactions.writing.is_none());
		let Command::Reactions(R::Read { request, .. }) = state.next_reaction_read().unwrap()
		else {
			panic!()
		};
		for _ in 0..100 {
			apply(
				&mut state,
				Event::Reactions(E::Changed {
					channel,
					message: id,
				}),
			);
		}
		assert!(state.next_reaction_read().is_none());
		apply(
			&mut state,
			Event::Reactions(E::Read {
				channel,
				message: id,
				request,
				result: Ok(values.clone()),
			}),
		);
		assert!(state.timeline.get(id).unwrap().reactions.is_none());
		let Command::Reactions(R::Read { request, .. }) = state.next_reaction_read().unwrap()
		else {
			panic!()
		};
		apply(
			&mut state,
			Event::Reactions(E::Read {
				channel,
				message: id,
				request,
				result: Ok(values.clone()),
			}),
		);
		assert_eq!(
			state.timeline.get(id).unwrap().reactions,
			Some(values.clone())
		);
		assert!(state.next_reaction_read().is_none());
		let command = state.prepare_reaction(id, emoji.clone()).unwrap();
		assert!(matches!(
			&command,
			Command::Reactions(R::Set { add: false, .. })
		));
		state.command_rejected(command);
		assert!(state.reactions.writing.is_none());
		assert_eq!(state.freshness, Freshness::Fresh);
		// Successful reaction removal/readback changes only reactions, not chat access.
		let original_content = state.timeline.get(id).unwrap().content.clone();
		let Command::Reactions(R::Set {
			request,
			add: false,
			..
		}) = state.prepare_reaction(id, emoji.clone()).unwrap()
		else {
			panic!()
		};
		apply(
			&mut state,
			Event::Reactions(E::Written {
				channel,
				message: id,
				request,
				result: Ok(()),
			}),
		);
		assert_eq!(state.timeline.get(id).unwrap().content, original_content);
		assert!(state.timeline.get(id).unwrap().reactions.is_none());
		assert!(
			state
				.reactions
				.display(state.timeline.get(id).unwrap())
				.is_some()
		);
		assert!(state.can_react(id, None, true));
		assert!(!state.can_react(id, Some(&emoji), true));
		assert!(state.prepare_reaction(id, emoji.clone()).is_none());
		let Command::Reactions(R::Read { request, .. }) = state.next_reaction_read().unwrap()
		else {
			panic!()
		};
		apply(
			&mut state,
			Event::Reactions(E::Read {
				channel,
				message: id,
				request,
				result: Ok(vec![]),
			}),
		);
		assert_eq!(state.timeline.get(id).unwrap().content, original_content);
		assert_eq!(state.timeline.get(id).unwrap().reactions, Some(vec![]));
		assert_eq!(state.freshness, Freshness::Fresh);
		assert!(state.next_reaction_read().is_none());
		// Reaction events during history loading cannot be overwritten by that page.
		let _ = state.history(None);
		apply(
			&mut state,
			Event::Reactions(E::Changed {
				channel,
				message: Id(11),
			}),
		);
		let history_request = state.request;
		apply(
			&mut state,
			Event::History {
				channel,
				request: history_request,
				older: false,
				messages: vec![message(11)],
			},
		);
		assert!(state.timeline.get(Id(11)).unwrap().reactions.is_none());
		let Command::Reactions(R::Read {
			message: id,
			request,
			..
		}) = state.next_reaction_read().unwrap()
		else {
			panic!()
		};
		// Deletion wins over an in-flight reaction response.
		apply(&mut state, Event::Delete { channel, id });
		apply(
			&mut state,
			Event::Reactions(E::Read {
				channel,
				message: id,
				request,
				result: Ok(values.clone()),
			}),
		);
		assert!(state.timeline.get(id).is_none());
		// Rate limits leave an explicit retry, never an automatic loop.
		state.timeline.insert(message(12), false, false).unwrap();
		state.refresh_reactions(Id(12));
		let Command::Reactions(R::Read {
			message: id,
			request,
			..
		}) = state.next_reaction_read().unwrap()
		else {
			panic!()
		};
		apply(
			&mut state,
			Event::Reactions(E::Read {
				channel,
				message: id,
				request,
				result: Err(auth::Failure::RateLimited),
			}),
		);
		assert!(state.next_reaction_read().is_none());
		state.refresh_reactions(id);
		let Command::Reactions(R::Read { request, .. }) = state.next_reaction_read().unwrap()
		else {
			panic!()
		};
		state.reactions.reset(); // navigation/disconnect cancels this request
		apply(
			&mut state,
			Event::Reactions(E::Read {
				channel,
				message: id,
				request,
				result: Ok(values),
			}),
		);
		assert!(state.timeline.get(id).unwrap().reactions.is_none());
		state.refresh_reactions(id);
		let Command::Reactions(R::Read { request, .. }) = state.next_reaction_read().unwrap()
		else {
			panic!()
		};
		apply(
			&mut state,
			Event::Reactions(E::Read {
				channel,
				message: id,
				request,
				result: Err(auth::Failure::Forbidden),
			}),
		);
		assert!(state.timeline.is_empty());
		assert_eq!(state.freshness, Freshness::Unavailable);
		state.logout();
		assert!(state.next_reaction_read().is_none());
	}

	#[test]
	fn guild_emoji_updates_replace_catalog_and_reject_stale_or_oversized_data() {
		{
			let emoji = CustomEmoji {
				id: Id(4),
				name: "wave".into(),
				animated: false,
				available: true,
				managed: false,
				roles: Some(vec![]),
			};
			let mut state = State {
				guilds: vec![Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: Id(2),
					name: "Synthetic".into(),
					icon: None,
					emojis: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
				}],
				..State::default()
			};
			let event = Event::GuildEmojis {
				guild: Id(2),
				emojis: vec![emoji.clone()],
			};
			assert!(event.bytes() >= size_of::<Event>() + custom_emoji_bytes(&vec![emoji.clone()]));
			apply(&mut state, event);
			assert_eq!(
				state.guilds[0].emojis.as_ref().unwrap()[0].markup(),
				"<:wave:4>"
			);
			state.apply(Envelope {
				generation: state.generation + 1,
				event: Event::GuildEmojis {
					guild: Id(2),
					emojis: vec![],
				},
			});
			assert_eq!(state.guilds[0].emojis.as_ref().unwrap().len(), 1);
			apply(
				&mut state,
				Event::GuildEmojis {
					guild: Id(2),
					emojis: vec![],
				},
			);
			assert!(state.guilds[0].emojis.as_ref().unwrap().is_empty());
			let mut huge = emoji.clone();
			huge.name = String::with_capacity(MAX_GUILD_EMOJI_BYTES);
			huge.name.push_str("wave");
			apply(
				&mut state,
				Event::GuildEmojis {
					guild: Id(2),
					emojis: vec![huge],
				},
			);
			assert!(state.guilds[0].emojis.is_none());
			apply(
				&mut state,
				Event::GuildEmojis {
					guild: Id(2),
					emojis: vec![emoji; MAX_GUILD_EMOJIS + 1],
				},
			);
			assert!(state.guilds[0].emojis.is_none());
			state.logout();
			assert!(state.guilds.is_empty());
		}
		{
			let emoji = CustomEmoji {
				id: Id(4),
				name: "wave".into(),
				animated: false,
				available: true,
				managed: false,
				roles: Some(vec![]),
			};
			let mut state = State::default();
			let mut guilds: Vec<_> = (1..=700)
				.map(|id| Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: Id(id),
					name: "Synthetic".into(),
					icon: None,
					emojis: Some(vec![emoji.clone()]),
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
				})
				.collect();
			for guild in &mut guilds {
				let name = &mut guild.emojis.as_mut().unwrap()[0].name;
				name.reserve(192 * 1024);
			}
			assert!(
				guilds
					.iter()
					.all(|g| valid_custom_emojis(g.emojis.as_ref().unwrap()))
			);
			apply(
				&mut state,
				Event::Ready {
					permissions: model::permissions::Snapshot::default(),
					user: User {
						username: None,
						primary_guild: None,
						cosmetics: None,
						id: Id(1),
						name: "Synthetic".into(),
						avatar: None,
						webhook: false,
						kind: Default::default(),
						discriminator: 0,
					},
					guilds,
					channels: vec![],
				},
			);
			assert!(state.guilds.is_empty());
			assert!(matches!(state.auth, auth::AuthState::Failed));
		}
	}

	#[test]
	fn guild_identity_patches_preserve_omitted_fields_and_change_icon_keys() {
		let mut state = State {
			guilds: vec![Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				emojis: None,
				id: Id(2),
				name: "Synthetic server".into(),
				icon: Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into()),
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			}],
			..State::default()
		};
		let key = state.guilds[0].icon_key();
		apply(
			&mut state,
			Event::GuildChanged(GuildPatch {
				banner: model::Patch::Absent,
				premium_tier: model::Patch::Absent,
				premium_subscription_count: model::Patch::Absent,
				premium_progress_bar_enabled: model::Patch::Absent,
				default_message_notifications: model::Patch::Absent,
				id: Id(2),
				name: Patch::Value("Renamed".into()),
				icon: Patch::Absent,
			}),
		);
		assert_eq!(state.guilds[0].name, "Renamed");
		assert_eq!(state.guilds[0].icon_key(), key);
		apply(
			&mut state,
			Event::GuildChanged(GuildPatch {
				banner: model::Patch::Absent,
				premium_tier: model::Patch::Absent,
				premium_subscription_count: model::Patch::Absent,
				premium_progress_bar_enabled: model::Patch::Absent,
				default_message_notifications: model::Patch::Absent,
				id: Id(2),
				name: Patch::Absent,
				icon: Patch::Value("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".into()),
			}),
		);
		assert_ne!(state.guilds[0].icon_key(), key);
		assert_eq!(state.guilds[0].name, "Renamed");
		apply(
			&mut state,
			Event::GuildChanged(GuildPatch {
				banner: model::Patch::Absent,
				premium_tier: model::Patch::Absent,
				premium_subscription_count: model::Patch::Absent,
				premium_progress_bar_enabled: model::Patch::Absent,
				default_message_notifications: model::Patch::Absent,
				id: Id(2),
				name: Patch::Absent,
				icon: Patch::Null,
			}),
		);
		assert!(state.guilds[0].icon_key().is_none());
		apply(
			&mut state,
			Event::GuildChanged(GuildPatch {
				banner: model::Patch::Absent,
				premium_tier: model::Patch::Absent,
				premium_subscription_count: model::Patch::Absent,
				premium_progress_bar_enabled: model::Patch::Absent,
				default_message_notifications: model::Patch::Absent,
				id: Id(2),
				name: Patch::Value("x".repeat(1024)),
				icon: Patch::Value("../../invalid".into()),
			}),
		);
		assert_eq!(state.guilds[0].name.len(), 128);
		assert!(state.guilds[0].icon.is_none());
		apply(
			&mut state,
			Event::GuildChanged(GuildPatch {
				banner: model::Patch::Absent,
				premium_tier: model::Patch::Absent,
				premium_subscription_count: model::Patch::Absent,
				premium_progress_bar_enabled: model::Patch::Absent,
				default_message_notifications: model::Patch::Absent,
				id: Id(3),
				name: Patch::Value("Unknown".into()),
				icon: Patch::Absent,
			}),
		);
		assert_eq!(state.guilds.len(), 1);
		state.apply(Envelope {
			generation: state.generation + 1,
			event: Event::GuildChanged(GuildPatch {
				banner: model::Patch::Absent,
				premium_tier: model::Patch::Absent,
				premium_subscription_count: model::Patch::Absent,
				premium_progress_bar_enabled: model::Patch::Absent,
				default_message_notifications: model::Patch::Absent,
				id: Id(2),
				name: Patch::Value("Late event".into()),
				icon: Patch::Absent,
			}),
		});
		assert_eq!(state.guilds[0].name.len(), 128);
	}

	#[test]
	fn channel_mutations_preserve_partial_metadata_and_remove_deleted_categories() {
		{
			let mut state = State {
				user: Some(message(1).author),
				guilds: vec![Guild {
					banner: None,
					default_message_notifications: None,
					stickers: None,
					id: Id(1),
					name: "Synthetic".into(),
					icon: None,
					emojis: None,
					premium_tier: None,
					premium_subscription_count: None,
					premium_progress_bar_enabled: None,
				}],
				..State::default()
			};
			let channel = Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				last_message: None,
				id: Id(2),
				guild: Some(Id(1)),
				parent_id: Some(Id(3)),
				position: 7,
				name: "Synthetic channel".into(),
				kind: 0,
				recipients: vec![],
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			};
			apply(&mut state, Event::ChannelCreated(channel.clone()));
			apply(&mut state, Event::ChannelCreated(channel));
			assert_eq!(state.channels.len(), 1);
			apply(
				&mut state,
				Event::ChannelChanged(ChannelPatch {
					user_limit: Patch::Absent,
					bitrate: Patch::Absent,
					topic: Patch::Absent,
					slowmode: Patch::Absent,
					icon: model::Patch::Absent,
					last_message: model::Patch::Absent,
					id: Id(2),
					name: Patch::Absent,
					parent_id: Patch::Null,
					position: Patch::Value(0),
					kind: Patch::Absent,
					message_count: Patch::Absent,
					tags: Patch::Absent,
					owner: Patch::Absent,
				}),
			);
			assert_eq!(state.channels[0].parent_id, None);
			assert_eq!(state.channels[0].position, 0);
			assert_eq!(state.channels[0].name, "Synthetic channel");
			assert_eq!(state.channels[0].kind, 0);
			grant_permissions(&mut state);
			assert!(state.select(Id(2)).is_some());
			apply(
				&mut state,
				Event::ChannelChanged(ChannelPatch {
					user_limit: Patch::Absent,
					bitrate: Patch::Absent,
					topic: Patch::Absent,
					slowmode: Patch::Absent,
					icon: model::Patch::Absent,
					last_message: model::Patch::Absent,
					id: Id(2),
					name: Patch::Absent,
					parent_id: Patch::Absent,
					position: Patch::Absent,
					kind: Patch::Value(4),
					message_count: Patch::Absent,
					tags: Patch::Absent,
					owner: Patch::Absent,
				}),
			);
			assert!(state.selected.is_none());
			assert!(!state.history_pending);
			assert!(state.select(Id(2)).is_none());
			apply(&mut state, Event::Unavailable(Id(2)));
			assert!(state.channels.is_empty());
			for id in 1..=MAX_NAV + 1 {
				apply(
					&mut state,
					Event::ChannelCreated(Channel {
						user_limit: None,
						bitrate: None,
						topic: None,
						slowmode: 0,
						last_message: None,
						id: Id(id as u64),
						guild: None,
						parent_id: None,
						position: 0,
						name: String::new(),
						kind: 4,
						recipients: vec![],
						icon: None,
						member_list_id: None,
						tags: None,
						message_count: None,
						owner: None,
					}),
				);
			}
			assert_eq!(state.channels.len() + state.guilds.len(), MAX_NAV);
			assert_eq!(state.status, auth::Failure::Capacity.label());
		}
		{
			let mut state = State {
				user: Some(message(1).author),
				gateway_connected: true,
				auth: auth::AuthState::Authenticated,
				selected: Some(Id(1)),
				channels: vec![Channel {
					user_limit: None,
					bitrate: None,
					topic: None,
					slowmode: 0,
					id: Id(1),
					guild: None,
					parent_id: None,
					kind: 1,
					position: 0,
					name: "Synthetic DM".into(),
					recipients: vec![],
					last_message: None,
					icon: None,
					member_list_id: None,
					tags: None,
					message_count: None,
					owner: None,
				}],
				..State::default()
			};
			state.drafts.insert(Id(1), "unsent draft".into());
			state.history(None);
			let request = state.request;
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: false,
					messages: (100..150).map(message).collect(),
				},
			);
			let positions = state.timeline.row_ids().collect::<Vec<_>>();
			state.reply = Some(Reply::to(Id(100)));
			apply(
				&mut state,
				Event::Delete {
					channel: Id(2),
					id: Id(100),
				},
			);
			assert_eq!(state.reply_target(), Some(Id(100)));
			assert!(state.timeline.get(Id(100)).is_some());
			apply(
				&mut state,
				Event::Delete {
					channel: Id(1),
					id: Id(100),
				},
			);
			assert_eq!(state.reply, None);
			state.reply = Some(Reply::to(Id(101)));
			let mut ids: Vec<_> = (101..150).map(Id).collect();
			ids.extend([Id(101), Id(999)]); // Duplicate and unknown IDs create no extra rows.
			apply(
				&mut state,
				Event::DeleteBulk {
					channel: Id(1),
					ids,
				},
			);
			assert_eq!(state.reply, None);
			assert_eq!(state.timeline.row_ids().collect::<Vec<_>>(), positions);
			assert!(state.timeline.is_empty());
			assert_eq!(state.timeline.bytes(), 0);
			assert!(state.timeline.get_display(Id(100)).is_none());
			assert!(state.can_load_older());
			assert!(!state.can_edit(Id(1), Id(100)));
			assert!(matches!(
				state.older_history(),
				Some(Command::History {
					before: Some(Id(100)),
					..
				})
			));
			let request = state.request;
			apply(
				&mut state,
				Event::SendResult {
					nonce: "synthetic-late".into(),
					result: Ok(message(100)),
				},
			);
			assert!(state.timeline.get(Id(100)).is_none());
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: true,
					messages: vec![message(99)],
				},
			);
			assert_eq!(state.timeline.len(), 1);
			assert_eq!(state.timeline.row_count(), 51);
			assert_eq!(state.timeline.row_ids().next(), Some(Id(99)));
			state.history(None);
			let request = state.request;
			apply(
				&mut state,
				Event::Delete {
					channel: Id(1),
					id: Id(99),
				},
			);
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: false,
					messages: vec![message(99), message(150)],
				},
			);
			assert_eq!(
				state.timeline.row_ids().collect::<Vec<_>>(),
				[Id(99), Id(150)]
			);
			assert!(state.timeline.get(Id(99)).is_none());
			assert!(state.timeline.get_display(Id(99)).is_none());
			assert!(state.timeline.get(Id(150)).is_some());
			state.history(None);
			let request = state.request;
			apply(&mut state, Event::Resync);
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: false,
					messages: vec![message(99)],
				},
			);
			assert_eq!(state.timeline.row_count(), 0);
			assert_eq!(state.drafts[&Id(1)], "unsent draft");
		}
	}

	fn apply(state: &mut State, event: Event) {
		state.apply(Envelope {
			generation: state.generation,
			event,
		});
	}
	pub(crate) fn message(id: u64) -> Message {
		Message {
			poll: None,
			sticker_items: Vec::new(),
			reactions: Some(vec![]),
			id: Id(id),
			channel: Id(1),
			author: User {
				username: None,
				primary_guild: None,
				cosmetics: None,
				id: Id(2),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
			},
			content: "Synthetic history".into(),
			edited: false,
			edited_at: None,
			revision: 0,
			nonce: None,
			reply_to: None,
			kind: 0,
			reply_deleted: false,
			interaction: None,
			forwarded: false,
			forward_origin: None,
			unsupported: false,
			components: vec![],
			application_id: None,
			flags: 0,
			ephemeral: false,
			extra_content: Default::default(),
			embeds: vec![],
			attachments: vec![],
			author_nick: None,
			author_roles: vec![],
			mention_roles: vec![],
			mention_everyone: false,
			suppress_notifications: false,
			mentions: Vec::new(),
			embeds_suppressed: false,
		}
	}
	#[test]
	fn members_reject_late_requests_and_permission_invalidations() {
		let user = message(1).author;
		let mut state = State {
			user: Some(user.clone()),
			gateway_connected: true,
			auth: auth::AuthState::Authenticated,
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				last_message: None,
				id: Id(1),
				guild: None,
				parent_id: None,
				position: 0,
				name: "DM".into(),
				kind: 1,
				recipients: vec![user.clone()],
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			..State::default()
		};
		state.select(Id(1));
		state.request_members();
		assert_eq!(state.members.as_ref().unwrap().slots.len(), 1);
		let previous = state.members.clone().unwrap();
		state.close_members();
		apply(&mut state, Event::Members(previous.clone()));
		assert!(state.members.is_none());
		state.request_members();
		apply(&mut state, Event::PermissionsChanged);
		apply(&mut state, Event::Members(previous));
		assert!(state.members.is_none());
		apply(&mut state, Event::Resumed);
		assert!(state.members.is_none());
		state.request_members();
		apply(
			&mut state,
			Event::RecipientAdded {
				channel: Id(1),
				user: User {
					username: None,
					primary_guild: None,
					cosmetics: None,
					id: Id(3),
					name: "Other".into(),
					avatar: None,
					webhook: false,
					kind: Default::default(),
					discriminator: 0,
				},
			},
		);
		assert_eq!(state.members.as_ref().unwrap().slots.len(), 2);
		apply(
			&mut state,
			Event::RecipientRemoved {
				channel: Id(1),
				user: Id(3),
			},
		);
		assert_eq!(state.members.as_ref().unwrap().slots.len(), 1);
		let user = state.members.as_ref().unwrap().slots[0]
			.as_ref()
			.and_then(|slot| match slot {
				MemberSlot::Person(member) => Some(member.user.clone()),
				MemberSlot::Group(_) => None,
			})
			.unwrap();
		let kept = MemberList {
			guild: Some(Id(10)),
			channel: Id(1),
			request: 7,
			start: 0,
			slots: vec![Some(MemberSlot::Person(Member {
				roles: vec![],
				user: user.clone(),
				nick: Some("Kept".into()),
				status: None,
				custom_status: None,
				activities: vec![],
				clients: model::ClientPlatforms::default(),
			}))],
			total: 250,
			lazy: true,
			freshness: Freshness::Fresh,
			groups: vec![],
			ranges: vec![[0, 99]],
		};
		state.members = Some(kept.clone());
		state.member_chunks.merge(&kept);
		let holes = MemberList {
			start: 100,
			slots: vec![None; 100],
			ranges: vec![[100, 199]],
			freshness: Freshness::Loading,
			..kept.clone()
		};
		apply(&mut state, Event::Members(holes));
		match state.member_slot(0) {
			Some(MemberSlot::Person(member)) => assert_eq!(member.nick.as_deref(), Some("Kept")),
			_ => panic!("loading snapshot keeps the scrolled-away chunk"),
		}
		assert_eq!(state.members.as_ref().unwrap().ranges, vec![[0, 99]]);
		let mut later_slots = vec![None; 100];
		later_slots[0] = Some(MemberSlot::Person(Member {
			roles: vec![],
			user: user.clone(),
			nick: Some("Later".into()),
			status: None,
			custom_status: None,
			activities: vec![],
			clients: model::ClientPlatforms::default(),
		}));
		apply(
			&mut state,
			Event::Members(MemberList {
				start: 100,
				slots: later_slots,
				ranges: vec![[100, 199]],
				freshness: Freshness::Fresh,
				..kept.clone()
			}),
		);
		match state.member_slot(100) {
			Some(MemberSlot::Person(member)) => assert_eq!(member.nick.as_deref(), Some("Later")),
			_ => panic!("a snapshot for a left range stays in the cache"),
		}
		assert_eq!(state.members.as_ref().unwrap().ranges, vec![[0, 99]]);
		apply(
			&mut state,
			Event::Members(MemberList {
				start: 0,
				slots: vec![None; 100],
				ranges: vec![[0, 99]],
				freshness: Freshness::Loading,
				..kept
			}),
		);
		match state.member_slot(0) {
			Some(MemberSlot::Person(member)) => assert_eq!(member.nick.as_deref(), Some("Kept")),
			_ => panic!("a loading snapshot for the open range keeps the cached row"),
		}
	}

	#[test]
	fn voice_navigation_survives_ready_but_revocation_ends_the_call_before_restoration() {
		let channel = Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(1),
			guild: Some(Id(10)),
			parent_id: None,
			kind: 2,
			name: "Synthetic voice".into(),
			position: 0,
			recipients: vec![],
			last_message: None,
			icon: None,
			member_list_id: None,
			tags: None,
			message_count: None,
			owner: None,
		};
		let guild = Guild {
			banner: None,
			default_message_notifications: None,
			stickers: None,
			id: Id(10),
			name: "Synthetic".into(),
			icon: None,
			emojis: None,
			premium_tier: None,
			premium_subscription_count: None,
			premium_progress_bar_enabled: None,
		};
		let user = message(1).author;
		let mut state = State {
			user: Some(user.clone()),
			channels: vec![channel.clone()],
			guilds: vec![guild.clone()],
			selected: Some(Id(1)),
			auth: auth::AuthState::Authenticated,
			gateway_connected: true,
			..State::default()
		};
		grant_permissions(&mut state);
		assert!(state.start_call(Id(1), false).is_some());
		let permissions = model::permissions::Snapshot {
			guilds: state.permissions.guilds.values().cloned().collect(),
			channels: state.permissions.channels.values().cloned().collect(),
		};
		apply(
			&mut state,
			Event::Ready {
				permissions,
				user,
				guilds: vec![guild],
				channels: vec![channel.clone()],
			},
		);
		assert_eq!(
			state.selected,
			Some(Id(1)),
			"A visible guild voice selection survives READY"
		);
		assert!(!state.history_pending);
		state.voice.roster.push(voice::RosterEntry {
			guild: Id(10),
			channel: Id(1),
			member: None,
			participant: voice::Participant {
				user: Id(2),
				muted: false,
				deafened: false,
				server_muted: false,
				server_deafened: false,
				video: false,
				streaming: false,
				suppressed: false,
				request_to_speak: false,
			},
		});
		apply(&mut state, Event::Unavailable(Id(1)));
		assert!(state.voice.active.is_none());
		assert!(state.voice.roster.is_empty());
		assert!(!state.can_call(Id(1)));
		assert!(matches!(state.history(None), Command::CancelSearch));
		apply(&mut state, Event::ChannelRestored(channel));
		assert!(
			state.voice.active.is_none(),
			"Restoring metadata never rejoins a call"
		);
		assert!(state.can_call(Id(1)));
		assert!(
			matches!(
				state.select(Id(1)),
				Some(Command::History { channel: Id(1), .. })
			),
			"Voice navigation requests its channel chat history"
		);
		assert_eq!(state.selected, Some(Id(1)));
		assert!(state.history_pending);
		assert!(state.start_call(Id(1), false).is_some());
	}

	#[test]
	fn ready_replacement_and_removed_reload_cannot_restore_unavailable_history() {
		{
			let channel = |kind| Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: None,
				parent_id: None,
				kind,
				name: "Synthetic".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			};
			let user = || User {
				username: None,
				primary_guild: None,
				cosmetics: None,
				id: Id(2),
				name: "Synthetic".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
			};
			for replacement in [None, Some(channel(4))] {
				let mut state = State {
					user: Some(user()),
					channels: vec![channel(1)],
					selected: Some(Id(1)),
					auth: auth::AuthState::Authenticated,
					gateway_connected: true,
					freshness: Freshness::Fresh,
					..State::default()
				};
				state.timeline.insert(message(80), true, false).unwrap();
				state.drafts.insert(Id(1), "Preserve this draft".into());
				state.reply = Some(Reply::to(Id(80)));
				assert!(matches!(state.history(None), Command::History { .. }));
				let request = state.request;
				apply(
					&mut state,
					Event::Ready {
						permissions: model::permissions::Snapshot::default(),
						user: user(),
						guilds: vec![],
						channels: replacement.into_iter().collect(),
					},
				);
				assert!(state.selected.is_none());
				assert!(state.timeline.is_empty());
				assert!(state.reply.is_none());
				assert_eq!(state.freshness, Freshness::Unavailable);
				assert!(!state.history_pending);
				assert_ne!(state.request, request);
				assert_eq!(state.drafts[&Id(1)], "Preserve this draft");
				assert!(
					matches!(state.history(None), Command::CancelSearch),
					"Reload cannot schedule HTTP or a cache load for an unavailable channel"
				);
				apply(
					&mut state,
					Event::History {
						channel: Id(1),
						request,
						older: false,
						messages: vec![message(99)],
					},
				);
				apply(&mut state, Event::Message(message(100)));
				assert!(state.timeline.is_empty());
				assert!(!state.history_pending);
				assert_eq!(state.freshness, Freshness::Unavailable);
			}

			let mut state = State {
				user: Some(user()),
				channels: vec![channel(1)],
				selected: Some(Id(1)),
				auth: auth::AuthState::Authenticated,
				gateway_connected: true,
				freshness: Freshness::Fresh,
				..State::default()
			};
			state.timeline.insert(message(80), true, false).unwrap();
			state.history(None);
			let old_request = state.request;
			apply(
				&mut state,
				Event::Ready {
					permissions: model::permissions::Snapshot::default(),
					user: user(),
					guilds: vec![],
					channels: vec![channel(1)],
				},
			);
			assert_eq!(state.selected, Some(Id(1)));
			assert_eq!(state.freshness, Freshness::Stale);
			assert!(!state.history_pending);
			assert_ne!(state.request, old_request);
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request: old_request,
					older: false,
					messages: vec![message(99)],
				},
			);
			assert!(state.timeline.get(Id(99)).is_none());
			assert_eq!(state.freshness, Freshness::Stale);
			let Command::History { request, .. } = state.history(None) else {
				panic!()
			};
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: false,
					messages: vec![message(100)],
				},
			);
			assert_eq!(state.freshness, Freshness::Fresh);
			assert!(state.timeline.get(Id(100)).is_some());
			apply(&mut state, Event::Unavailable(Id(1)));
			assert_eq!(
				state.selected,
				Some(Id(1)),
				"The existing unavailable state may retain its old selection"
			);
			assert!(matches!(state.history(None), Command::CancelSearch));
			assert!(!state.history_pending);
			assert!(state.timeline.is_empty());
			assert_eq!(state.freshness, Freshness::Unavailable);
			assert!(matches!(
				State::default().history(None),
				Command::CancelSearch
			));
		}
		{
			let mut state = State::default();
			apply(
				&mut state,
				Event::Ready {
					permissions: model::permissions::Snapshot::default(),
					user: User {
						username: None,
						primary_guild: None,
						cosmetics: None,
						id: Id(2),
						name: "Synthetic".into(),
						avatar: None,
						webhook: false,
						kind: Default::default(),
						discriminator: 0,
					},
					guilds: vec![],
					channels: vec![Channel {
						user_limit: None,
						bitrate: None,
						topic: None,
						slowmode: 0,
						last_message: None,
						id: Id(1),
						guild: None,
						parent_id: None,
						position: 0,
						name: "Synthetic".into(),
						kind: 1,
						recipients: vec![],
						icon: None,
						member_list_id: None,
						tags: None,
						message_count: None,
						owner: None,
					}],
				},
			);
			state.select(Id(1));
			let old_request = state.request;
			apply(&mut state, Event::Disconnected);
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request: old_request,
					older: false,
					messages: vec![message(99)],
				},
			);
			assert_eq!(state.freshness, Freshness::Stale);
			assert!(state.timeline.is_empty());
			assert!(!state.can_load_older());

			apply(&mut state, Event::Resumed);
			state.history(None);
			let request = state.request;
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: false,
					messages: (51..101).map(message).collect(),
				},
			);
			assert_eq!(state.freshness, Freshness::Fresh);
			assert!(state.can_load_older());
			assert!(matches!(
				state.older_history(),
				Some(Command::History {
					before: Some(Id(51)),
					..
				})
			));
			assert!(state.older_history().is_none()); // no duplicate concurrent page
			let request = state.request;
			apply(
				&mut state,
				Event::HistoryFailed {
					channel: Id(1),
					request: old_request,
					failure: auth::Failure::Forbidden,
				},
			);
			assert_eq!(state.freshness, Freshness::Loading);
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: true,
					messages: vec![message(50)],
				},
			);
			assert_eq!(state.timeline.len(), 51);
			assert!(!state.can_load_older()); // short final page
			apply(
				&mut state,
				Event::DeleteBulk {
					channel: Id(1),
					ids: vec![Id(50), Id(51)],
				},
			);
			assert_eq!(state.timeline.len(), 49);
			assert!(state.timeline.get(Id(50)).is_none());

			state.history(None);
			let request = state.request;
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: false,
					messages: vec![message(100)],
				},
			);
			assert_eq!(state.timeline.len(), 1); // old records absent from fresh page disappear
			state.history(Some(Id(100)));
			let request = state.request;
			apply(
				&mut state,
				Event::History {
					channel: Id(1),
					request,
					older: true,
					messages: vec![message(100)],
				},
			);
			assert_eq!(state.freshness, Freshness::Stale); // before boundary cannot repeat itself
			state.history(None);
			let request = state.request;
			apply(
				&mut state,
				Event::HistoryFailed {
					channel: Id(1),
					request,
					failure: auth::Failure::Forbidden,
				},
			);
			assert_eq!(state.freshness, Freshness::Unavailable);
			assert!(state.timeline.is_empty());
			apply(&mut state, Event::Message(message(200)));
			assert!(state.timeline.is_empty()); // queued live content cannot undo revocation
		}
	}
}
