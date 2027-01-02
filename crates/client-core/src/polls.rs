//! One bounded in-flight poll action, with authoritative readback and no replay.
use crate::{
	State,
	auth::{AuthState, Failure},
	reactions::{MAX_REACTION_USERS, PageEnd, REACTION_USER_PAGE, merge_user_page},
};
use model::{Freshness, Id, Message, Patch, User, polls::Create};

pub enum Action {
	Create(Box<Create>),
	Vote(Vec<u32>),
	End,
	Read,
}
pub struct Request {
	pub channel: Id,
	pub message: Option<Id>,
	pub request: u64,
	pub nonce: String,
	pub action: Action,
}
pub enum Event {
	Result {
		channel: Id,
		message: Option<Id>,
		request: u64,
		result: Result<Box<Message>, Failure>,
	},
	Vote {
		channel: Id,
		message: Id,
		user: Id,
		answer: u32,
		add: bool,
	},
}
/// One page of the accounts that chose an answer. A read, so never `pending`.
pub struct VotersRequest {
	pub channel: Id,
	pub message: Id,
	pub answer: u32,
	pub after: Option<Id>,
	pub request: u64,
}
pub struct VotersPage {
	pub channel: Id,
	pub message: Id,
	pub answer: u32,
	pub request: u64,
	pub result: Result<Vec<User>, Failure>,
}
pub struct Voters {
	pub channel: Id,
	pub message: Id,
	pub answer: u32,
	pub users: Vec<User>,
	pub loading: bool,
	pub exhausted: bool,
	/// The list stopped at the item or byte cap rather than at its last voter.
	pub limited: bool,
	pub error: Option<&'static str>,
	bytes: usize,
	request: u64,
}
#[derive(Default)]
pub struct Polls {
	pub voters: Option<Voters>,
	pub pending: Option<(Id, Option<Id>, u64)>,
	pub created: u64,
	pub error: Option<&'static str>,
	sequence: u64,
	revision: Option<u64>,
}
impl Polls {
	pub fn reset(&mut self) {
		self.pending = None;
		self.error = None;
		self.voters = None;
		self.sequence = self.sequence.wrapping_add(1);
	}
}
pub fn now_ms() -> i128 {
	std::time::SystemTime::now()
		.duration_since(std::time::UNIX_EPOCH)
		.unwrap_or_default()
		.as_millis() as i128
}
impl State {
	pub fn can_create_poll(&self, channel: Id) -> bool {
		self.can_send(channel)
			&& self.permission(channel, model::permissions::SEND_POLLS) == Some(true)
	}
	pub fn can_vote_poll(&self, message: &Message) -> bool {
		self.auth == AuthState::Authenticated
			&& self.gateway_connected
			&& self.selected == Some(message.channel)
			&& self.freshness == Freshness::Fresh
			&& self.can_read_history(message.channel)
			&& !message.forwarded
			&& !message.ephemeral
			&& !self.timeline.is_deleted(message.id)
			&& message
				.poll
				.as_ref()
				.is_some_and(|p| p.layout == 1 && !p.ended(now_ms()))
	}
	/// The open conversation's poll whose voters may be listed. An open list closes without it.
	pub fn poll_voters_source(&self, message: Id) -> Option<&Message> {
		let channel = self.selected?;
		self.timeline.get(message).filter(|source| {
			source.poll.as_ref().is_some_and(|p| p.layout == 1)
				&& source.channel == channel
				&& !source.forwarded
				&& !source.ephemeral
				&& !self.timeline.is_deleted(source.id)
				&& self.can_read_history(channel)
		})
	}
	/// The same poll, but only while the session can also read a page of its voters.
	pub fn readable_poll_voters_source(&self, message: Id) -> Option<&Message> {
		if self.auth != AuthState::Authenticated
			|| !self.gateway_connected
			|| self.freshness != Freshness::Fresh
		{
			return None;
		}
		self.poll_voters_source(message)
	}
	pub fn request_poll_voters(&mut self, message: Id, answer: u32) -> Option<crate::Command> {
		let source = self.readable_poll_voters_source(message)?;
		let channel = source.channel;
		let poll = source.poll.as_ref()?;
		if !poll.results_known || !poll.answers.iter().any(|a| a.id == answer && a.votes > 0) {
			return None;
		}
		if self
			.polls
			.voters
			.as_ref()
			.is_some_and(|v| v.message == message && v.answer == answer)
		{
			return None;
		}
		self.polls.sequence = self.polls.sequence.wrapping_add(1);
		let request = self.polls.sequence;
		self.polls.voters = Some(Voters {
			channel,
			message,
			answer,
			users: Vec::new(),
			loading: true,
			exhausted: false,
			limited: false,
			error: None,
			bytes: 0,
			request,
		});
		Some(crate::Command::PollVoters(VotersRequest {
			channel,
			message,
			answer,
			after: None,
			request,
		}))
	}
	pub fn next_poll_voters_page(&mut self) -> Option<crate::Command> {
		let message = self.polls.voters.as_ref()?.message;
		self.readable_poll_voters_source(message)?;
		let voters = self.polls.voters.as_mut()?;
		if voters.loading || voters.exhausted || voters.users.len() >= MAX_REACTION_USERS {
			return None;
		}
		voters.loading = true;
		voters.error = None;
		self.polls.sequence = self.polls.sequence.wrapping_add(1);
		voters.request = self.polls.sequence;
		Some(crate::Command::PollVoters(VotersRequest {
			channel: voters.channel,
			message: voters.message,
			answer: voters.answer,
			after: voters.users.last().map(|user| user.id),
			request: voters.request,
		}))
	}
	pub fn close_poll_voters(&mut self) {
		self.polls.voters = None;
	}
	pub(crate) fn apply_poll_voters(&mut self, page: VotersPage) -> Result<(), &'static str> {
		let Some(voters) = &mut self.polls.voters else {
			return Ok(());
		};
		if voters.channel != page.channel
			|| voters.message != page.message
			|| voters.answer != page.answer
			|| voters.request != page.request
		{
			return Ok(());
		}
		voters.loading = false;
		match page.result {
			Ok(users) => {
				if users.len() > REACTION_USER_PAGE || users.iter().any(|user| user.id.0 == 0) {
					// Returning an error here would clear the conversation's history.
					voters.error = Some(Failure::Protocol.label());
					return Ok(());
				}
				let end = merge_user_page(&mut voters.users, &mut voters.bytes, users);
				voters.exhausted |= end != PageEnd::More;
				voters.limited |= end == PageEnd::Limit;
			}
			Err(failure) => {
				// An oversized reply fails only this read. The label of `Capacity` would
				// claim that the connection stopped.
				voters.error = Some(match failure {
					Failure::Capacity => Failure::Protocol.label(),
					other => other.label(),
				});
				if failure.ends_session() && failure != Failure::Capacity {
					self.fail(failure);
				}
			}
		}
		Ok(())
	}
	pub fn prepare_poll(&mut self, message: Option<Id>, action: Action) -> Option<crate::Command> {
		let channel = self.selected?;
		if self.polls.pending.is_some() {
			self.status = "Wait for the current poll action";
			return None;
		}
		let valid = match &action {
			Action::Create(create) => {
				message.is_none() && create.valid() && self.can_create_poll(channel)
			}
			_ => {
				let source = self.timeline.get(message?)?;
				let poll = source.poll.as_ref()?;
				if poll.layout != 1
					|| source.channel != channel
					|| source.forwarded
					|| source.ephemeral
					|| self.timeline.is_deleted(source.id)
				{
					return None;
				}
				match &action {
					Action::Vote(answers) => {
						self.can_vote_poll(source)
							&& answers.len() <= model::polls::MAX_ANSWERS
							&& (poll.multiselect || answers.len() <= 1)
							&& answers.iter().enumerate().all(|(i, id)| {
								poll.answers.iter().any(|a| a.id == *id)
									&& !answers[..i].contains(id)
							})
					}
					Action::End => {
						self.can_vote_poll(source)
							&& self.user.as_ref().is_some_and(|u| u.id == source.author.id)
					}
					Action::Read => {
						self.auth == AuthState::Authenticated
							&& self.gateway_connected
							&& self.can_read_history(channel)
					}
					Action::Create(_) => false,
				}
			}
		};
		if !valid {
			self.status = "Poll action is unavailable with the current permissions or poll state";
			return None;
		}
		self.polls.sequence = self.polls.sequence.wrapping_add(1);
		let request = self.polls.sequence;
		self.polls.pending = Some((channel, message, request));
		self.polls.revision = message.and_then(|id| self.timeline.get(id).map(|m| m.revision));
		self.polls.error = None;
		self.send_sequence = self.send_sequence.wrapping_add(1);
		let nonce = crate::fingerprint::nonce(now_ms() as u128, self.send_sequence);
		Some(crate::Command::Polls(Request {
			channel,
			message,
			request,
			nonce,
			action,
		}))
	}
	pub(crate) fn apply_poll(&mut self, event: Event) -> Result<(), &'static str> {
		match event {
			Event::Result {
				channel,
				message,
				request,
				result,
			} => {
				if self.polls.pending != Some((channel, message, request)) {
					return Ok(());
				}
				self.polls.pending = None;
				match result {
					Ok(updated)
						if updated.channel == channel
							&& message.is_none_or(|id| id == updated.id)
							&& updated.poll.is_some()
							&& session_cache::Timeline::valid_message(&updated) =>
					{
						let updated = *updated;
						self.resident.remove(channel);
						if message.is_none() {
							self.polls.created = self.polls.created.wrapping_add(1);
							self.apply(crate::Envelope {
								generation: self.generation,
								event: crate::Event::Message(updated),
							});
						} else if self.selected == Some(channel)
							&& self.can_read_history(channel)
							&& self.timeline.get(updated.id).is_some_and(|m| {
								Some(m.revision) == self.polls.revision
									|| updated.poll.as_ref().is_some_and(|p| p.finalized)
							}) {
							// Later Gateway mutations win unless this is the finalized tally.
							let mut patch = crate::message_actions::content_patch(
								channel,
								updated.id,
								String::new(),
							);
							patch.content = Patch::Absent;
							patch.poll = Patch::Value(updated.poll);
							patch.extra_content.poll = Patch::Value(true);
							self.timeline.patch(patch)?;
							self.revision += 1;
						}
					}
					result => {
						let failure = result.err().unwrap_or(Failure::Protocol);
						if failure.ends_session() {
							self.fail(failure);
						}
						self.polls.error = Some(
							if matches!(failure, Failure::Network | Failure::Ambiguous) {
								"Poll action could not be confirmed. Refresh before trying again."
							} else {
								"Poll action failed. Check permissions and refresh the conversation."
							},
						);
						self.status = self.polls.error.unwrap();
					}
				}
			}
			Event::Vote {
				channel,
				message,
				user,
				answer,
				add,
			} => {
				self.resident.remove(channel);
				let own = self.user.as_ref().is_some_and(|u| u.id == user);
				// A thread's starter lives in the parent channel, which is never the open one.
				self.vote_thread_starter(channel, message, answer, own, add);
				if self.selected != Some(channel) || !self.can_read_history(channel) {
					return Ok(());
				}
				let Some(source) = self.timeline.get(message) else {
					return Ok(());
				};
				let Some(poll) = voted_poll(source, answer, own, add) else {
					return Ok(());
				};
				let mut patch =
					crate::message_actions::content_patch(channel, message, String::new());
				patch.content = Patch::Absent;
				patch.poll = Patch::Value(Some(poll));
				self.timeline.patch(patch)?;
				self.revision += 1;
			}
		}
		Ok(())
	}
}

/// The poll of `message` after one live vote, or `None` when the vote changes nothing.
pub(crate) fn voted_poll(
	message: &Message,
	answer: u32,
	own: bool,
	add: bool,
) -> Option<Box<model::polls::Poll>> {
	let mut poll = message
		.poll
		.clone()
		.filter(|p| p.layout == 1 && !message.forwarded && p.results_known && !p.finalized)?;
	let option = poll.answers.iter_mut().find(|a| a.id == answer)?;
	// An own vote already counted arrives again as its Gateway echo.
	if own && option.me == add {
		return None;
	}
	option.votes = if add {
		option.votes.saturating_add(1)
	} else {
		option.votes.saturating_sub(1)
	};
	if own {
		option.me = add;
	}
	Some(poll)
}

#[cfg(test)]
mod tests {
	use super::*;
	use model::{Channel, polls::Media};

	#[test]
	fn poll_voters_are_paged_deduplicated_and_stale_safe() {
		let mut message = crate::tests::message(10);
		let channel = message.channel;
		let id = message.id;
		let mut poll = Create {
			question: "Synthetic?".into(),
			answers: ["Yes", "No"]
				.into_iter()
				.map(|text| Media {
					text: text.into(),
					emoji: None,
				})
				.collect(),
			duration: 24,
			multiselect: false,
		}
		.fixture(now_ms());
		poll.results_known = true;
		poll.answers[0].votes = 101;
		poll.answers[1].votes = 1;
		message.poll = Some(Box::new(poll));
		let mut state = State {
			selected: Some(channel),
			user: Some(message.author.clone()),
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: channel,
				guild: None,
				parent_id: None,
				kind: 1,
				name: "Synthetic".into(),
				position: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				obfuscated: false,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			gateway_connected: true,
			auth: AuthState::Authenticated,
			freshness: Freshness::Fresh,
			..State::default()
		};
		let mut preview = message.clone();
		preview.poll.as_mut().unwrap().layout = 9;
		state.timeline.insert(preview, false, false).unwrap();
		assert!(state.request_poll_voters(id, 1).is_none());
		assert!(
			state
				.prepare_poll(Some(id), Action::Vote(vec![1]))
				.is_none()
		);
		assert!(state.prepare_poll(Some(id), Action::End).is_none());
		state.timeline.insert(message, true, false).unwrap();
		let user = |id| User {
			username: None,
			primary_guild: None,
			cosmetics: None,
			id: Id(id),
			name: format!("User {id}"),
			avatar: None,
			discriminator: 0,
			kind: Default::default(),
			webhook: false,
		};
		let page = |answer, request, users| VotersPage {
			channel,
			message: id,
			answer,
			request,
			result: Ok(users),
		};
		let Some(crate::Command::PollVoters(first)) = state.request_poll_voters(id, 1) else {
			panic!("no voters request for the chosen answer")
		};
		assert_eq!(
			(first.channel, first.message, first.answer, first.after),
			(channel, id, 1, None)
		);
		state
			.apply_poll_voters(page(1, first.request, (1..=100).map(user).collect()))
			.unwrap();
		// A later page needs the same live, readable conversation as the first.
		state.freshness = Freshness::Stale;
		assert!(state.next_poll_voters_page().is_none());
		state.freshness = Freshness::Fresh;
		let Some(crate::Command::PollVoters(second)) = state.next_poll_voters_page() else {
			panic!("a full page did not offer the next one")
		};
		assert_eq!(second.after, Some(Id(100)));
		state
			.apply_poll_voters(page(1, second.request, vec![user(100), user(101)]))
			.unwrap();
		let voters = state.polls.voters.as_ref().unwrap();
		assert_eq!(voters.users.len(), 101);
		assert!(voters.exhausted && !voters.loading);
		assert!(state.request_poll_voters(id, 2).is_some());
		state
			.apply_poll_voters(page(1, second.request, vec![user(500)]))
			.unwrap();
		let voters = state.polls.voters.as_ref().unwrap();
		assert_eq!(voters.answer, 2);
		assert!(voters.users.is_empty() && voters.loading);
		// Reading voters must never hold the slot that voting needs.
		assert!(state.polls.pending.is_none());
		// An oversized reply leaves the session and the dialog open for a retry.
		let Some(crate::Command::PollVoters(third)) = state.request_poll_voters(id, 1) else {
			panic!("no voters request after switching back")
		};
		state
			.apply_poll_voters(VotersPage {
				result: Err(Failure::Capacity),
				..page(1, third.request, vec![])
			})
			.unwrap();
		assert!(state.polls.voters.as_ref().unwrap().error.is_some());
		assert!(state.next_poll_voters_page().is_some());
		state.polls.reset();
		assert!(state.polls.voters.is_none());
	}

	#[test]
	fn poll_voters_need_history_access_and_stop_at_the_item_cap() {
		let mut message = crate::tests::message(10);
		let channel = message.channel;
		let id = message.id;
		let mut poll = Create {
			question: "Synthetic?".into(),
			answers: ["Yes", "No"]
				.into_iter()
				.map(|text| Media {
					text: text.into(),
					emoji: None,
				})
				.collect(),
			duration: 24,
			multiselect: false,
		}
		.fixture(now_ms());
		poll.answers[0].votes = 2_000;
		message.poll = Some(Box::new(poll));
		let mut state = State {
			selected: Some(channel),
			gateway_connected: true,
			auth: AuthState::Authenticated,
			freshness: Freshness::Fresh,
			..State::default()
		};
		state
			.timeline
			.insert(message.clone(), false, false)
			.unwrap();
		// Without the channel there is no proof of history access.
		assert!(state.request_poll_voters(id, 1).is_none());
		state.channels = vec![Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: channel,
			guild: None,
			parent_id: None,
			kind: 1,
			name: "Synthetic".into(),
			position: 0,
			recipients: vec![],
			last_message: None,
			icon: None,
			obfuscated: false,
			member_list_id: None,
			tags: None,
			message_count: None,
			owner: None,
		}];
		let mut command = state.request_poll_voters(id, 1);
		let mut next = 1;
		while let Some(crate::Command::PollVoters(request)) = command {
			let users = (next..next + 100)
				.map(|id| User {
					id: Id(id),
					..message.author.clone()
				})
				.collect();
			next += 100;
			state
				.apply_poll_voters(VotersPage {
					channel,
					message: request.message,
					answer: request.answer,
					request: request.request,
					result: Ok(users),
				})
				.unwrap();
			command = state.next_poll_voters_page();
		}
		let voters = state.polls.voters.as_ref().unwrap();
		assert_eq!(voters.users.len(), MAX_REACTION_USERS);
		assert!(voters.exhausted && voters.limited);
		// The byte budget covers what the list really holds, spare slots included.
		let heap: usize = voters.users.iter().map(User::heap_bytes).sum();
		assert!(
			voters.users.capacity() * std::mem::size_of::<User>() + heap
				<= crate::reactions::MAX_REACTION_USER_BYTES
		);
		// A short last page that exactly fills the list leaves nobody out; one more does.
		let (mut users, mut bytes) = (voters.users[..950].to_vec(), 0);
		let last = voters.users[950..].to_vec();
		assert!(merge_user_page(&mut users, &mut bytes, last) == PageEnd::Everyone);
		let extra = User {
			id: Id(next),
			..message.author.clone()
		};
		assert!(merge_user_page(&mut users, &mut bytes, vec![extra]) == PageEnd::Limit);
	}

	fn apply(state: &mut State, event: crate::Event) {
		state.apply(crate::Envelope {
			generation: state.generation,
			event,
		})
	}

	#[test]
	fn a_malformed_voter_page_fails_only_its_own_list() {
		let message = crate::tests::message(10);
		let (channel, id) = (message.channel, message.id);
		let user = |id| User {
			id: Id(id),
			..message.author.clone()
		};
		for users in [(1..=101).map(user).collect::<Vec<_>>(), vec![user(0)]] {
			let mut state = State {
				selected: Some(channel),
				gateway_connected: true,
				auth: AuthState::Authenticated,
				freshness: Freshness::Fresh,
				..State::default()
			};
			state
				.timeline
				.insert(message.clone(), false, false)
				.unwrap();
			state.polls.voters = Some(Voters {
				channel,
				message: id,
				answer: 1,
				users: vec![],
				loading: true,
				exhausted: false,
				limited: false,
				error: None,
				bytes: 0,
				request: 1,
			});
			let page = VotersPage {
				channel,
				message: id,
				answer: 1,
				request: 1,
				result: Ok(users),
			};
			apply(&mut state, crate::Event::PollVoters(page));
			assert!(state.timeline.get(id).is_some());
			assert_eq!(state.freshness, Freshness::Fresh);
			let voters = state.polls.voters.as_ref().unwrap();
			assert!(voters.error.is_some() && voters.users.is_empty() && !voters.loading);
		}
	}

	#[test]
	fn an_open_voter_list_is_dropped_with_its_poll_message_or_conversation() {
		let mut message = crate::tests::message(10);
		let channel = message.channel;
		let id = message.id;
		let mut poll = Create {
			question: "Synthetic?".into(),
			answers: ["Yes", "No"]
				.into_iter()
				.map(|text| Media {
					text: text.into(),
					emoji: None,
				})
				.collect(),
			duration: 24,
			multiselect: false,
		}
		.fixture(now_ms());
		poll.answers[0].votes = 1;
		message.poll = Some(Box::new(poll));
		type Leave = fn(&mut State, Id, Id);
		let cases: [(&str, Leave); 8] = [
			("delete", |state, channel, id| {
				apply(state, crate::Event::Delete { channel, id })
			}),
			("bulk delete", |state, channel, id| {
				let ids = vec![id];
				apply(state, crate::Event::DeleteBulk { channel, ids })
			}),
			("channel removed", |state, channel, _| {
				apply(state, crate::Event::Unavailable(channel))
			}),
			("history access lost", |state, _, _| {
				let previous = state.permission_access();
				state.channels.clear();
				state.reconcile_permissions(previous);
			}),
			("home", |state, _, _| state.open_home()),
			("leave", |state, _, _| state.leave_conversation()),
			("arrived home", |state, _, _| state.arrived_home()),
			("back to home", |state, channel, _| {
				state.record(crate::trail::Place::Channel(channel));
				assert!(state.navigate_back().is_some());
			}),
		];
		for (name, leave) in cases {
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
					name: "Synthetic".into(),
					position: 0,
					recipients: vec![],
					last_message: None,
					icon: None,
					obfuscated: false,
					member_list_id: None,
					tags: None,
					message_count: None,
					owner: None,
				}],
				gateway_connected: true,
				auth: AuthState::Authenticated,
				freshness: Freshness::Fresh,
				..State::default()
			};
			state
				.timeline
				.insert(message.clone(), false, false)
				.unwrap();
			let Some(crate::Command::PollVoters(read)) = state.request_poll_voters(id, 1) else {
				panic!("{name}: no voters request")
			};
			leave(&mut state, channel, id);
			assert!(state.polls.voters.is_none(), "{name}");
			let page = VotersPage {
				channel,
				message: id,
				answer: 1,
				request: read.request,
				result: Ok(vec![message.author.clone()]),
			};
			apply(&mut state, crate::Event::PollVoters(page));
			assert!(state.polls.voters.is_none(), "{name}: late page");
		}
	}
}
