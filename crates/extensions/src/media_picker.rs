use serde::{Deserialize, Serialize};

pub const MAX_MEDIA_PICKER_ITEMS: usize = 200;
pub const MAX_MEDIA_PICKER_TEXT: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaPickerKind {
	Image,
	Video,
	Audio,
	File,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaPickerItem {
	pub id: String,
	pub value: String,
	pub label: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub subtitle: String,
	pub kind: MediaPickerKind,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub preview: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaPicker {
	pub items: Vec<MediaPickerItem>,
	pub send_action: String,
	pub copy_action: String,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub open_action: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub remove_action: Option<String>,
	#[serde(default)]
	pub truncated: bool,
}
