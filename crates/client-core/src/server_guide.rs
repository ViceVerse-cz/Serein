//! Server Guide and the "Channels & Roles" questions of the servers opened this session.
//! One bounded request runs at a time. Discord's own client marks tasks complete as they are
//! done, so those writes follow the member's own navigation and messages; none is ever retried.
use crate::{Command, State, auth::Failure, onboarding::Action as OnboardingAction};
use model::{
	Id,
	onboarding::Onboarding,
	server_guide::{
		COMPLETED_HOME_ACTIONS, Guide, NEW_MEMBER_SECONDS, STARTED_HOME_ACTIONS, TaskKind,
	},
};

/// Servers whose guide or questions stay in memory.
pub const MAX_SERVERS: usize = 8;
/// Session-only attempts, independent of the evictable guide cache. Never retire an
/// attempted ID merely because a later guide omits it (it might reappear).
pub const MAX_ATTEMPTS_PER_GUILD: usize = model::server_guide::MAX_TASKS * 4;
const MAX_ATTEMPT_GUILDS: usize = 128;

pub enum Action {
	/// `started` says whether Discord holds progress to read; `full` adds the author and server
	/// card only the page itself shows.
	Load {
		started: bool,
		full: bool,
	},
	Prompts,
	/// Replaces every answer.
	Answer {
		prompts: Box<Onboarding>,
		chosen: Vec<Id>,
	},
	Complete(Id),
}
impl Action {
	pub fn write(&self) -> bool {
		matches!(self, Self::Answer { .. } | Self::Complete(_))
	}
	pub fn bytes(&self) -> usize {
		match self {
			Self::Answer { prompts, chosen } => {
				prompts.bytes() + chosen.capacity() * size_of::<Id>()
			}
			_ => 0,
		}
	}
}
pub enum Outcome {
	Guide(Box<Guide>),
	Prompts(Option<Box<Onboarding>>),
	Written,
}
impl Outcome {
	pub fn bytes(&self) -> usize {
		match self {
			Self::Guide(guide) => guide.bytes(),
			Self::Prompts(prompts) => prompts.as_ref().map_or(0, |p| p.bytes()),
			Self::Written => 0,
		}
	}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
	Guide,
	Customize,
	Browse,
	/// Everyone in the server, for people who manage it.
	Members,
}
/// Which of the community pages Discord lists above a server's channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pages {
	pub guide: bool,
	pub roles: bool,
}
#[derive(Clone, Debug, PartialEq, Eq)]
enum Job {
	Load { full: bool },
	Prompts,
	Answer(Vec<Id>),
	Confirm(Vec<Id>),
	Complete(Id),
}
pub struct Entry {
	guild: Id,
	joined_at: Option<i64>,
	pub guide: Option<Guide>,
	full: bool,
	pub guide_error: Option<&'static str>,
	/// `Some(None)` once Discord said the server asks nothing.
	pub prompts: Option<Option<Onboarding>>,
	/// Shown answers; `Onboarding::responses` keeps what Discord last confirmed.
	pub chosen: Vec<Id>,
	pub prompts_error: Option<&'static str>,
	confirm: Option<Vec<Id>>,
	pub saving: bool,
	/// Tasks done here whose completion Discord has not been told yet.
	finished: Vec<(Id, TaskKind)>,
	/// A fresh guide and membership are required before queued pre-outage work can resume.
	suspended: bool,
	/// Only IDs and schema fingerprint of an unsent draft, never stale render data.
	suspended_draft: Option<SuspendedDraft>,
	awaiting_ready_gate: bool,
}
struct SuspendedDraft {
	baseline: Vec<Id>,
	chosen: Vec<Id>,
	schema: [u64; 2],
}
/// A keyed process-local identity for the full bounded question schema, including
/// user-visible meaning and grants. Counts and "fresh" are observations, not intent.
fn prompt_schema(prompts: &Onboarding) -> [u64; 2] {
	use std::hash::{BuildHasher, Hash, Hasher, RandomState};
	static KEYS: std::sync::OnceLock<[RandomState; 2]> = std::sync::OnceLock::new();
	KEYS.get_or_init(|| [RandomState::new(), RandomState::new()])
		.each_ref()
		.map(|key| {
			let mut h = key.build_hasher();
			prompts.default_channels.hash(&mut h);
			prompts.prompts.len().hash(&mut h);
			for p in &prompts.prompts {
				(p.id, &p.title, p.single_select, p.required, p.joining).hash(&mut h);
				p.options.len().hash(&mut h);
				for o in &p.options {
					(o.id, &o.title, &o.description, &o.roles, &o.channels).hash(&mut h);
					o.emoji.as_ref().map(|e| (e.id, &e.name)).hash(&mut h);
				}
			}
			h.finish()
		})
}
impl Entry {
	fn new(guild: Id, joined_at: Option<i64>) -> Self {
		Self {
			guild,
			joined_at,
			guide: None,
			full: false,
			guide_error: None,
			prompts: None,
			chosen: Vec::new(),
			prompts_error: None,
			confirm: None,
			saving: false,
			finished: Vec::new(),
			suspended: false,
			suspended_draft: None,
			awaiting_ready_gate: false,
		}
	}
	pub fn has_suspended_draft(&self) -> bool {
		self.suspended_draft.is_some()
	}
	pub fn unsaved(&self) -> bool {
		self.suspended_draft.is_some()
			|| self
				.prompts
				.as_ref()
				.and_then(Option::as_ref)
				.is_some_and(|p| p.responses_known && !same(&p.responses, &self.chosen))
	}
}
fn same(a: &[Id], b: &[Id]) -> bool {
	a.len() == b.len() && a.iter().all(|id| b.contains(id))
}
#[derive(Default)]
struct AttemptHistory {
	joined_at: Option<i64>,
	tasks: Vec<Id>,
}

#[derive(Default)]
pub struct ServerGuide {
	/// Most recently used last.
	entries: Vec<Entry>,
	pending: Option<(Id, u64, Job)>,
	sequence: u64,
	reported: std::collections::BTreeMap<Id, AttemptHistory>,
}
impl ServerGuide {
	fn history_full(&self, guild: Id) -> bool {
		self.reported
			.get(&guild)
			.map_or(self.reported.len() >= MAX_ATTEMPT_GUILDS, |history| {
				history.tasks.len() >= MAX_ATTEMPTS_PER_GUILD
			})
	}
	fn record_attempt(&mut self, guild: Id, task: Id, joined_at: Option<i64>) -> bool {
		if self.history_full(guild) {
			return false;
		}
		let history = self.reported.entry(guild).or_default();
		if history.tasks.contains(&task) {
			return false;
		}
		history.joined_at = joined_at.or(history.joined_at);
		history.tasks.push(task);
		true
	}
	pub(crate) fn forget_membership(&mut self, guild: Id) {
		self.forget(guild);
		self.reported.remove(&guild);
	}
	/// Fresh gateway member metadata can prove that a guild ID now refers to a
	/// different membership. The timestamp travels with each bounded collection,
	/// since the attempt ledger can outlive an evicted or suspended entry.
	pub(crate) fn observe_membership(&mut self, guild: Id, joined_at: i64) {
		let entry = self.known(guild);
		let previous_entry_join = entry.as_ref().and_then(|entry| entry.joined_at);
		let previous_attempt_join = self
			.reported
			.get(&guild)
			.and_then(|history| history.joined_at);
		if [previous_entry_join, previous_attempt_join]
			.into_iter()
			.flatten()
			.any(|previous| previous != joined_at)
		{
			self.forget_membership(guild);
			return;
		}
		if let Some(entry) = self.known(guild) {
			entry.joined_at = Some(joined_at);
		}
		if let Some(history) = self.reported.get_mut(&guild) {
			history.joined_at = Some(joined_at);
		}
	}
	pub(crate) fn disable_guide_tasks(&mut self, guild: Id) {
		if let Some(entry) = self.known(guild) {
			entry.finished.clear();
		}
	}
	fn evictable(&self, entry: &Entry) -> bool {
		!entry.unsaved()
			&& !entry.saving
			&& entry.confirm.is_none()
			&& entry.finished.is_empty()
			&& !self.pending.as_ref().is_some_and(|p| p.0 == entry.guild)
	}
	fn blocked(&self, guild: Id) -> bool {
		self.entries.len() >= MAX_SERVERS
			&& !self
				.entries
				.iter()
				.any(|e| e.guild == guild || self.evictable(e))
	}
	fn entry(&mut self, guild: Id, joined_at: Option<i64>) -> Option<&mut Entry> {
		let entry = match self.entries.iter().position(|e| e.guild == guild) {
			Some(at) => self.entries.remove(at),
			None => {
				if self.entries.len() >= MAX_SERVERS {
					let at = self
						.entries
						.iter()
						.position(|entry| self.evictable(entry))?;
					self.entries.remove(at);
				}
				Entry::new(guild, joined_at)
			}
		};
		self.entries.push(entry);
		self.entries.last_mut()
	}
	fn known(&mut self, guild: Id) -> Option<&mut Entry> {
		self.entries.iter_mut().find(|e| e.guild == guild)
	}
	/// A lost connection: reads simply run again, a write's outcome stays unknown.
	pub(crate) fn cancel(&mut self) {
		for entry in &mut self.entries {
			if entry.confirm.take().is_some() {
				entry.prompts = None;
				entry.chosen.clear();
				entry.saving = false;
				entry.prompts_error = Some(Failure::Ambiguous.label());
			}
		}
		let Some((guild, _, job)) = self.pending.take() else {
			return;
		};
		if matches!(job, Job::Answer(_) | Job::Confirm(_))
			&& let Some(entry) = self.known(guild)
		{
			entry.prompts = None;
			entry.chosen.clear();
			entry.prompts_error = Some(Failure::Ambiguous.label());
			entry.confirm = None;
			entry.saving = false;
		}
	}
	pub(crate) fn forget(&mut self, guild: Id) {
		self.entries.retain(|e| e.guild != guild);
		if self.pending.as_ref().is_some_and(|p| p.0 == guild) {
			self.pending = None;
		}
	}
	pub(crate) fn suspend(&mut self, guild: Id) {
		let ambiguous = self.pending.as_ref().is_some_and(|(id, _, job)| {
			*id == guild && matches!(job, Job::Answer(_) | Job::Confirm(_))
		});
		if self.pending.as_ref().is_some_and(|p| p.0 == guild) {
			self.pending = None;
		}
		if let Some(entry) = self.known(guild) {
			let ambiguous = ambiguous
				|| entry.saving
				|| entry.confirm.is_some()
				|| (entry.suspended_draft.is_none()
					&& entry.prompts_error == Some(Failure::Ambiguous.label()));
			let draft = if ambiguous {
				None
			} else if entry.suspended_draft.is_some() {
				entry.suspended_draft.take()
			} else if entry.unsaved() {
				entry
					.prompts
					.as_ref()
					.and_then(Option::as_ref)
					.map(|p| SuspendedDraft {
						baseline: p.responses.clone(),
						chosen: std::mem::take(&mut entry.chosen),
						schema: prompt_schema(p),
					})
			} else {
				None
			};
			let finished = std::mem::take(&mut entry.finished);
			*entry = Entry::new(guild, entry.joined_at);
			entry.finished = finished;
			entry.suspended_draft = draft;
			if ambiguous {
				entry.prompts_error = Some(Failure::Ambiguous.label());
			}
			entry.suspended = true;
		}
	}
	pub(crate) fn forget_member_questions(&mut self, guild: Id) {
		if self.pending.as_ref().is_some_and(|(id, _, job)| {
			*id == guild && matches!(job, Job::Prompts | Job::Answer(_) | Job::Confirm(_))
		}) {
			self.pending = None;
		}
		if let Some(entry) = self.known(guild) {
			entry.prompts = None;
			entry.chosen.clear();
			entry.suspended_draft = None;
			entry.prompts_error = None;
			entry.confirm = None;
			entry.saving = false;
		}
	}
	/// A new, verified READY for the same account: retain only unsent answer
	/// evidence and ambiguous notices for guilds still in the accepted navigation.
	/// Clear old guide work/metadata and invalidate every pending request.
	pub(crate) fn reconnect(&mut self, guilds: &[model::Guild]) {
		let exists = |id| guilds.iter().any(|g| g.id == id);
		let mut retained = Vec::new();
		let ids: Vec<_> = self
			.entries
			.iter()
			.map(|e| e.guild)
			.filter(|id| exists(*id))
			.collect();
		for guild in ids {
			self.suspend(guild);
			if let Some(at) = self.entries.iter().position(|e| e.guild == guild) {
				let mut entry = self.entries.remove(at);
				entry.finished.clear();
				entry.awaiting_ready_gate = true;
				if entry.suspended_draft.is_some()
					|| entry.prompts_error == Some(Failure::Ambiguous.label())
				{
					retained.push(entry);
				}
			}
		}
		self.entries = retained;
		self.reported.retain(|guild, _| exists(*guild));
		self.pending = None;
		self.sequence = self.sequence.wrapping_add(1);
	}
	pub(crate) fn reconcile_ready_gates(
		&mut self,
		gates: &std::collections::BTreeMap<Id, crate::onboarding::Gate>,
	) {
		self.entries.retain_mut(|entry| {
			if !entry.awaiting_ready_gate {
				return true;
			}
			entry.awaiting_ready_gate = false;
			gates.get(&entry.guild).is_some_and(|g| {
				g.features.community && (g.features.onboarding || g.features.prompts)
			})
		});
	}
	pub(crate) fn reset(&mut self) {
		*self = Self {
			sequence: self.sequence.wrapping_add(1),
			..Self::default()
		};
	}
}

impl State {
	pub fn demo_onboarding_responses(&self, guild: Id, request: u64) -> Option<&[Id]> {
		if !self.demo {
			return None;
		}
		match self.server_guide.pending.as_ref()? {
			(id, seq, Job::Confirm(chosen)) if *id == guild && *seq == request => Some(chosen),
			_ => None,
		}
	}
	/// The cache is full of drafts or in-flight work; preserve them rather than silently evicting.
	pub fn guide_completion_history_full(&self, guild: Id) -> bool {
		self.server_guide.history_full(guild)
	}
	pub fn server_guide_cache_blocked(&self, guild: Id) -> bool {
		self.server_guide.blocked(guild)
	}
	pub fn server_guide(&self, guild: Id) -> Option<&Entry> {
		self.server_guide.entries.iter().find(|e| e.guild == guild)
	}
	pub fn server_pages(&self, guild: Id) -> Pages {
		let Some(gate) = self.onboarding.gates.get(&guild) else {
			return Pages::default();
		};
		let features = gate.features;
		if !features.community {
			return Pages::default();
		}
		Pages {
			guide: (features.onboarding && features.guide)
				|| self
					.onboarding
					.resources
					.iter()
					.any(|id| self.channel(*id).is_some_and(|c| c.guild == Some(guild))),
			roles: features.onboarding
				|| features.prompts
				|| self.channel_list_opt_in(guild) == Some(true),
		}
	}
	/// Discord shows the welcome message and tasks for a week, or until the tasks are done.
	pub fn new_member(&self, guild: Id) -> bool {
		self.onboarding
			.gates
			.get(&guild)
			.and_then(|gate| gate.member)
			.is_some_and(|member| {
				member.flags & COMPLETED_HOME_ACTIONS == 0
					&& member.joined_at.is_some_and(|joined| {
						Self::permission_time().saturating_sub(joined) < NEW_MEMBER_SECONDS
					})
			})
	}
	/// "Get started": finished tasks and how many there are, while something is left to do.
	pub fn guide_progress(&self, guild: Id) -> Option<(usize, usize)> {
		if !self.server_pages(guild).guide || !self.new_member(guild) {
			return None;
		}
		let (done, all) = self.server_guide(guild)?.guide.as_ref()?.progress();
		(done < all).then_some((done, all))
	}
	pub fn member_questions_allowed(&self, guild: Id) -> bool {
		self.guild(guild).is_some()
			&& self.onboarding.gates.get(&guild).is_some_and(|g| {
				g.features.community && (g.features.onboarding || g.features.prompts)
			})
	}
	pub fn onboarding_member_roles(&self, guild: Id) -> Option<&[Id]> {
		self.own_roles_in_guild(guild, self.user.as_ref()?.id)
	}
	pub fn onboarding_default_channel(&self, guild: Id, channel: Id) -> bool {
		self.member_questions_allowed(guild)
			&& self
				.channel(channel)
				.is_some_and(|c| c.guild == Some(guild))
			&& self.can_view(channel)
			&& self
				.server_guide(guild)
				.and_then(|e| e.prompts.as_ref())
				.and_then(Option::as_ref)
				.is_some_and(|p| p.default_channels.contains(&channel))
	}
	pub fn can_save_answers(&self, guild: Id) -> bool {
		self.online()
			&& self.member_questions_allowed(guild)
			&& self.server_guide.pending.is_none()
			&& self.server_guide(guild).is_some_and(|entry| {
				!entry.saving
					&& entry.suspended_draft.is_none()
					&& entry.unsaved()
					&& entry
						.prompts
						.as_ref()
						.and_then(Option::as_ref)
						.is_some_and(|p| p.responses_known && p.complete(&entry.chosen))
			})
	}
	pub fn discard_answers(&mut self, guild: Id) {
		if let Some(entry) = self.server_guide.known(guild)
			&& !entry.saving
			&& entry.suspended_draft.take().is_some()
		{
			return;
		}
		if !self.member_questions_allowed(guild) {
			return;
		}
		if let Some(entry) = self.server_guide.known(guild)
			&& !entry.saving
			&& let Some(Some(prompts)) = &entry.prompts
		{
			entry.chosen.clone_from(&prompts.responses);
			entry.prompts_error = None;
		}
	}
	pub fn save_answers(&mut self, guild: Id) -> Option<Command> {
		if !self.can_save_answers(guild) {
			return None;
		}
		let entry = self.server_guide.known(guild)?;
		let prompts = entry.prompts.as_ref()?.as_ref()?.clone();
		let chosen = entry.chosen.clone();
		entry.saving = true;
		entry.prompts_error = None;
		self.server_guide.sequence = self.server_guide.sequence.wrapping_add(1);
		let request = self.server_guide.sequence;
		self.server_guide.pending = Some((guild, request, Job::Answer(chosen.clone())));
		Some(Command::Onboarding {
			guild,
			request,
			action: OnboardingAction::Guide(Action::Answer {
				prompts: Box::new(prompts),
				chosen,
			}),
		})
	}
	/// Picks or clears one local draft answer without sending a write.
	pub fn choose_answer(&mut self, guild: Id, prompt: Id, option: Id) {
		if !self.member_questions_allowed(guild) {
			return;
		}
		let Some(entry) = self.server_guide.known(guild) else {
			return;
		};
		let Some(Some(onboarding)) = &entry.prompts else {
			return;
		};
		if entry.saving || !onboarding.responses_known {
			return;
		}
		let Some(prompt) = onboarding.prompts.iter().find(|p| p.id == prompt) else {
			return;
		};
		if onboarding.toggle(prompt.id, option, &mut entry.chosen) {
			entry.prompts_error = None;
		}
	}
	pub fn retry_server_guide(&mut self, guild: Id) {
		if let Some(entry) = self.server_guide.known(guild) {
			if entry
				.prompts
				.as_ref()
				.and_then(Option::as_ref)
				.is_some_and(|p| !p.responses_known)
			{
				entry.prompts = None;
			}
			entry.guide_error = None;
			entry.prompts_error = None;
		}
	}
	pub fn guide_command_allowed(&self, guild: Id, request: u64) -> bool {
		self.server_guide
			.pending
			.as_ref()
			.is_some_and(|(id, sequence, job)| {
				*id == guild
					&& *sequence == request
					&& self.guild(guild).is_some()
					&& (!matches!(job, Job::Prompts | Job::Answer(_) | Job::Confirm(_))
						|| self.member_questions_allowed(guild))
					&& (!matches!(job, Job::Complete(_)) || self.guide_tasks_enabled(guild))
					&& self.recovered_guide_job_allowed(guild, job)
			})
	}
	/// Recheck a recovered command at the desktop dispatch and response boundary,
	/// not just when it was polled. A gateway update may revoke access in between.
	fn recovered_guide_job_allowed(&self, guild: Id, job: &Job) -> bool {
		let Some(entry) = self.server_guide(guild).filter(|entry| entry.suspended) else {
			return true;
		};
		match job {
			Job::Load { full } => {
				self.server_pages(guild).guide
					&& (*full || self.new_member(guild))
					&& (self.demo || self.permissions.guilds.contains_key(&guild))
			}
			Job::Complete(task) => {
				self.guide_tasks_enabled(guild)
					&& self.server_pages(guild).guide
					&& self.new_member(guild)
					&& (self.demo
						|| (self.channel(*task).is_some_and(|c| c.guild == Some(guild))
							&& self.can_view(*task)))
					&& entry.guide.as_ref().is_some_and(|guide| {
						!guide.done(*task) && guide.tasks.iter().any(|t| t.channel == *task)
					})
			}
			_ => true,
		}
	}
	fn guide_tasks_enabled(&self, guild: Id) -> bool {
		self.onboarding
			.gates
			.get(&guild)
			.is_some_and(|g| g.features.community && g.features.onboarding && g.features.guide)
	}
	/// A message of ours reached Discord: a task may ask for exactly that.
	pub(crate) fn guide_message_sent(&mut self, channel: Id) {
		let Some(sent) = self.channel(channel) else {
			return;
		};
		let (Some(guild), parent) = (sent.guild, sent.parent_id) else {
			return;
		};
		self.finish_task(guild, TaskKind::Chat, |id| {
			id == channel || parent == Some(id)
		});
	}
	fn finish_task(&mut self, guild: Id, kind: TaskKind, here: impl Fn(Id) -> bool) {
		if !self.new_member(guild)
			|| self.server_guide.history_full(guild)
			|| !self.guide_tasks_enabled(guild)
		{
			return;
		}
		let reported = self
			.server_guide
			.reported
			.get(&guild)
			.map_or(&[][..], |history| history.tasks.as_slice());
		let Some(entry) = self
			.server_guide
			.entries
			.iter_mut()
			.find(|e| e.guild == guild)
		else {
			return;
		};
		let Some(guide) = &entry.guide else {
			return;
		};
		for task in &guide.tasks {
			if task.kind == kind
				&& here(task.channel)
				&& !guide.done(task.channel)
				&& !reported.contains(&task.channel)
				&& !entry.finished.iter().any(|(id, _)| *id == task.channel)
				&& entry.finished.len() < model::server_guide::MAX_TASKS
			{
				entry.finished.push((task.channel, kind));
			}
		}
	}
	/// Recover only queued (never dispatched) completions after a fresh guide and access
	/// have been admitted. No stale prompt, form, or ambiguous write is carried over.
	fn recover_guide_task(&mut self) -> Option<(Id, Job, Action)> {
		for at in 0..self.server_guide.entries.len() {
			let entry = &self.server_guide.entries[at];
			if !entry.suspended {
				continue;
			}
			let guild = entry.guild;
			if self.server_guide.history_full(guild) {
				self.server_guide.entries[at].finished.clear();
				continue;
			}
			let Some(gate) = self.onboarding.gates.get(&guild) else {
				continue;
			};
			let Some(member) = gate.member else {
				continue;
			};
			if member.flags & COMPLETED_HOME_ACTIONS != 0
				|| member.joined_at.is_some_and(|joined| {
					Self::permission_time().saturating_sub(joined) >= NEW_MEMBER_SECONDS
				}) {
				self.server_guide.entries[at].finished.clear();
				continue;
			}
			if !(self.guild(guild).is_some()
				&& self.server_pages(guild).guide
				&& self.new_member(guild)
				&& (self.demo || self.permissions.guilds.contains_key(&guild)))
			{
				continue;
			}
			if entry.guide.is_none() && !entry.finished.is_empty() && entry.guide_error.is_none() {
				return Some((
					guild,
					Job::Load { full: false },
					Action::Load {
						started: member.flags & (STARTED_HOME_ACTIONS | COMPLETED_HOME_ACTIONS)
							!= 0,
						full: false,
					},
				));
			}
			if entry.guide.is_none() {
				continue;
			}
			// Process from the end, like ordinary tasks. Unknown access stays queued;
			// a removed/changed/completed task or proven denial is discarded.
			for task_at in (0..entry.finished.len()).rev() {
				let (id, kind) = self.server_guide.entries[at].finished[task_at];
				let guide = self.server_guide.entries[at].guide.as_ref().unwrap();
				if !guide
					.tasks
					.iter()
					.any(|t| t.channel == id && t.kind == kind)
					|| guide.done(id)
				{
					self.server_guide.entries[at].finished.remove(task_at);
					continue;
				}
				let access = if self.demo {
					Some(true)
				} else if self.channel(id).is_some_and(|c| c.guild != Some(guild)) {
					Some(false)
				} else {
					self.permission(id, model::permissions::VIEW_CHANNEL)
				};
				match access {
					Some(true) => {
						self.server_guide.entries[at].finished.remove(task_at);
						let joined_at = self.server_guide.entries[at].joined_at;
						if self.server_guide.record_attempt(guild, id, joined_at) {
							return Some((guild, Job::Complete(id), Action::Complete(id)));
						}
					}
					Some(false) => {
						self.server_guide.entries[at].finished.remove(task_at);
					}
					None => {}
				}
			}
			if self.server_guide.entries[at].finished.is_empty() {
				self.server_guide.entries[at].suspended = false;
			}
		}
		None
	}
	/// Issues the next request the visible server needs, if any.
	pub fn poll_server_guide(&mut self, guild: Option<Id>, page: Option<Page>) -> Option<Command> {
		if let (Some(guild), Some(open)) = (guild, self.selected) {
			self.finish_task(guild, TaskKind::View, |id| id == open);
		}
		if self.server_guide.pending.is_some() || !self.online() {
			return None;
		}
		// Read back an explicit write before considering any later task.
		let write = self
			.server_guide
			.entries
			.iter_mut()
			.find_map(|entry| {
				entry
					.confirm
					.take()
					.map(|chosen| (entry.guild, Job::Confirm(chosen), Action::Prompts))
			})
			.or_else(|| self.recover_guide_task())
			.or_else(|| {
				for at in 0..self.server_guide.entries.len() {
					let guild = self.server_guide.entries[at].guild;
					if self.server_guide.history_full(guild) {
						self.server_guide.entries[at].finished.clear();
						continue;
					}
					if self.server_guide.entries[at].suspended {
						continue;
					}
					// READY replaces the onboarding gate map, including guilds omitted
					// from the snapshot. Never consume an attempt for obsolete work.
					if !self.guide_tasks_enabled(guild) {
						self.server_guide.entries[at].finished.clear();
						continue;
					}
					while let Some((task, _)) = self.server_guide.entries[at].finished.pop() {
						let joined_at = self.server_guide.entries[at].joined_at;
						if self.server_guide.record_attempt(guild, task, joined_at) {
							return Some((guild, Job::Complete(task), Action::Complete(task)));
						}
					}
				}
				None
			});
		let (guild, job, action) = match write {
			Some(write) => write,
			None => {
				let guild = guild.filter(|id| self.guild(*id).is_some())?;
				let full = page == Some(Page::Guide);
				let suspended = self.server_guide(guild).is_some_and(|e| e.suspended);
				if suspended && !self.demo && !self.permissions.guilds.contains_key(&guild) {
					return None;
				}

				let wanted = (full && (!suspended || self.server_pages(guild).guide))
					|| (self.server_pages(guild).guide && self.new_member(guild));
				let member = self
					.onboarding
					.gates
					.get(&guild)
					.and_then(|gate| gate.member);
				let started = member.is_none_or(|member| {
					member.flags & (STARTED_HOME_ACTIONS | COMPLETED_HOME_ACTIONS) != 0
				});
				let questions = matches!(page, Some(Page::Customize | Page::Browse))
					&& self.member_questions_allowed(guild);
				if !wanted && !questions {
					return None;
				}
				let entry = self
					.server_guide
					.entry(guild, member.and_then(|member| member.joined_at))?;
				if questions && entry.prompts.is_none() && entry.prompts_error.is_none() {
					(guild, Job::Prompts, Action::Prompts)
				} else if wanted
					&& entry.guide_error.is_none()
					&& (entry.guide.is_none() || (full && !entry.full))
				{
					(guild, Job::Load { full }, Action::Load { started, full })
				} else {
					return None;
				}
			}
		};
		self.server_guide.sequence = self.server_guide.sequence.wrapping_add(1);
		let request = self.server_guide.sequence;
		self.server_guide.pending = Some((guild, request, job));
		Some(Command::Onboarding {
			guild,
			request,
			action: OnboardingAction::Guide(action),
		})
	}
	pub(crate) fn apply_server_guide(
		&mut self,
		guild: Id,
		request: u64,
		result: Result<Outcome, Failure>,
	) {
		if !self
			.server_guide
			.pending
			.as_ref()
			.is_some_and(|(id, seq, _)| *id == guild && *seq == request)
		{
			return;
		}
		if let Err(failure) = &result
			&& failure.ends_session()
		{
			self.fail(*failure);
			return;
		}
		if !self.guide_command_allowed(guild, request) {
			let obsolete_completion = self
				.server_guide
				.pending
				.as_ref()
				.is_some_and(|(_, _, job)| matches!(job, Job::Complete(_)))
				&& !self.guide_tasks_enabled(guild);
			if obsolete_completion && self.member_questions_allowed(guild) {
				// A guide-only feature change does not invalidate independently eligible
				// member questions. Keep their unsent draft and the attempted-ID ledger.
				self.server_guide.pending = None;
				if let Some(entry) = self.server_guide.known(guild) {
					entry.guide = None;
					entry.full = false;
					entry.guide_error = None;
					entry.finished.clear();
				}
			} else if self.guild(guild).is_some()
				&& self.server_guide(guild).is_some_and(|e| e.suspended)
			{
				// The completion has already been recorded as attempted. Do not replay it;
				// remaining unsent evidence needs another fresh guide before resuming.
				self.server_guide.suspend(guild);
			} else {
				self.server_guide.forget(guild);
			}
			return;
		}
		let Some((_, _, job)) = self.server_guide.pending.take() else {
			return;
		};
		let Some(entry) = self.server_guide.known(guild) else {
			return;
		};
		const INVALID: &str = "Server guide response was invalid";
		match (job, result) {
			(Job::Load { full }, Ok(Outcome::Guide(guide))) if guide.valid() => {
				let mut guide = *guide;
				// Tasks finished while this read ran.
				if let Some(old) = entry.guide.take() {
					for id in old.completed {
						if !guide.done(id) && guide.tasks.iter().any(|t| t.channel == id) {
							guide.completed.push(id);
						}
					}
				}
				entry.guide = Some(guide);
				entry.full = full;
			}
			(Job::Load { .. }, result) => {
				entry.guide_error = Some(result.err().map_or(INVALID, |f| f.label()));
			}
			(Job::Prompts, Ok(Outcome::Prompts(prompts)))
				if prompts.as_ref().is_none_or(|p| p.valid()) =>
			{
				entry.chosen = prompts
					.as_ref()
					.map_or_else(Vec::new, |p| p.responses.clone());
				if let Some(draft) = entry.suspended_draft.take() {
					match prompts.as_deref() {
						Some(p) if !p.responses_known => {
							entry.suspended_draft = Some(draft);
						}
						Some(p)
							if same(&p.responses, &draft.baseline)
								&& p.valid_draft(&draft.chosen)
								&& prompt_schema(p) == draft.schema =>
						{
							entry.chosen = draft.chosen;
						}
						_ => entry.prompts_error = Some(Failure::Ambiguous.label()),
					}
				}
				entry.prompts = Some(prompts.map(|p| *p));
				if entry
					.prompts
					.as_ref()
					.and_then(Option::as_ref)
					.is_some_and(|p| !p.responses_known)
				{
					entry.prompts_error = Some(Failure::Ambiguous.label());
				}
			}
			(Job::Prompts, result) => {
				entry.prompts_error = Some(result.err().map_or(INVALID, |f| f.label()));
			}
			(Job::Answer(sent), Ok(Outcome::Written)) => {
				entry.confirm = Some(sent);
			}
			(Job::Answer(_), Err(failure @ (Failure::Forbidden | Failure::RateLimited))) => {
				entry.saving = false;
				entry.prompts_error = Some(failure.label());
			}
			(Job::Confirm(sent), Ok(Outcome::Prompts(Some(prompts))))
				if prompts.valid() && prompts.responses_known =>
			{
				entry.saving = false;
				entry.prompts_error =
					(!same(&sent, &prompts.responses)).then_some(Failure::Ambiguous.label());
				entry.chosen.clone_from(&prompts.responses);
				entry.prompts = Some(Some(*prompts));
			}
			(Job::Answer(_) | Job::Confirm(_), _) => {
				entry.saving = false;
				entry.prompts_error = Some(Failure::Ambiguous.label());
				entry.prompts = None;
				entry.chosen.clear();
			}
			(Job::Complete(task), result) => {
				if result.is_ok()
					&& let Some(guide) = &mut entry.guide
					&& !guide.done(task)
				{
					guide.completed.push(task);
				}
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::onboarding::Event;
	use model::{
		onboarding::{Features, GuildGate, MemberGate, Prompt, PromptOption},
		server_guide::Task,
	};

	fn state() -> State {
		let mut state = State {
			demo: true,
			guilds: vec![model::Guild {
				banner: None,
				default_message_notifications: None,
				stickers: None,
				emojis: None,
				id: Id(100),
				name: "Synthetic".into(),
				icon: None,
				premium_tier: None,
				premium_subscription_count: None,
				premium_progress_bar_enabled: None,
			}],
			..State::default()
		};
		state.invalidate_navigation();
		state
			.apply_onboarding(Event::Gates {
				snapshot: false,
				gates: vec![GuildGate {
					guild: Id(100),
					features: Some(Features {
						community: true,
						onboarding: true,
						guide: true,
						..Default::default()
					}),
					level: None,
					member: Some(MemberGate {
						pending: false,
						flags: 0,
						joined_at: Some(State::permission_time() - 60),
					}),
					look: None,
				}],
			})
			.unwrap();
		state
	}
	fn poll(state: &mut State, page: Option<Page>) -> Option<(u64, Action)> {
		match state.poll_server_guide(Some(Id(100)), page)? {
			Command::Onboarding {
				request,
				action: OnboardingAction::Guide(action),
				..
			} => Some((request, action)),
			_ => panic!("unexpected command"),
		}
	}

	#[test]
	fn viewing_a_task_channel_reports_it_once_and_a_failure_is_not_retried() {
		let mut state = state();
		let (request, Action::Load { full: false, .. }) = poll(&mut state, None).unwrap() else {
			panic!("a new member's progress loads by itself");
		};
		let guide = Guide {
			tasks: [1, 2]
				.map(|id| Task {
					channel: Id(id),
					kind: TaskKind::View,
					title: "Look".into(),
					emoji: None,
					icon: None,
				})
				.to_vec(),
			..Default::default()
		};
		state.apply_server_guide(Id(100), request, Ok(Outcome::Guide(Box::new(guide))));
		assert_eq!(state.guide_progress(Id(100)), Some((0, 2)));
		assert!(poll(&mut state, None).is_none());
		state.selected = Some(Id(1));
		let (request, Action::Complete(Id(1))) = poll(&mut state, None).unwrap() else {
			panic!("expected the opened task");
		};
		assert!(poll(&mut state, None).is_none(), "one request at a time");
		state.apply_server_guide(Id(100), request, Ok(Outcome::Written));
		assert_eq!(state.guide_progress(Id(100)), Some((1, 2)));
		state.selected = Some(Id(2));
		let (request, _) = poll(&mut state, None).unwrap();
		state.apply_server_guide(Id(100), request, Err(Failure::Network));
		assert!(poll(&mut state, None).is_none());
		assert_eq!(state.guide_progress(Id(100)), Some((1, 2)));
	}

	fn fixture() -> Onboarding {
		Onboarding {
			prompts: vec![Prompt {
				id: Id(1),
				title: "Pick".into(),
				single_select: false,
				required: false,
				joining: false,
				fresh: false,
				options: [10, 11]
					.map(|id| PromptOption {
						id: Id(id),
						title: "Option".into(),
						description: None,
						emoji: None,
						roles: Vec::new(),
						channels: Vec::new(),
						members: None,
					})
					.to_vec(),
			}],
			responses: Vec::new(),
			responses_known: true,
			default_channels: vec![],
		}
	}

	#[test]
	fn explicit_save_freezes_draft_and_requires_readback() {
		let mut state = state();
		let (request, Action::Prompts) = poll(&mut state, Some(Page::Customize)).unwrap() else {
			panic!("expected the questions");
		};
		let onboarding = fixture();
		state.apply_server_guide(
			Id(100),
			request,
			Ok(Outcome::Prompts(Some(Box::new(onboarding)))),
		);
		state.choose_answer(Id(100), Id(1), Id(10));
		assert!(state.server_guide(Id(100)).unwrap().unsaved());
		let Some(Command::Onboarding {
			request,
			action: OnboardingAction::Guide(Action::Answer { chosen, .. }),
			..
		}) = state.save_answers(Id(100))
		else {
			panic!("save")
		};
		assert_eq!(chosen, [Id(10)]);
		state.choose_answer(Id(100), Id(1), Id(11));
		state.apply_server_guide(Id(100), request, Ok(Outcome::Written));
		assert!(
			state
				.server_guide(Id(100))
				.unwrap()
				.prompts
				.as_ref()
				.unwrap()
				.as_ref()
				.unwrap()
				.responses
				.is_empty()
		);
		let (request, Action::Prompts) = poll(&mut state, None).unwrap() else {
			panic!("readback")
		};
		let mut confirmed = state
			.server_guide(Id(100))
			.unwrap()
			.prompts
			.as_ref()
			.unwrap()
			.as_ref()
			.unwrap()
			.clone();
		confirmed.responses = vec![Id(10)];
		state.apply_server_guide(
			Id(100),
			request,
			Ok(Outcome::Prompts(Some(Box::new(confirmed)))),
		);
		let entry = state.server_guide(Id(100)).unwrap();
		assert_eq!(entry.chosen, [Id(10)]);
		assert!(!entry.unsaved() && !entry.saving);
		state.choose_answer(Id(100), Id(1), Id(10));
		let Some(Command::Onboarding { request, .. }) = state.save_answers(Id(100)) else {
			panic!("clear")
		};
		state.apply_server_guide(Id(100), request, Ok(Outcome::Written));
		let (request, _) = poll(&mut state, None).unwrap();
		let mut unknown = state
			.server_guide(Id(100))
			.unwrap()
			.prompts
			.as_ref()
			.unwrap()
			.as_ref()
			.unwrap()
			.clone();
		unknown.responses.clear();
		unknown.responses_known = false;
		state.apply_server_guide(
			Id(100),
			request,
			Ok(Outcome::Prompts(Some(Box::new(unknown)))),
		);
		assert!(state.server_guide(Id(100)).unwrap().prompts.is_none());
	}
	#[test]
	fn save_failures_and_stale_membership_cannot_confirm_answers() {
		for failure in [Failure::Forbidden, Failure::Expired] {
			let mut state = state();
			let (request, _) = poll(&mut state, Some(Page::Customize)).unwrap();
			state.apply_server_guide(
				Id(100),
				request,
				Ok(Outcome::Prompts(Some(Box::new(fixture())))),
			);
			state.choose_answer(Id(100), Id(1), Id(10));
			let Some(Command::Onboarding { request, .. }) = state.save_answers(Id(100)) else {
				panic!("save")
			};
			state.apply_server_guide(Id(100), request, Err(failure));
			let entry = state.server_guide(Id(100)).unwrap();
			assert!(!entry.saving && entry.prompts_error.is_some());
			if failure == Failure::Forbidden {
				assert_eq!(entry.chosen, [Id(10)]);
				assert!(entry.unsaved());
			} else {
				assert!(entry.prompts.is_none());
			}
		}
		let mut state = state();
		let (request, _) = poll(&mut state, Some(Page::Customize)).unwrap();
		state.apply_server_guide(
			Id(100),
			request,
			Ok(Outcome::Prompts(Some(Box::new(fixture())))),
		);
		state.choose_answer(Id(100), Id(1), Id(10));
		let Some(Command::Onboarding { request: old, .. }) = state.save_answers(Id(100)) else {
			panic!("save")
		};
		let gate = state.onboarding.gates.get(&Id(100)).unwrap().features;
		state.forget_server_onboarding(Id(100));
		assert!(!state.guide_command_allowed(Id(100), old));
		state
			.apply_onboarding(Event::Gates {
				snapshot: false,
				gates: vec![GuildGate {
					guild: Id(100),
					features: Some(gate),
					level: None,
					member: None,
					look: None,
				}],
			})
			.unwrap();
		let (current, _) = poll(&mut state, Some(Page::Browse)).unwrap();
		assert_ne!(old, current);
		state.apply_server_guide(Id(100), old, Ok(Outcome::Written));
		assert!(state.guide_command_allowed(Id(100), current));
		assert!(state.server_guide(Id(100)).unwrap().prompts.is_none());
	}

	#[test]
	fn explicit_empty_readback_confirms_last_optional_answer_removal() {
		let mut state = state();
		let (request, _) = poll(&mut state, Some(Page::Customize)).unwrap();
		let mut saved = fixture();
		saved.responses = vec![Id(10)];
		state.apply_server_guide(
			Id(100),
			request,
			Ok(Outcome::Prompts(Some(Box::new(saved)))),
		);
		state.choose_answer(Id(100), Id(1), Id(10));
		let Some(Command::Onboarding { request, .. }) = state.save_answers(Id(100)) else {
			panic!("save")
		};
		state.apply_server_guide(Id(100), request, Ok(Outcome::Written));
		let (request, _) = poll(&mut state, None).unwrap();
		state.apply_server_guide(
			Id(100),
			request,
			Ok(Outcome::Prompts(Some(Box::new(fixture())))),
		);
		let entry = state.server_guide(Id(100)).unwrap();
		assert!(
			entry.chosen.is_empty()
				&& !entry.unsaved()
				&& !entry.saving
				&& entry.prompts_error.is_none()
		);
	}
	#[test]
	fn prompts_only_and_channel_opt_in_only_have_distinct_member_questions() {
		let mut state = state();
		let gate = |features| GuildGate {
			guild: Id(100),
			features: Some(features),
			level: None,
			member: None,
			look: None,
		};
		state
			.apply_onboarding(Event::Gates {
				snapshot: false,
				gates: vec![gate(Features {
					community: true,
					prompts: true,
					..Default::default()
				})],
			})
			.unwrap();
		assert!(state.server_pages(Id(100)).roles);
		assert!(state.member_questions_allowed(Id(100)));
		let (request, Action::Prompts) = poll(&mut state, Some(Page::Customize)).unwrap() else {
			panic!("prompts")
		};
		state
			.apply_onboarding(Event::Gates {
				snapshot: false,
				gates: vec![gate(Features {
					community: true,
					..Default::default()
				})],
			})
			.unwrap();
		assert!(!state.guide_command_allowed(Id(100), request));
		state
			.apply_notification_preferences(crate::notifications::Event::Settings {
				entries: vec![crate::notifications::Setting {
					guild: Some(Id(100)),
					flags: Some(crate::channel_list::OPT_IN_CHANNELS_ON),
					..Default::default()
				}],
				replace: true,
			})
			.unwrap();
		assert!(state.server_pages(Id(100)).roles);
		assert!(!state.member_questions_allowed(Id(100)));
		assert!(poll(&mut state, Some(Page::Customize)).is_none());
	}
	#[test]
	fn bounded_guide_cache_preserves_dirty_entries_and_recovers_after_discard() {
		let mut state = state();
		let original = state.guilds[0].clone();
		let features = state.onboarding.gates.get(&Id(100)).unwrap().features;
		for id in 101..=109 {
			let mut guild = original.clone();
			guild.id = Id(id);
			state.guilds.push(guild);
			state
				.apply_onboarding(Event::Gates {
					snapshot: false,
					gates: vec![GuildGate {
						guild: Id(id),
						features: Some(features),
						level: None,
						member: None,
						look: None,
					}],
				})
				.unwrap();
		}
		state.invalidate_navigation();
		let load = |state: &mut State, guild: Id| {
			let Some(Command::Onboarding {
				request,
				action: OnboardingAction::Guide(Action::Prompts),
				..
			}) = state.poll_server_guide(Some(guild), Some(Page::Customize))
			else {
				panic!("expected prompts")
			};
			state.apply_server_guide(
				guild,
				request,
				Ok(Outcome::Prompts(Some(Box::new(fixture())))),
			);
		};
		load(&mut state, Id(100));
		state.choose_answer(Id(100), Id(1), Id(10));
		for id in 101..=108 {
			load(&mut state, Id(id));
		}
		assert!(state.server_guide(Id(100)).unwrap().unsaved());
		assert!(
			state.server_guide(Id(101)).is_none(),
			"oldest clean entry evicted"
		);
		assert_eq!(state.server_guide.entries.len(), MAX_SERVERS);
		for id in 102..=108 {
			state.choose_answer(Id(id), Id(1), Id(10));
		}
		assert!(state.server_guide_cache_blocked(Id(109)));
		assert!(
			state
				.poll_server_guide(Some(Id(109)), Some(Page::Customize))
				.is_none()
		);
		assert_eq!(state.server_guide.entries.len(), MAX_SERVERS);
		assert!(state.server_guide.entries.iter().all(Entry::unsaved));
		state.discard_answers(Id(104));
		assert!(!state.server_guide_cache_blocked(Id(109)));
		load(&mut state, Id(109));
		assert!(state.server_guide(Id(104)).is_none());
		assert!(state.server_guide(Id(100)).unwrap().unsaved());
		assert_eq!(state.server_guide.entries.len(), MAX_SERVERS);
	}
}
