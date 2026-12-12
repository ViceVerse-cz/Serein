use serde::{Deserialize, Serialize};

/// Maximum items one composer media picker may provide.
pub const MAX_MEDIA_PICKER_ITEMS: usize = 200;
/// Maximum UTF-8 bytes in a picker item label, subtitle or id.
pub const MAX_MEDIA_PICKER_TEXT: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaPickerKind {
	Image,
	Video,
	Audio,
	File,
}

/// One saved item shown in the native composer picker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaPickerItem {
	/// Opaque plugin key returned unchanged when the item is chosen.
	pub id: String,
	/// HTTPS link inserted into the composer by a primary click.
	pub value: String,
	pub label: String,
	#[serde(default, skip_serializing_if = "String::is_empty")]
	pub subtitle: String,
	pub kind: MediaPickerKind,
	/// Discord CDN image URL for a thumbnail. Ignored for non-images and invalid hosts.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub preview: Option<String>,
}

/// Native composer picker content. The plugin supplies the items and the panel actions
/// that handle a chosen item through `values["media"] = item.id`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
