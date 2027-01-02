//! The Message Requests page: pending and spam-folder conversations, and the message that opened
//! each one.
//!
//! The gateway names the requests but carries no message body, so opening the page reads their
//! first messages in one bounded batch, as the official client does. Nothing here marks a
//! conversation read, so the sender learns nothing until the request is accepted.
use crate::{Command, State, auth::AuthState, auth::Failure};
use model::{Id, Message};
use std::{
	collections::{BTreeMap, BTreeSet},
	time::{Duration, Instant},
};

/// Requests one read may name; the service's own limit.
pub const MAX_BATCH: usize = 25;
/// Requests whose messages one session reads; the rest show without a preview.
const MAX_PREVIEWS: usize = 100;
const MAX_MESSAGE_BYTES: usize = 64 * 1024;
const MAX_BYTES: usize = 512 * 1024;
/// Longer than the REST timeout, and the pause after a failed read.
const RETRY: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct Previews {
	/// Requests already read; `None` when the service had no usable message.
	entries: BTreeMap<Id, Option<Box<Message>>>,
	/// No new read starts before this, so a lost or failed one is not repeated every frame.
	hold: Option<Instant>,
	sequence: u64,
}

impl Previews {
	fn bytes(&self) -> usize {
		self.entries
			.values()
			.flatten()
			.map(|message| message.bytes())
			.sum()
	}
}

impl State {
	/// Pending requests, or the spam folder, newest first.
	pub fn message_request_inbox(&self, spam: bool) -> Vec<Id> {
		let mut inbox: Vec<_> = self
			.channels
			.iter()
			.filter(|channel| {
				channel.guild.is_none()
					&& if spam {
						self.spam_direct(channel.id)
					} else {
						self.message_request(channel.id)
					}
			})
			.collect();
		inbox.sort_unstable_by_key(|channel| {
			std::cmp::Reverse((self.channel_activity(channel), channel.id))
		});
		inbox.into_iter().map(|channel| channel.id).collect()
	}
	/// The message that opened a request, once read.
	pub fn message_request_preview(&self, channel: Id) -> Option<&Message> {
		self.message_requests.entries.get(&channel)?.as_deref()
	}
	/// Reads the opening messages of listed requests that have none yet, one batch at a time.
	pub fn request_message_request_previews(&mut self, now: Instant) -> Option<Command> {
		if self.demo || self.auth != AuthState::Authenticated || !self.gateway_connected {
			return None;
		}
		if self.message_requests.hold.is_some_and(|until| now < until) {
			return None;
		}
		let inbox: BTreeSet<_> = self
			.message_request_inbox(false)
			.into_iter()
			.chain(self.message_request_inbox(true))
			.collect();
		let previews = &mut self.message_requests;
		previews
			.entries
			.retain(|channel, _| inbox.contains(channel));
		let room = MAX_PREVIEWS.saturating_sub(previews.entries.len());
		let channels: Vec<_> = inbox
			.into_iter()
			.filter(|channel| !previews.entries.contains_key(channel))
			.take(MAX_BATCH.min(room))
			.collect();
		if channels.is_empty() {
			return None;
		}
		previews.sequence = previews.sequence.wrapping_add(1);
		previews.hold = Some(now + RETRY);
		Some(Command::MessageRequestPreviews {
			channels,
			request: previews.sequence,
		})
	}
	pub(crate) fn apply_message_request_previews(
		&mut self,
		channels: &[Id],
		request: u64,
		result: Result<Vec<Message>, Failure>,
	) {
		if self.message_requests.sequence != request {
			return;
		}
		match result {
			Ok(messages) => {
				let previews = &mut self.message_requests;
				previews.hold = None;
				// A request the service left out has nothing to show; it is not read again.
				previews
					.entries
					.extend(channels.iter().map(|channel| (*channel, None)));
				for message in messages {
					if channels.contains(&message.channel)
						&& message.bytes() <= MAX_MESSAGE_BYTES
						&& previews.bytes() + message.bytes() <= MAX_BYTES
					{
						previews
							.entries
							.insert(message.channel, Some(Box::new(message)));
					}
				}
				self.revision += 1;
			}
			Err(failure) if failure.ends_session() && failure != Failure::Capacity => {
				self.fail(failure);
			}
			Err(_) => {}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Envelope, Event, user_actions::Event as Social};
	use model::{Channel, User};

	fn direct(id: u64) -> Channel {
		Channel {
			id: Id(id),
			guild: None,
			parent_id: None,
			position: 0,
			name: String::new(),
			kind: 1,
			recipients: vec![User {
				id: Id(id + 10_000),
				name: "Sender".into(),
				avatar: None,
				webhook: false,
				kind: Default::default(),
				discriminator: 0,
				username: None,
				primary_guild: None,
				cosmetics: None,
			}],
			last_message: Some(Id(id << 22)),
			icon: None,
			obfuscated: false,
			member_list_id: None,
			tags: None,
			message_count: None,
			owner: None,
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
		}
	}
	fn message(channel: u64) -> Message {
		let mut message = crate::tests::message(channel + 1_000);
		message.channel = Id(channel);
		message
	}

	#[test]
	fn previews_are_read_in_batches_and_only_kept_for_requests_that_were_asked_about() {
		let mut state = State {
			auth: AuthState::Authenticated,
			gateway_connected: true,
			channels: (1..=30).map(direct).collect(),
			..Default::default()
		};
		state.invalidate_navigation();
		for event in [
			Social::MessageRequests(Some((1..=29).map(Id).collect())),
			Social::MessageSpams(Some(vec![Id(30)])),
			Social::Friends(Some(vec![])),
			Social::Relationships(Some(vec![])),
		] {
			state.apply(Envelope {
				generation: state.generation,
				event: Event::UserAction(event),
			});
		}
		assert_eq!(state.message_request_inbox(true), [Id(30)]);
		assert_eq!(state.message_request_inbox(false)[0], Id(29));
		let now = Instant::now();
		let Some(Command::MessageRequestPreviews { channels, request }) =
			state.request_message_request_previews(now)
		else {
			panic!("the first page read")
		};
		assert_eq!(channels.len(), MAX_BATCH);
		assert!(state.request_message_request_previews(now).is_none());
		// An answer about a conversation nobody asked for is dropped.
		state.apply_message_request_previews(
			&channels,
			request,
			Ok(vec![message(1), message(30), message(77)]),
		);
		assert!(state.message_request_preview(Id(1)).is_some());
		assert!(state.message_request_preview(Id(30)).is_none());
		assert!(state.message_request_preview(Id(77)).is_none());
		let Some(Command::MessageRequestPreviews { channels, request }) =
			state.request_message_request_previews(now)
		else {
			panic!("the rest follows")
		};
		assert_eq!(channels, (26..=30).map(Id).collect::<Vec<_>>());
		// A failed read waits before it is tried again.
		state.apply_message_request_previews(&channels, request, Err(Failure::Network));
		assert!(state.request_message_request_previews(now).is_none());
		assert!(
			state
				.request_message_request_previews(now + RETRY)
				.is_some()
		);
		// Spam can be accepted or ignored like any other request.
		assert!(state.resolve_message_request(Id(30), true).is_some());
	}
}
