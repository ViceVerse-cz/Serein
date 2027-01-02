//! Filter frequent unrelated events out of expensive navigation cache keys.
//!
//! Keys still advance for every unclassified event and every local revision change.
//! This conservative fallback keeps new event kinds and existing local mutation paths safe.
use crate::{Event, State};
use model::Id;
use std::collections::VecDeque;

/// Servers with new messages that a rail cache can catch up on; one further behind rescans.
const RAIL_LOG: usize = 64;

#[derive(Default)]
pub(super) struct Revisions {
	catalog_skipped: u64,
	channels_skipped: u64,
	labels_skipped: u64,
	rail_skipped: u64,
	/// Servers whose badges a message may have changed, newest last, and how many were logged.
	rail_guilds: VecDeque<Id>,
	rail_logged: u64,
	voice: u64,
	category_activity: u64,
}

impl State {
	fn filtered_revision(&self, skipped: u64) -> u64 {
		self.revision
			.wrapping_sub(skipped)
			.wrapping_add(self.navigation_index.invalidations.get())
	}

	/// Guild/emoji catalog and folder rows; unrelated message traffic reuses these caches.
	pub fn catalog_revision(&self) -> u64 {
		self.filtered_revision(self.navigation_index.view_revisions.catalog_skipped)
	}

	/// Sidebar row membership/order, including DM recency and voice participants.
	pub fn channel_list_revision(&self) -> u64 {
		self.filtered_revision(self.navigation_index.view_revisions.channels_skipped)
	}

	/// Ordinary message events that changed the unread visibility of a category child.
	pub fn category_activity_revision(&self) -> u64 {
		self.navigation_index.view_revisions.category_activity
	}

	pub(super) fn category_message_unread(&self, channel: Id) -> Option<bool> {
		let channel = self.channel(channel)?;
		(channel.guild.is_some() && channel.parent_id.is_some() && matches!(channel.kind, 0 | 5))
			.then(|| {
				self.channel_unread(channel) == Some(true) || self.unread_count(channel.id) > 0
			})
	}

	pub(super) fn refresh_category_activity(&mut self, channel: Id, before: bool) {
		if self.category_message_unread(channel) != Some(before) {
			let revision = &mut self.navigation_index.view_revisions.category_activity;
			*revision = revision.wrapping_add(1);
		}
	}

	/// Channel and role names used by timeline mentions.
	pub fn channel_labels_revision(&self) -> u64 {
		self.filtered_revision(self.navigation_index.view_revisions.labels_skipped)
	}

	/// Notification rail membership and unread/mention badges. A message in a server or a voice
	/// roster change does not advance it: see `rail_guilds_since` and `rail_voice_revision`.
	pub fn rail_revision(&self) -> u64 {
		self.filtered_revision(self.navigation_index.view_revisions.rail_skipped)
	}

	/// Position in the log of servers that received messages.
	pub fn rail_log(&self) -> u64 {
		self.navigation_index.view_revisions.rail_logged
	}

	/// Servers that received messages since `position`, sorted; `None` once the log dropped some.
	pub fn rail_guilds_since(&self, position: u64) -> Option<Vec<Id>> {
		let revisions = &self.navigation_index.view_revisions;
		let missed = usize::try_from(revisions.rail_logged.checked_sub(position)?).ok()?;
		let start = revisions.rail_guilds.len().checked_sub(missed)?;
		let mut guilds: Vec<_> = revisions.rail_guilds.range(start..).copied().collect();
		guilds.sort_unstable();
		guilds.dedup();
		Some(guilds)
	}

	/// Voice rosters, which only decide the rail's in-voice marks.
	pub fn rail_voice_revision(&self) -> u64 {
		self.navigation_index.view_revisions.voice
	}

	/// A badge outside the event's own server changed, so every rail badge must be read again.
	pub(super) fn refresh_rail(&mut self) {
		let revisions = &mut self.navigation_index.view_revisions;
		revisions.rail_skipped = revisions.rail_skipped.wrapping_sub(1);
	}

	pub(super) fn filter_view_revisions(&mut self, event: &Event) {
		// A thread message can list the thread beneath its parent, so it refreshes the rows.
		let message_guild = match event {
			Event::Message(message) => self
				.channel(message.channel)
				.and_then(|channel| Some((channel.guild?, matches!(channel.kind, 10..=12)))),
			_ => None,
		};
		let guild_message = matches!(message_guild, Some((_, false)));
		let revisions = &mut self.navigation_index.view_revisions;
		// These events cannot replace guild catalogs or channel/role labels. Message
		// arrival still changes unread badges and DM sorting; member lists affect text
		// geometry, so the timeline keeps its ordinary revision/fingerprint checks.
		if matches!(
			event,
			Event::Message(_)
				| Event::Patch(_)
				| Event::Delete { .. }
				| Event::DeleteBulk { .. }
				| Event::ReadState(_)
				| Event::Reactions(_)
				| Event::Members(_)
				| Event::Voice(_)
		) {
			revisions.catalog_skipped = revisions.catalog_skipped.wrapping_add(1);
			revisions.labels_skipped = revisions.labels_skipped.wrapping_add(1);
		}
		let metadata_unchanged = matches!(
			event,
			Event::Patch(_) | Event::Reactions(_) | Event::Members(_)
		);
		if metadata_unchanged || guild_message {
			revisions.channels_skipped = revisions.channels_skipped.wrapping_add(1);
		}
		if let Some((guild, _)) = message_guild {
			if revisions.rail_guilds.len() == RAIL_LOG {
				revisions.rail_guilds.pop_front();
			}
			revisions.rail_guilds.push_back(guild);
			revisions.rail_logged += 1;
		}
		let voice = matches!(event, Event::Voice(_));
		if voice {
			revisions.voice = revisions.voice.wrapping_add(1);
		}
		if metadata_unchanged || voice || message_guild.is_some() {
			revisions.rail_skipped = revisions.rail_skipped.wrapping_add(1);
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::Envelope;
	use model::{Channel, Id};

	fn keys(state: &State) -> [u64; 4] {
		[
			state.catalog_revision(),
			state.channel_list_revision(),
			state.channel_labels_revision(),
			state.rail_revision(),
		]
	}

	#[test]
	fn message_churn_preserves_catalogs_and_guild_rows_but_updates_dm_order_and_badges() {
		let mut state = State {
			channels: vec![Channel {
				user_limit: None,
				bitrate: None,
				topic: None,
				slowmode: 0,
				id: Id(1),
				guild: Some(Id(10)),
				parent_id: None,
				position: 0,
				name: "Synthetic".into(),
				kind: 0,
				recipients: vec![],
				last_message: None,
				icon: None,
				obfuscated: false,
				member_list_id: None,
				tags: None,
				message_count: None,
				owner: None,
			}],
			..State::default()
		};
		for id in 1..=10 {
			state.apply(Envelope {
				generation: state.generation,
				event: Event::Message(crate::tests::message(id)),
			});
			// Only the message's own server needs its badge read again.
			assert_eq!(keys(&state), [0; 4]);
			assert_eq!(state.rail_guilds_since(id - 1), Some(vec![Id(10)]));
		}
		assert_eq!(state.rail_guilds_since(10), Some(vec![]));
		state.channels[0].guild = None;
		state.channels[0].kind = 1;
		state.invalidate_navigation();
		let before = keys(&state);
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Message(crate::tests::message(11)),
		});
		assert_eq!(
			keys(&state),
			[before[0], before[1] + 1, before[2], before[3] + 1]
		);
		assert_eq!(state.channel(Id(1)).unwrap().last_message, Some(Id(11)));
	}

	#[test]
	fn local_changes_explicit_invalidation_and_unclassified_events_refresh_all_keys() {
		let mut state = State::default();
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Message(crate::tests::message(1)),
		});
		let mut before = keys(&state);
		state.revision += 1;
		assert_eq!(keys(&state), before.map(|key| key + 1));
		before = keys(&state);
		state.invalidate_navigation();
		assert_eq!(keys(&state), before.map(|key| key + 1));
		before = keys(&state);
		state.apply(Envelope {
			generation: state.generation,
			event: Event::Disconnected,
		});
		assert!(
			keys(&state)
				.into_iter()
				.zip(before)
				.all(|(after, before)| after > before)
		);
		before = keys(&state);
		state.apply(Envelope {
			generation: state.generation + 1,
			event: Event::Message(crate::tests::message(2)),
		});
		assert_eq!(keys(&state), before);
		state.logout();
		assert_eq!(keys(&state), [0; 4]);
	}
}
