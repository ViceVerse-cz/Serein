//! The message a thread hangs off, fetched once per selected thread and shown at its top.
use crate::{Command, Event, State, auth::AuthState, auth::Failure};
use model::{Id, Message, MessagePatch};

/// One bounded starter fetch at a time; the result belongs to exactly one thread.
#[derive(Default)]
pub struct Starter {
	/// Loaded starter message, keyed by the thread it introduces.
	pub loaded: Option<(Id, Message)>,
	pending: Option<(Id, u64)>,
	/// The last thread whose starter could not be loaded; never retried automatically.
	failed: Option<Id>,
	/// A vote already restarted a fetch on this visit; a busy poll must not do so forever.
	revoted: bool,
	sequence: u64,
}

impl State {
	/// The parent channel and starter id of the selected thread, when it started from a message.
	fn thread_starter_target(&self) -> Option<(Id, Id)> {
		let thread = self.channel(self.selected?)?;
		if !matches!(thread.kind, 10..=12) {
			return None;
		}
		let parent = self.channel(thread.parent_id?)?;
		// Forum posts own their first message; only text/announcement threads have a starter.
		(parent.guild == thread.guild
			&& matches!(parent.kind, 0 | 5)
			&& self.can_read_history(parent.id))
		.then_some((parent.id, thread.id))
	}
	/// Starter message of the selected thread, once loaded.
	pub fn thread_starter(&self) -> Option<&Message> {
		let (_, thread) = self.thread_starter_target()?;
		self.thread_starter
			.loaded
			.as_ref()
			.filter(|(id, _)| *id == thread)
			.map(|(_, message)| message)
	}
	/// Requests the selected thread's starter once; call each frame like other lazy reads.
	pub fn request_thread_starter(&mut self) -> Option<Command> {
		let (parent, thread) = self.thread_starter_target()?;
		if (!self.demo && (self.auth != AuthState::Authenticated || !self.gateway_connected))
			|| self.thread_starter.failed == Some(thread)
			|| self.thread_starter.pending.is_some()
			|| self
				.thread_starter
				.loaded
				.as_ref()
				.is_some_and(|(id, _)| *id == thread)
		{
			return None;
		}
		self.thread_starter.sequence = self.thread_starter.sequence.wrapping_add(1);
		let request = self.thread_starter.sequence;
		self.thread_starter.pending = Some((thread, request));
		Some(Command::ThreadStarter {
			thread,
			parent,
			request,
		})
	}
	pub(crate) fn apply_thread_starter(
		&mut self,
		thread: Id,
		request: u64,
		result: Result<Message, Failure>,
	) {
		if self.thread_starter.pending != Some((thread, request)) {
			return;
		}
		self.thread_starter.pending = None;
		match result {
			Ok(message)
				if message.id == thread
					&& self
						.channel(thread)
						.is_some_and(|c| c.parent_id == Some(message.channel))
					&& message.bytes() <= crate::MAX_EVENT_BYTES =>
			{
				self.thread_starter.loaded = Some((thread, message));
				self.revision += 1;
			}
			Err(failure) if failure.ends_session() && failure != Failure::Capacity => {
				self.fail(failure);
			}
			_ => self.thread_starter.failed = Some(thread),
		}
	}
	/// Keeps the copy in step with its message. That lives in the parent channel, so no open
	/// timeline applies these changes to it.
	pub(crate) fn observe_thread_starter(&mut self, event: &Event) {
		match event {
			Event::Patch(patch) => self.patch_thread_starter(patch),
			Event::Delete { channel, id } => self.delete_thread_starter(*channel, *id),
			Event::DeleteBulk { channel, ids } if ids.len() <= 100 => {
				for id in ids {
					self.delete_thread_starter(*channel, *id);
				}
			}
			_ => {}
		}
	}
	/// Whether `id` in `channel` started the open thread; the two share the ID. Only the open
	/// thread has starter state.
	fn starts_open_thread(&self, channel: Id, id: Id) -> bool {
		self.selected == Some(id)
			&& self
				.channel(id)
				.is_some_and(|thread| thread.parent_id == Some(channel))
	}
	fn patch_thread_starter(&mut self, patch: &MessagePatch) {
		if !self.starts_open_thread(patch.channel, patch.id) {
			return;
		}
		// A fetch in flight may have read the message before this change, so ask again.
		if self
			.thread_starter
			.pending
			.is_some_and(|(thread, _)| thread == patch.id)
		{
			self.thread_starter.pending = None;
		}
		let Some((_, message)) = self
			.thread_starter
			.loaded
			.as_mut()
			.filter(|(thread, _)| *thread == patch.id)
		else {
			return;
		};
		let mut updated = message.clone();
		session_cache::apply_patch(&mut updated, patch);
		if updated.bytes() <= crate::MAX_EVENT_BYTES
			&& session_cache::Timeline::valid_message(&updated)
		{
			*message = updated;
		} else {
			self.thread_starter.loaded = None;
		}
		self.revision += 1;
	}
	fn delete_thread_starter(&mut self, channel: Id, id: Id) {
		if !self.starts_open_thread(channel, id) {
			return;
		}
		let starter = &mut self.thread_starter;
		starter.pending = starter.pending.filter(|(thread, _)| *thread != id);
		if starter
			.loaded
			.as_ref()
			.is_some_and(|(thread, _)| *thread == id)
		{
			starter.loaded = None;
		}
		starter.failed = Some(id);
		self.revision += 1;
	}
	/// Counts a live vote on the shown starter, which needs history access to the parent.
	pub(crate) fn vote_thread_starter(
		&mut self,
		channel: Id,
		message: Id,
		answer: u32,
		own: bool,
		add: bool,
	) {
		// A fetch in flight may have read the poll before this vote, so ask again.
		if !self.thread_starter.revoted
			&& self.starts_open_thread(channel, message)
			&& self.thread_starter.pending.take().is_some()
		{
			self.thread_starter.revoted = true;
			self.revision += 1;
		}
		let Some(poll) = self
			.thread_starter()
			.filter(|starter| starter.channel == channel && starter.id == message)
			.and_then(|starter| crate::polls::voted_poll(starter, answer, own, add))
		else {
			return;
		};
		if let Some((_, starter)) = &mut self.thread_starter.loaded {
			starter.poll = Some(poll);
			starter.revision += 1;
			self.revision += 1;
		}
	}
	/// Forget everything about starters; navigation or session changes make them stale.
	pub(crate) fn reset_thread_starter(&mut self) {
		self.thread_starter = Starter {
			sequence: self.thread_starter.sequence,
			..Starter::default()
		};
	}
}
