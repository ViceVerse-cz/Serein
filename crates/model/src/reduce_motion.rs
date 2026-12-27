use serde::{Deserialize, Serialize};

/// Whether the interface leaves out sliding, growing and fading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReduceMotion {
	/// Whatever the operating system's accessibility setting says.
	#[default]
	System,
	On,
	Off,
}

impl ReduceMotion {
	/// Every choice, in settings order.
	pub const ALL: [Self; 3] = [Self::System, Self::On, Self::Off];

	/// Position in [`Self::ALL`], for segmented settings controls.
	pub fn index(self) -> usize {
		self as usize
	}

	/// The choice at a segmented-control index; anything else leaves the setting unchanged.
	pub fn from_index(index: usize) -> Option<Self> {
		Self::ALL.get(index).copied()
	}
}
