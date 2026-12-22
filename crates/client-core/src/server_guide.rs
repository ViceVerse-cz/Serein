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
	Complete(Id),
}
pub struct Entry {
	guild: Id,
	pub guide: Option<Guide>,
	full: bool,
	pub guide_error: Option<&'static str>,
	/// `Some(None)` once Discord said the server asks nothing.
	pub prompts: Option<Option<Onboarding>>,
	/// Shown answers; `Onboarding::responses` keeps what Discord last confirmed.
	pub chosen: Vec<Id>,
	pub prompts_error: Option<&'static str>,
	/// Tasks done here whose completion Discord has not been told yet.
	finished: Vec<Id>,
	/// Tasks already reported once this session, whatever the outcome.
	reported: Vec<Id>,
}
impl Entry {
	fn new(guild: Id) -> Self {
		Self {
			guild,
			guide: None,
			full: false,
			guide_error: None,
			prompts: None,
			chosen: Vec::new(),
			prompts_error: None,
			finished: Vec::new(),
			reported: Vec::new(),
		}
	}
	pub fn unsaved(&self) -> bool {
		self.prompts
			.as_ref()
			.and_then(Option::as_ref)
			.is_some_and(|p| !same(&p.responses, &self.chosen))
	}
}
fn same(a: &[Id], b: &[Id]) -> bool {
	a.len() == b.len() && a.iter().all(|id| b.contains(id))
}
#[derive(Default)]
pub struct ServerGuide {
	/// Most recently used last.
	entries: Vec<Entry>,
	pending: Option<(Id, u64, Job)>,
	sequence: u64,
}
impl ServerGuide {
	fn entry(&mut self, guild: Id) -> &mut Entry {
		let entry = match self.entries.iter().position(|e| e.guild == guild) {
			Some(at) => self.entries.remove(at),
			None => {
				if self.entries.len() >= MAX_SERVERS {
					self.entries.remove(0);
				}
				Entry::new(guild)
			}
		};
		self.entries.push(entry);
		self.entries.last_mut().expect("just added")
	}
	fn known(&mut self, guild: Id) -> Option<&mut Entry> {
		self.entries.iter_mut().find(|e| e.guild == guild)
	}
	/// A lost connection: reads simply run again, a write's outcome stays unknown.
	pub(crate) fn cancel(&mut self) {
		let Some((guild, _, job)) = self.pending.take() else {
			return;
		};
		if let Job::Answer(_) = job
			&& let Some(entry) = self.known(guild)
		{
			entry.prompts = None;
			entry.chosen.clear();
			entry.prompts_error = Some(Failure::Ambiguous.label());
		}
	}
	pub(crate) fn reset(&mut self) {
		*self = Self {
			sequence: self.sequence.wrapping_add(1),
			..Self::default()
		};
	}
}

impl State {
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
			roles: features.prompts || self.channel_list_opt_in(guild) == Some(true),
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
	/// Picks or clears one answer; the change is sent with the next poll.
	pub fn choose_answer(&mut self, guild: Id, prompt: Id, option: Id) {
		let Some(entry) = self.server_guide.known(guild) else {
			return;
		};
		let Some(Some(onboarding)) = &entry.prompts else {
			return;
		};
		let Some(prompt) = onboarding.prompts.iter().find(|p| p.id == prompt) else {
			return;
		};
		if onboarding.toggle(prompt.id, option, &mut entry.chosen) {
			entry.prompts_error = None;
		}
	}
	pub fn retry_server_guide(&mut self, guild: Id) {
		if let Some(entry) = self.server_guide.known(guild) {
			entry.guide_error = None;
			entry.prompts_error = None;
		}
	}
	pub fn guide_command_allowed(&self, guild: Id, request: u64) -> bool {
		self.server_guide
			.pending
			.as_ref()
			.is_some_and(|(id, sequence, _)| *id == guild && *sequence == request)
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
		if !self.new_member(guild) {
			return;
		}
		let Some(entry) = self.server_guide.known(guild) else {
			return;
		};
		let Some(guide) = &entry.guide else {
			return;
		};
		for task in &guide.tasks {
			if task.kind == kind
				&& here(task.channel)
				&& !guide.done(task.channel)
				&& !entry.reported.contains(&task.channel)
				&& !entry.finished.contains(&task.channel)
			{
				entry.finished.push(task.channel);
			}
		}
	}
	/// Issues the next request the visible server needs, if any.
	pub fn poll_server_guide(&mut self, guild: Option<Id>, page: Option<Page>) -> Option<Command> {
		if let (Some(guild), Some(open)) = (guild, self.selected) {
			self.finish_task(guild, TaskKind::View, |id| id == open);
		}
		if self.server_guide.pending.is_some() || !self.online() {
			return None;
		}
		// Answers and finished tasks are sent even after the member moved to another server.
		let write = self.server_guide.entries.iter_mut().find_map(|entry| {
			if entry.unsaved()
				&& let Some(Some(prompts)) = &entry.prompts
			{
				return Some((
					entry.guild,
					Job::Answer(entry.chosen.clone()),
					Action::Answer {
						prompts: Box::new(prompts.clone()),
						chosen: entry.chosen.clone(),
					},
				));
			}
			let task = entry.finished.pop()?;
			entry.reported.push(task);
			Some((entry.guild, Job::Complete(task), Action::Complete(task)))
		});
		let (guild, job, action) = match write {
			Some(write) => write,
			None => {
				let guild = guild.filter(|id| self.guild(*id).is_some())?;
				let full = page == Some(Page::Guide);
				let wanted = full || (self.server_pages(guild).guide && self.new_member(guild));
				let started = self
					.onboarding
					.gates
					.get(&guild)
					.and_then(|gate| gate.member)
					.is_none_or(|member| {
						member.flags & (STARTED_HOME_ACTIONS | COMPLETED_HOME_ACTIONS) != 0
					});
				if !wanted && page != Some(Page::Customize) {
					return None;
				}
				let entry = self.server_guide.entry(guild);
				if page == Some(Page::Customize)
					&& entry.prompts.is_none()
					&& entry.prompts_error.is_none()
				{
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
		if !self.guide_command_allowed(guild, request) {
			return;
		}
		let Some((_, _, job)) = self.server_guide.pending.take() else {
			return;
		};
		if let Err(failure) = &result
			&& failure.ends_session()
		{
			self.fail(*failure);
			return;
		}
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
				entry.prompts = Some(prompts.map(|p| *p));
			}
			(Job::Prompts, result) => {
				entry.prompts_error = Some(result.err().map_or(INVALID, |f| f.label()));
			}
			(Job::Answer(sent), Ok(_)) => {
				if let Some(Some(prompts)) = &mut entry.prompts {
					prompts.responses = sent;
				}
			}
			(Job::Answer(_), Err(failure)) => {
				entry.prompts_error = Some(failure.label());
				if let Some(Some(prompts)) = &entry.prompts {
					entry.chosen.clone_from(&prompts.responses);
				}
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

	#[test]
	fn answers_changed_while_saving_are_sent_next_and_a_refusal_restores_the_saved_ones() {
		let mut state = state();
		let (request, Action::Prompts) = poll(&mut state, Some(Page::Customize)).unwrap() else {
			panic!("expected the questions");
		};
		let onboarding = Onboarding {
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
		};
		state.apply_server_guide(
			Id(100),
			request,
			Ok(Outcome::Prompts(Some(Box::new(onboarding)))),
		);
		// The guide itself still loads for a new member; answers go first.
		state.choose_answer(Id(100), Id(1), Id(10));
		let (request, Action::Answer { chosen, .. }) = poll(&mut state, None).unwrap() else {
			panic!("expected a save");
		};
		assert_eq!(chosen, [Id(10)]);
		state.choose_answer(Id(100), Id(1), Id(11));
		state.apply_server_guide(Id(100), request, Ok(Outcome::Written));
		let (request, Action::Answer { chosen, .. }) = poll(&mut state, None).unwrap() else {
			panic!("expected the newer answers");
		};
		assert_eq!(chosen, [Id(10), Id(11)]);
		state.apply_server_guide(Id(100), request, Err(Failure::Forbidden));
		let entry = state.server_guide(Id(100)).unwrap();
		assert_eq!(entry.chosen, [Id(10)]);
		assert!(entry.prompts_error.is_some() && !entry.unsaved());
	}
}
