//! A thread's parent conversation kept on screen beside it. The parent stays a dormant window
//! (see `resident`): live messages and edits are applied to it in place, anything else marks it
//! outdated and one bounded preload replaces it.
use crate::{Apply, Command, Event, ReadingCursor, State};
use model::{Freshness, Id};
use std::time::Instant;

impl State {
	/// The text channel or forum shown beside `thread`, when the reader may read it.
	pub fn split_parent(&self, thread: Id) -> Option<Id> {
		let parent = self
			.channel(thread)
			.filter(|channel| matches!(channel.kind, 10..=12))?
			.parent_id?;
		let known = self.channel(parent)?;
		(self.can_view(parent)
			&& (self.is_forum(parent) || (known.supports_text() && self.can_read_history(parent))))
		.then_some(parent)
	}

	/// The forum whose posts are on screen: the open one, or the parent of the open post.
	pub fn open_forum(&self) -> Option<Id> {
		let selected = self.selected?;
		if self.is_forum(selected) {
			return Some(selected);
		}
		self.channel(selected)?
			.parent_id
			.filter(|parent| self.is_forum(*parent))
	}

	/// Names the conversation shown beside the open one, or none; call each frame. Returns the
	/// request for its latest page when no current window is held.
	pub fn keep_beside(&mut self, channel: Option<Id>, now: Instant) -> Option<Command> {
		self.beside = channel.filter(|id| self.selected != Some(*id));
		let channel = self.beside?;
		self.preload_conversation(None, Some(channel), now)
	}

	/// Whether [`State::with_beside`] has rows to show for `channel`.
	pub fn beside_loaded(&self, channel: Id) -> bool {
		self.resident_timeline(channel).is_some()
	}

	/// Runs `show` with `channel`'s dormant window in place of the open conversation, then puts
	/// the open one back. `show` must only read history: it may not select or load a page.
	pub fn with_beside<R>(&mut self, channel: Id, show: impl FnOnce(&mut Self) -> R) -> Option<R> {
		self.resident_timeline(channel)?;
		let (timeline, older_exhausted) = self.resident.lend(channel)?;
		let open = (
			self.selected.replace(channel),
			std::mem::replace(&mut self.timeline, timeline),
			std::mem::replace(&mut self.freshness, Freshness::Fresh),
			std::mem::replace(&mut self.older_exhausted, older_exhausted),
			std::mem::take(&mut self.history_pending),
			std::mem::take(&mut self.history_targeted),
			self.history_before.take(),
			self.search_target.take(),
			std::mem::take(&mut self.restore_scroll),
			std::mem::take(&mut self.start_jump),
			self.reply.take(),
		);
		let shown = show(self);
		let timeline = std::mem::replace(&mut self.timeline, open.1);
		self.resident.give_back(channel, timeline);
		self.selected = open.0;
		self.freshness = open.2;
		self.older_exhausted = open.3;
		self.history_pending = open.4;
		self.history_targeted = open.5;
		self.history_before = open.6;
		self.search_target = open.7;
		self.restore_scroll = open.8;
		self.start_jump = open.9;
		self.reply = open.10;
		Some(shown)
	}

	/// Makes the conversation shown beside the open one the open one. It is already on screen
	/// at its own scroll position, so no reading position is restored and no visit recorded.
	pub fn activate_beside(&mut self, channel: Id) -> Option<Command> {
		self.remember_reading(
			channel,
			ReadingCursor {
				message: None,
				inset: 0.0,
			},
		);
		match self.apply_channel(channel) {
			Apply::Opened(command) => command,
			_ => None,
		}
	}

	/// Applies `event` to the window beside the open conversation. Returns whether it was
	/// handled, so the caller does not drop that window.
	pub(crate) fn update_beside(&mut self, event: &Event) -> bool {
		let Some(beside) = self.beside else {
			return false;
		};
		let (channel, message, patch) = match event {
			Event::Message(message)
			| Event::SendResult {
				result: Ok(message),
				..
			} => (message.channel, Some(message), None),
			Event::Patch(patch) => (patch.channel, None, Some(patch)),
			Event::Edited { channel, .. }
			| Event::Reactions(
				crate::reactions::Event::Changed { channel, .. }
				| crate::reactions::Event::Delta { channel, .. }
				| crate::reactions::Event::Cleared { channel, .. }
				| crate::reactions::Event::Written { channel, .. },
			) => (*channel, None, None),
			_ => return false,
		};
		if channel != beside {
			return false;
		}
		self.preload.conversations.touch(Some(channel));
		let Some(window) = self.resident.window(channel) else {
			return false;
		};
		let applied = match (message, patch) {
			(Some(message), _) => window.insert(message.clone(), true, false).is_ok(),
			(_, Some(patch)) => window.patch(patch.clone()).is_ok(),
			_ => {
				// Reactions and rewritten rows come with the next page.
				self.resident.outdate(channel);
				self.preload.conversations.forget(channel);
				true
			}
		};
		if applied {
			self.enforce_resident_budget();
		}
		applied
	}
}

#[cfg(test)]
mod tests {
	use crate::{Command, Envelope, Event, State, auth};
	use model::{Channel, Guild, Id, Message};
	use std::time::Instant;

	fn channel(id: u64, kind: u8, parent: Option<u64>) -> Channel {
		Channel {
			user_limit: None,
			bitrate: None,
			topic: None,
			slowmode: 0,
			id: Id(id),
			guild: Some(Id(1)),
			parent_id: parent.map(Id),
			kind,
			position: 0,
			name: "Synthetic".into(),
			recipients: vec![],
			last_message: Some(Id(id * 100)),
			icon: None,
			obfuscated: false,
			member_list_id: None,
			tags: None,
			message_count: None,
			owner: None,
		}
	}
	fn message(channel: u64, id: u64) -> Message {
		Message {
			channel: Id(channel),
			..crate::tests::message(id)
		}
	}
	fn load(state: &mut State, command: Option<Command>, channel: u64) {
		let Some(Command::History { request, .. }) = command else {
			panic!("no history request for {channel}");
		};
		state.apply(Envelope {
			generation: state.generation,
			event: Event::History {
				channel: Id(channel),
				request,
				older: false,
				messages: vec![message(channel, channel * 100)],
			},
		});
	}

	#[test]
	fn the_parent_beside_a_thread_follows_live_messages_and_swaps_without_a_request() {
		let mut state = State {
			user: Some(message(1, 1).author),
			auth: auth::AuthState::Authenticated,
			gateway_connected: true,
			channels: vec![channel(2, 0, None), channel(3, 11, Some(2))],
			guilds: vec![Guild {
				premium_tier: Some(2),
				premium_subscription_count: Some(7),
				premium_progress_bar_enabled: Some(true),
				default_message_notifications: None,
				stickers: None,
				emojis: None,
				id: Id(1),
				name: "Level two".into(),
				icon: None,
				banner: None,
			}],
			..State::default()
		};
		crate::tests::grant_permissions(&mut state);
		let command = state.select(Id(2));
		load(&mut state, command, 2);
		let command = state.select(Id(3));
		load(&mut state, command, 3);
		assert_eq!(state.split_parent(Id(3)), Some(Id(2)));
		assert!(state.keep_beside(Some(Id(2)), Instant::now()).is_none());
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Message(message(2, 250)),
		});
		let rows = |state: &mut State| {
			state.with_beside(Id(2), |state| {
				assert_eq!(state.selected, Some(Id(2)));
				state.timeline.iter().map(|m| m.id.0).collect::<Vec<_>>()
			})
		};
		assert_eq!(rows(&mut state), Some(vec![200, 250]));
		assert_eq!(state.selected, Some(Id(3)));
		assert_eq!(state.timeline.iter().next().unwrap().channel, Id(3));
		assert!(state.activate_beside(Id(2)).is_none());
		assert_eq!(state.timeline.iter().count(), 2);
		// The thread is now the one beside, and other channels' windows still evict as before.
		state.keep_beside(Some(Id(3)), Instant::now());
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Delete {
				channel: Id(3),
				id: Id(300),
			},
		});
		assert_eq!(
			state.with_beside(Id(3), |state| state.timeline.iter().count()),
			Some(0)
		);
	}
}
