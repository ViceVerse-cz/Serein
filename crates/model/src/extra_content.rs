use crate::{Id, Patch};
use serde::{Deserialize, Serialize};

/// Validated, display-only Server Hub data. Never use the message author as a
/// substitute for a missing participant.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum HubEvent {
	Started,
	Winner(Id, Score),
	LeadChanged(Id, Option<Id>, Score),
	Song(String),
	Artist(String),
	Listener(Id),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Score {
	Minutes(u64),
	Days(u64),
	Games(u64),
}
impl HubEvent {
	pub fn bytes(&self) -> usize {
		size_of::<Self>()
			+ match self {
				Self::Song(s) | Self::Artist(s) => s.capacity(),
				_ => 0,
			}
	}
	pub fn participants(&self) -> impl Iterator<Item = Id> {
		match self {
			Self::Winner(id, _) | Self::Listener(id) => [Some(*id), None],
			Self::LeadChanged(id, other, _) => [Some(*id), *other],
			_ => [None, None],
		}
		.into_iter()
		.flatten()
	}
	pub fn valid(&self) -> bool {
		self.participants().all(|id| id.0 != 0)
			&& match self {
				Self::Song(s) | Self::Artist(s) => {
					!s.trim().is_empty() && s.len() <= 256 && !s.contains(char::is_control)
				}
				Self::LeadChanged(id, Some(other), _) => id != other,
				_ => true,
			}
	}
}

/// Presence flags plus optional typed data. No unrendered service payloads.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ExtraContent {
	pub hub: Option<Box<HubEvent>>,
	pub poll: bool,
	pub sticker_items: bool,
	pub stickers: bool,
	pub components: bool,
	pub components_v2: bool,
}
impl ExtraContent {
	pub fn any(&self) -> bool {
		self.hub.is_some() || self.bits() != 0
	}
	pub fn bits(&self) -> u8 {
		u8::from(self.poll)
			| (u8::from(self.sticker_items) << 1)
			| (u8::from(self.stickers) << 2)
			| (u8::from(self.components) << 3)
			| (u8::from(self.components_v2) << 4)
	}
	pub fn from_bits(bits: u8) -> Option<Self> {
		(bits & !31 == 0).then_some(Self {
			hub: None,
			poll: bits & 1 != 0,
			sticker_items: bits & 2 != 0,
			stickers: bits & 4 != 0,
			components: bits & 8 != 0,
			components_v2: bits & 16 != 0,
		})
	}
}

#[derive(Clone, Debug, Default)]
pub struct ExtraContentPatch {
	pub hub: Patch<Box<HubEvent>>,
	pub poll: Patch<bool>,
	pub sticker_items: Patch<bool>,
	pub stickers: Patch<bool>,
	pub components: Patch<bool>,
	pub components_v2: Patch<bool>,
}
impl ExtraContentPatch {
	pub fn apply(&self, content: &mut ExtraContent) {
		match &self.hub {
			Patch::Absent => {}
			Patch::Null => content.hub = None,
			Patch::Value(hub) => content.hub = Some(hub.clone()),
		}
		for (patch, value) in [
			(&self.poll, &mut content.poll),
			(&self.sticker_items, &mut content.sticker_items),
			(&self.stickers, &mut content.stickers),
			(&self.components, &mut content.components),
			(&self.components_v2, &mut content.components_v2),
		] {
			match patch {
				Patch::Absent => {}
				Patch::Null => *value = false,
				Patch::Value(new) => *value = *new,
			}
		}
	}
	pub fn merge(&mut self, newer: &Self) {
		if !matches!(newer.hub, Patch::Absent) {
			self.hub.clone_from(&newer.hub);
		}
		for (old, new) in [
			(&mut self.poll, &newer.poll),
			(&mut self.sticker_items, &newer.sticker_items),
			(&mut self.stickers, &newer.stickers),
			(&mut self.components, &newer.components),
			(&mut self.components_v2, &newer.components_v2),
		] {
			if !matches!(new, Patch::Absent) {
				old.clone_from(new);
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn marker_bits_round_trip_and_independent_patches_merge() {
		for bits in 0..=u8::MAX {
			let content = ExtraContent::from_bits(bits);
			if bits <= 31 {
				let content = content.unwrap();
				assert_eq!(content.bits(), bits);
				assert_eq!(content.any(), bits != 0);
			} else {
				assert!(content.is_none());
			}
		}
		let mut first = ExtraContentPatch {
			poll: Patch::Value(true),
			sticker_items: Patch::Value(true),
			components: Patch::Value(true),
			..Default::default()
		};
		first.merge(&ExtraContentPatch {
			poll: Patch::Null,
			sticker_items: Patch::Value(false),
			stickers: Patch::Value(true),
			..Default::default()
		});
		first.merge(&ExtraContentPatch::default());
		let mut content = ExtraContent::from_bits(16).unwrap();
		first.apply(&mut content);
		assert_eq!(content.bits(), 4 | 8 | 16);
	}
}
