//! Rules screening and onboarding questions that stand between a fresh member and the composer.
//! Writes are never retried automatically; the gateway member stays authoritative.
use crate::{
	Command, State,
	auth::{AuthState, Failure},
	server_guide,
};
use model::{
	Id,
	onboarding::{
		AccountGate, BYPASSES_VERIFICATION, COMPLETED_ONBOARDING, Features, Form, GuildGate,
		MemberGate, Outcome, Submission,
	},
	server_guide::Look,
};
use std::collections::{BTreeMap, BTreeSet};

pub enum Action {
	Load {
		verification: bool,
		onboarding: bool,
	},
	Submit {
		form: Box<Form>,
		submission: Box<Submission>,
	},
	/// Server Guide and Channels & Roles; answered with [`Event::Guide`].
	Guide(server_guide::Action),
}
impl Action {
	pub fn write(&self) -> bool {
		match self {
			Self::Load { .. } => false,
			Self::Submit { .. } => true,
			Self::Guide(action) => action.write(),
		}
	}
}
pub enum Event {
	/// Gateway observations; a snapshot replaces every known gate.
	Gates {
		snapshot: bool,
		gates: Vec<GuildGate>,
	},
	/// READY and USER_UPDATE: unknown parts keep their old value.
	Account(AccountGate),
	Loaded {
		guild: Id,
		request: u64,
		result: Result<Box<Form>, Failure>,
	},
	Submitted {
		guild: Id,
		request: u64,
		result: Result<Outcome, Failure>,
	},
	/// Channels that are (or stopped being) Server Guide resources; a gate snapshot forgets all.
	Resources(Vec<(Id, bool)>),
	Guide {
		guild: Id,
		request: u64,
		result: Result<server_guide::Outcome, Failure>,
	},
}
impl Event {
	pub fn bytes(&self) -> usize {
		match self {
			Self::Gates { gates, .. } => gates.capacity() * size_of::<GuildGate>(),
			Self::Loaded { result, .. } => result.as_ref().map_or(0, |form| form.bytes()),
			Self::Resources(channels) => channels.capacity() * size_of::<(Id, bool)>(),
			Self::Guide { result, .. } => result.as_ref().map_or(0, |o| o.bytes()),
			Self::Account(_) | Self::Submitted { .. } => 0,
		}
	}
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Gate {
	pub features: Features,
	/// Discord's `verification_level`; 0 when none or unknown.
	pub level: u8,
	pub member: Option<MemberGate>,
	pub look: Look,
}
impl Gate {
	fn relevant(&self) -> bool {
		self.features.verification
			|| self.features.onboarding
			|| self.features.community
			|| self.features.members
			|| self.level > 0
			|| self.member.is_some_and(|m| m.pending)
	}
}
pub struct Flow {
	pub guild: Id,
	pub form: Option<Form>,
	pub loading: bool,
	pub submitting: bool,
	pub error: Option<&'static str>,
	pub outcome: Option<Outcome>,
	/// Opened by the member rather than by a fresh join.
	pub explicit: bool,
	submitted_onboarding: bool,
	// Membership that admitted this write, if Discord supplied it.
	submission_joined_at: Option<i64>,
	request: u64,
}
#[derive(Default)]
pub struct Onboarding {
	pub gates: BTreeMap<Id, Gate>,
	pub flow: Option<Flow>,
	pub account: AccountGate,
	/// Server Guide resource channels, which the channel list leaves out.
	pub resources: BTreeSet<Id>,
	/// A server joined in this session whose gate is still being discovered.
	watch: Option<Id>,
	sequence: u64,
}

/// Why Discord holds this account back from talking in a server, beyond channel permissions.
/// Deadlines are UTC Unix seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComposeBlock {
	Timeout { until: i64 },
	Phone,
	Email,
	AccountAge { until: i64 },
	MemberAge { until: i64 },
}
impl ComposeBlock {
	pub const ACCOUNT_AGE_MINUTES: i64 = 5;
	pub const MEMBER_AGE_MINUTES: i64 = 10;
	/// Seconds left on a timed hold; None when it has no deadline or has ended.
	pub fn remaining(self) -> Option<i64> {
		match self {
			Self::Timeout { until } | Self::AccountAge { until } | Self::MemberAge { until } => {
				Some(until.saturating_sub(State::permission_time()))
			}
			Self::Phone | Self::Email => None,
		}
		.filter(|seconds| *seconds > 0)
	}
}

impl State {
	fn gate(&self, guild: Id) -> Option<&Gate> {
		self.onboarding.gates.get(&guild)
	}
	/// Discord's server verification level (unofficial client behaviour): the owner, members
	/// with any role and members a moderator flagged with `BYPASSES_VERIFICATION` bypass it. Only known facts block; unknown ones never do.
	pub(crate) fn verification_block(&self, guild: Id, now: i64) -> Option<ComposeBlock> {
		let gate = self.gate(guild).filter(|g| g.level > 0)?;
		// A moderator's documented bypass flag lifts the level even without a role.
		if gate
			.member
			.is_some_and(|member| member.flags & BYPASSES_VERIFICATION != 0)
		{
			return None;
		}
		let user = self.user.as_ref()?.id;
		let permissions = self.permissions.guilds.get(&guild)?;
		let member = permissions.member.as_ref()?;
		if permissions.owner == Some(user) || !member.roles.is_empty() {
			return None;
		}
		let account = self.onboarding.account;
		if gate.level >= 4 {
			if account.phone == Some(false) {
				return Some(ComposeBlock::Phone);
			}
		} else if account.email_verified == Some(false) {
			return Some(ComposeBlock::Email);
		}
		let created = model::threads::snowflake_ms(user).div_euclid(1000);
		let until = created + ComposeBlock::ACCOUNT_AGE_MINUTES * 60;
		if gate.level >= 2 && now < until {
			return Some(ComposeBlock::AccountAge { until });
		}
		let until = gate.member?.joined_at? + ComposeBlock::MEMBER_AGE_MINUTES * 60;
		(gate.level >= 3 && now < until).then_some(ComposeBlock::MemberAge { until })
	}
	/// Discord still holds this member behind the server rules; they can read but not talk.
	pub fn verification_pending(&self, guild: Id) -> bool {
		self.gate(guild)
			.and_then(|g| g.member)
			.is_some_and(|m| m.pending)
	}
	pub fn onboarding_incomplete(&self, guild: Id) -> bool {
		self.gate(guild).is_some_and(|g| {
			g.features.onboarding
				&& g.member
					.is_some_and(|m| m.flags & COMPLETED_ONBOARDING == 0)
		})
	}
	pub fn needs_onboarding(&self, guild: Id) -> bool {
		self.verification_pending(guild) || self.onboarding_incomplete(guild)
	}
	pub fn open_onboarding(&mut self, guild: Id) {
		if self
			.onboarding
			.flow
			.as_ref()
			.is_some_and(|f| f.guild == guild)
		{
			return;
		}
		self.start_flow(guild, true);
	}
	fn start_flow(&mut self, guild: Id, explicit: bool) {
		self.onboarding.sequence = self.onboarding.sequence.wrapping_add(1);
		self.onboarding.flow = Some(Flow {
			guild,
			form: None,
			loading: false,
			submitting: false,
			error: None,
			outcome: None,
			explicit,
			submitted_onboarding: false,
			submission_joined_at: None,
			request: self.onboarding.sequence,
		});
	}
	pub(crate) fn online(&self) -> bool {
		self.demo || (self.auth == AuthState::Authenticated && self.gateway_connected)
	}
	/// Issues the one form load the open dialog still needs.
	pub fn load_onboarding(&mut self) -> Option<Command> {
		let online = self.online();
		let gate = self
			.onboarding
			.flow
			.as_ref()
			.and_then(|f| self.gate(f.guild).copied());
		let flow = self.onboarding.flow.as_mut()?;
		if flow.form.is_some()
			|| flow.loading
			|| flow.submitting
			|| flow.error.is_some()
			|| flow.outcome.is_some()
			|| !online
		{
			return None;
		}
		// An unknown member (a server that hides itself until the rules are accepted) loads both.
		let member = gate.and_then(|g| g.member);
		let verification = member.is_none_or(|m| m.pending);
		let onboarding = member.is_none_or(|m| m.flags & COMPLETED_ONBOARDING == 0)
			&& gate.is_none_or(|g| g.features.onboarding || g.member.is_none());
		self.onboarding.sequence = self.onboarding.sequence.wrapping_add(1);
		flow.request = self.onboarding.sequence;
		flow.loading = true;
		Some(Command::Onboarding {
			guild: flow.guild,
			request: flow.request,
			action: Action::Load {
				verification,
				onboarding,
			},
		})
	}
	pub fn retry_onboarding(&mut self) {
		if let Some(flow) = &mut self.onboarding.flow
			&& !flow.loading
			&& !flow.submitting
		{
			flow.error = None;
			if flow.outcome.is_none() && flow.form.as_ref().is_none_or(Form::is_empty) {
				flow.form = None;
			}
		}
	}
	pub fn submit_onboarding(&mut self, mut submission: Submission) -> Option<Command> {
		let online = self.online();
		let guild = self.onboarding.flow.as_ref()?.guild;
		// Answers the gateway already recorded (for example after a partial failure) are not resent.
		let member = self.gate(guild).and_then(|g| g.member);
		if member.is_some_and(|m| m.flags & COMPLETED_ONBOARDING != 0) {
			submission.onboarding = None;
		}
		if member.is_some_and(|m| !m.pending) {
			submission.verification = None;
		}
		let flow = self.onboarding.flow.as_mut()?;
		let form = flow.form.as_ref()?;
		if flow.loading || flow.submitting || !online {
			return None;
		}
		let onboarding_ok = match (&form.onboarding, &submission.onboarding) {
			(Some(o), Some(chosen)) => o.complete(chosen),
			(_, None) => true,
			(None, Some(_)) => false,
		};
		let verification_ok = match (&form.verification, &submission.verification) {
			(Some(v), Some(answers)) => v.complete(answers),
			(_, None) => true,
			(None, Some(_)) => false,
		};
		if !onboarding_ok
			|| !verification_ok
			|| (submission.onboarding.is_none() && submission.verification.is_none())
		{
			return None;
		}
		self.onboarding.sequence = self.onboarding.sequence.wrapping_add(1);
		flow.request = self.onboarding.sequence;
		flow.submitting = true;
		flow.error = None;
		flow.submitted_onboarding = submission.onboarding.is_some();
		flow.submission_joined_at = member.and_then(|member| member.joined_at);
		Some(Command::Onboarding {
			guild,
			request: flow.request,
			action: Action::Submit {
				form: Box::new(form.clone()),
				submission: Box::new(submission),
			},
		})
	}
	pub fn close_onboarding(&mut self) {
		// Keep an outstanding write admitted until its completion arrives.
		if self.onboarding.flow.as_ref().is_some_and(|f| f.submitting) {
			return;
		}
		self.onboarding.flow = None;
		self.onboarding.watch = None;
	}
	pub fn onboarding_command_allowed(&self, guild: Id, request: u64) -> bool {
		self.onboarding.flow.as_ref().is_some_and(|f| {
			f.guild == guild
				&& f.request == request
				&& (f.loading || (f.submitting && f.form.is_some()))
		})
	}
	pub(crate) fn forget_server_onboarding(&mut self, guild: Id) {
		self.server_guide.forget_membership(guild);
		if self.onboarding.watch == Some(guild) {
			self.onboarding.watch = None;
		}
		self.clear_server_onboarding_metadata(guild);
	}
	/// Invalidate all stale forms and metadata, but keep a pending automatic admission watch.
	pub(crate) fn suspend_server_onboarding(&mut self, guild: Id) {
		self.server_guide.suspend(guild);
		let submission = self
			.onboarding
			.flow
			.take_if(|flow| flow.guild == guild && flow.submitting);
		self.clear_server_onboarding_metadata(guild);
		if let Some(mut flow) = submission {
			// Retain only the response target. Its old form can't authorize dispatch
			// or a retry, but a write already sent can still deliver its outcome.
			flow.form = None;
			self.onboarding.flow = Some(flow);
		}
	}
	fn clear_server_onboarding_metadata(&mut self, guild: Id) {
		self.onboarding.gates.remove(&guild);
		let channel_ids: BTreeSet<_> = self
			.channels
			.iter()
			.filter(|c| c.guild == Some(guild))
			.map(|c| c.id)
			.collect();
		self.onboarding
			.resources
			.retain(|id| !channel_ids.contains(id));
		if self
			.onboarding
			.flow
			.as_ref()
			.is_some_and(|flow| flow.guild == guild)
		{
			self.onboarding.flow = None;
		}
	}
	pub(crate) fn cancel_onboarding(&mut self) {
		self.server_guide.cancel();
		if let Some(flow) = &mut self.onboarding.flow
			&& (flow.loading || flow.submitting)
		{
			flow.error = Some(if flow.submitting {
				Failure::Ambiguous.label()
			} else {
				"Disconnected; try again"
			});
			flow.loading = false;
			flow.submitting = false;
			self.onboarding.sequence = self.onboarding.sequence.wrapping_add(1);
			flow.request = self.onboarding.sequence;
		}
	}
	pub(crate) fn reset_onboarding(&mut self) {
		self.server_guide.reset();
		self.reset_onboarding_metadata();
	}
	pub(crate) fn reconnect_onboarding(&mut self, guilds: &[model::Guild]) {
		self.server_guide.reconnect(guilds);
		self.reset_onboarding_metadata();
	}
	fn reset_onboarding_metadata(&mut self) {
		self.onboarding = Onboarding {
			sequence: self.onboarding.sequence.wrapping_add(1),
			..Onboarding::default()
		};
	}
	/// A fresh invite join: ask for anything the server requires before the member can talk.
	pub(crate) fn watch_onboarding(&mut self, guild: Id) {
		self.onboarding.watch = Some(guild);
		if self.gate(guild).is_some() {
			self.reconcile_onboarding();
		} else if self.guild(guild).is_none() {
			// The server may stay hidden until its rules are accepted; probe the forms directly.
			if self.onboarding.flow.is_none() {
				self.start_flow(guild, false);
			}
		} else {
			// Already visible without a gate: nothing stands in the way.
			self.onboarding.watch = None;
		}
	}
	fn reconcile_onboarding(&mut self) {
		if let Some(guild) = self.onboarding.watch
			&& self.onboarding.flow.is_none()
			&& self.gate(guild).is_some_and(|g| g.member.is_some())
		{
			if self.needs_onboarding(guild) {
				self.start_flow(guild, false);
			} else {
				self.onboarding.watch = None;
			}
		}
		// Completed elsewhere (another client, a moderator): close an automatic prompt.
		if let Some(flow) = &self.onboarding.flow
			&& !flow.explicit
			&& !flow.submitting
			&& flow.outcome.is_none()
			&& self.gate(flow.guild).is_some_and(|g| g.member.is_some())
			&& !self.needs_onboarding(flow.guild)
		{
			self.onboarding.flow = None;
			self.onboarding.watch = None;
		}
	}
	/// A server's own answer about its Members page, ahead of the gateway update.
	pub(crate) fn set_members_page(&mut self, guild: Id, listed: bool) {
		let gates = &mut self.onboarding.gates;
		if listed && (gates.len() < crate::MAX_NAV || gates.contains_key(&guild)) {
			gates.entry(guild).or_default().features.members = true;
		} else if let Some(gate) = gates.get_mut(&guild) {
			gate.features.members = false;
		}
	}
	pub(crate) fn apply_onboarding(&mut self, event: Event) -> Result<(), &'static str> {
		match event {
			Event::Gates { snapshot, gates } => {
				if gates.len() > crate::MAX_NAV {
					return Err("Onboarding gate batch exceeds capacity");
				}
				if snapshot {
					self.onboarding.gates.clear();
					self.onboarding.resources.clear();
				}
				for update in gates {
					if let Some(joined_at) = update.member.and_then(|member| member.joined_at) {
						self.server_guide
							.observe_membership(update.guild, joined_at);
						if self.onboarding.flow.as_ref().is_some_and(|flow| {
							flow.guild == update.guild
								&& flow
									.submission_joined_at
									.is_some_and(|old| old != joined_at)
						}) {
							self.onboarding.flow = None;
						}
					}
					// Only explicit feature metadata can definitively disable tasks.
					if update
						.features
						.is_some_and(|f| !f.community || !f.onboarding || !f.guide)
					{
						self.server_guide.disable_guide_tasks(update.guild);
					}
					if update
						.features
						.is_some_and(|f| !f.community || !(f.onboarding || f.prompts))
					{
						self.server_guide.forget_member_questions(update.guild);
					}
					let gate = self.onboarding.gates.entry(update.guild).or_default();
					if let Some(features) = update.features {
						gate.features = features;
					}
					if let Some(look) = update.look {
						gate.look = look;
					}
					if let Some(level) = update.level {
						gate.level = level;
					}
					if let Some(mut member) = update.member {
						member.joined_at = member
							.joined_at
							.or(gate.member.and_then(|old| old.joined_at));
						gate.member = Some(member);
					}
					if !gate.relevant() {
						self.onboarding.gates.remove(&update.guild);
					}
				}
				if self.onboarding.gates.len() > crate::MAX_NAV {
					return Err("Onboarding gates exceed capacity");
				}
				if snapshot {
					self.server_guide
						.reconcile_ready_gates(&self.onboarding.gates);
				}
				self.reconcile_onboarding();
			}
			Event::Resources(channels) => {
				let resources = &mut self.onboarding.resources;
				for (channel, resource) in channels {
					if !resource {
						resources.remove(&channel);
					} else if resources.len() < crate::MAX_NAV {
						resources.insert(channel);
					}
				}
			}
			Event::Guide {
				guild,
				request,
				result,
			} => self.apply_server_guide(guild, request, result),
			Event::Account(update) => {
				let account = &mut self.onboarding.account;
				account.email_verified = update.email_verified.or(account.email_verified);
				account.phone = update.phone.or(account.phone);
			}
			Event::Loaded {
				guild,
				request,
				result,
			} => {
				let gate = self.gate(guild).copied();
				let Some(flow) = self
					.onboarding
					.flow
					.as_mut()
					.filter(|f| f.guild == guild && f.request == request && f.loading)
				else {
					return Ok(());
				};
				flow.loading = false;
				match result {
					Ok(form) if form.valid() => {
						let mut form = *form;
						let member = gate.and_then(|g| g.member);
						if member.is_some_and(|m| !m.pending) {
							form.verification = None;
						}
						if member.is_some_and(|m| m.flags & COMPLETED_ONBOARDING != 0) {
							form.onboarding = None;
						}
						if form.is_empty() && !flow.explicit {
							// Nothing to answer; keep watching only while the member is unknown.
							self.onboarding.flow = None;
							if member.is_some() {
								self.onboarding.watch = None;
							}
							return Ok(());
						}
						flow.form = Some(form);
					}
					Ok(_) => flow.error = Some("Server onboarding response was invalid"),
					Err(failure) => {
						if failure.ends_session() {
							self.fail(failure);
							return Ok(());
						}
						flow.error = Some(failure.label());
					}
				}
			}
			Event::Submitted {
				guild,
				request,
				result,
			} => {
				let Some(flow) = self
					.onboarding
					.flow
					.as_mut()
					.filter(|f| f.guild == guild && f.request == request && f.submitting)
				else {
					return Ok(());
				};
				flow.submitting = false;
				match result {
					Ok(outcome) => {
						let onboarding = flow.submitted_onboarding;
						flow.outcome = Some(outcome);
						self.onboarding.watch = None;
						if let Some(member) = self
							.onboarding
							.gates
							.get_mut(&guild)
							.and_then(|g| g.member.as_mut())
						{
							if outcome == Outcome::Approved {
								member.pending = false;
							}
							if onboarding {
								member.flags |= COMPLETED_ONBOARDING;
							}
						}
						if outcome == Outcome::Approved {
							self.onboarding.flow = None;
							self.status = "You're in · welcome to the server";
						}
					}
					Err(failure) => {
						if failure.ends_session() {
							self.fail(failure);
							return Ok(());
						}
						flow.error = Some(failure.label());
					}
				}
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use model::onboarding::{Answer, FieldKind, Verification};

	fn rules() -> Form {
		Form {
			verification: Some(Verification {
				version: None,
				description: None,
				fields: vec![model::onboarding::Field {
					kind: FieldKind::Terms,
					wire_kind: "TERMS".into(),
					label: "Rules".into(),
					description: None,
					placeholder: None,
					rules: vec!["Be kind".into()],
					choices: Vec::new(),
					required: true,
				}],
			}),
			onboarding: None,
		}
	}

	#[test]
	fn pending_member_is_prompted_after_join_and_unlocked_on_approval() {
		let mut state = State {
			demo: true,
			..State::default()
		};
		let guild = Id(10);
		state
			.apply_onboarding(Event::Gates {
				snapshot: false,
				gates: vec![GuildGate {
					guild,
					features: Some(Features {
						verification: true,
						..Default::default()
					}),
					level: None,
					look: None,
					member: Some(MemberGate {
						pending: true,
						flags: 0,
						joined_at: None,
					}),
				}],
			})
			.unwrap();
		assert!(state.verification_pending(guild));
		state.watch_onboarding(guild);
		let Some(Command::Onboarding { request, .. }) = state.load_onboarding() else {
			panic!("expected a form load");
		};
		assert!(state.load_onboarding().is_none());
		state
			.apply_onboarding(Event::Loaded {
				guild,
				request,
				result: Ok(Box::new(rules())),
			})
			.unwrap();
		assert!(
			state
				.submit_onboarding(Submission {
					onboarding: None,
					verification: Some(vec![Answer::Terms(false)]),
				})
				.is_none()
		);
		let Some(Command::Onboarding { request, .. }) = state.submit_onboarding(Submission {
			onboarding: None,
			verification: Some(vec![Answer::Terms(true)]),
		}) else {
			panic!("expected a submission");
		};
		state
			.apply_onboarding(Event::Submitted {
				guild,
				request,
				result: Ok(Outcome::Approved),
			})
			.unwrap();
		assert!(!state.verification_pending(guild));
		assert!(state.onboarding.flow.is_none());
	}

	#[test]
	fn open_member_is_not_prompted_after_join() {
		let mut state = State {
			demo: true,
			..State::default()
		};
		state
			.apply_onboarding(Event::Gates {
				snapshot: false,
				gates: vec![GuildGate {
					guild: Id(10),
					features: Some(Features {
						onboarding: true,
						..Default::default()
					}),
					level: None,
					look: None,
					member: Some(MemberGate {
						pending: false,
						flags: COMPLETED_ONBOARDING,
						joined_at: None,
					}),
				}],
			})
			.unwrap();
		state.watch_onboarding(Id(10));
		assert!(state.onboarding.flow.is_none());
	}
}
