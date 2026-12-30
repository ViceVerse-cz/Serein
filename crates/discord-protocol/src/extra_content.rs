//! Bounded presence detection, without retaining unrendered message payloads.
use serde::{
	Deserialize, Deserializer,
	de::{IgnoredAny, MapAccess, Visitor},
};
use std::fmt;

const MAX_FIELDS: usize = 64;

pub struct Object;
impl<'de> Deserialize<'de> for Object {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		struct Presence;
		impl<'de> Visitor<'de> for Presence {
			type Value = Object;
			fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
				f.write_str("a bounded content object")
			}
			fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Object, A::Error> {
				let mut count = 0;
				while map.next_key::<IgnoredAny>()?.is_some() {
					if count == MAX_FIELDS {
						return Err(serde::de::Error::custom("Content object exceeds capacity"));
					}
					map.next_value::<IgnoredAny>()?;
					count += 1;
				}
				Ok(Object)
			}
		}
		d.deserialize_map(Presence)
	}
}

// Unofficial Discord Web GUILD_SPACE_MESSAGE, modules 518782, 523154 and
// 825476 in Discord-Datamining/current.js. Unknown widgets degrade independently.
#[derive(Default)]
pub struct GuildSpace(pub Option<Box<model::HubEvent>>);
#[derive(Deserialize)]
struct Space<'a> {
	#[serde(borrow)]
	leaderboard: Option<&'a serde_json::value::RawValue>,
	#[serde(borrow)]
	music: Option<&'a serde_json::value::RawValue>,
}
#[derive(Deserialize)]
struct Leaderboard {
	event: u8,
	stat: u8,
	user_id: model::Id,
	secondary_user_id: Option<model::Id>,
	value: u64,
	secondary_value: Option<u64>,
}
#[derive(Deserialize)]
struct Music {
	event: u8,
	user_id: Option<model::Id>,
	track_title: Option<String>,
	artist_name: Option<String>,
}
impl Space<'_> {
	fn event(self) -> Option<model::HubEvent> {
		use model::{HubEvent, Score};
		let music = self.music.and_then(|raw| {
			let m = serde_json::from_str::<Music>(raw.get()).ok()?;
			match m.event {
				1 => Some(HubEvent::Song(m.track_title?)),
				2 => Some(HubEvent::Artist(m.artist_name?)),
				3 => Some(HubEvent::Listener(m.user_id?)),
				_ => None,
			}
		});
		if let Some(event) = music.filter(HubEvent::valid) {
			return Some(event);
		}
		let l = serde_json::from_str::<Leaderboard>(self.leaderboard?.get()).ok()?;
		let score = match l.stat {
			1 => Score::Minutes(l.secondary_value.filter(|v| *v > 0).unwrap_or(l.value) / 60_000),
			2 => Score::Days(l.value),
			3 => Score::Games(l.value),
			_ => return None,
		};
		match l.event {
			1 => Some(HubEvent::Winner(l.user_id, score)),
			2 => Some(HubEvent::Started),
			3 => Some(HubEvent::LeadChanged(l.user_id, l.secondary_user_id, score)),
			_ => None,
		}
	}
}
impl<'de> Deserialize<'de> for GuildSpace {
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		let raw = Box::<serde_json::value::RawValue>::deserialize(d)?;
		if raw.get().len() > 8192 {
			return Ok(Self::default());
		}
		Ok(Self(
			serde_json::from_str::<Space>(raw.get())
				.ok()
				.and_then(Space::event)
				.filter(model::HubEvent::valid)
				.map(Box::new),
		))
	}
}

#[cfg(test)]
mod tests {
	use crate::{MessageDto, PatchDto, decode};
	use model::Patch;

	fn wire(fields: &str) -> String {
		format!(
			r#"{{"id":"1","channel_id":"2","author":{{"id":"3","username":"Synthetic"}}{fields}}}"#
		)
	}

	#[test]
	fn hub_scores_use_participant_ids_and_milliseconds_and_clear_on_update() {
		let body = r#", "type":69,"guild_space_data":{"leaderboard":{"event":3,"stat":1,"user_id":"5","secondary_user_id":"4","value":23,"secondary_value":83400000}},"mentions":[{"id":"4","username":"Old"},{"id":"5","username":"New"}]"#;
		let decode_row = |fields: &str| {
			decode::<MessageDto>(wire(fields).as_bytes())
				.unwrap()
				.into_model()
		};
		let mut row = decode_row(body);
		row.content = "Additional context".into();
		assert!(row.display_text().ends_with("\nAdditional context"));
		assert_eq!(
			row.extra_content.hub.as_deref(),
			Some(&model::HubEvent::LeadChanged(
				model::Id(5),
				Some(model::Id(4)),
				model::Score::Minutes(1390)
			))
		);
		use model::{HubEvent, Id, Score};
		for (event, stat, expected) in [
			(1, 2, HubEvent::Winner(Id(5), Score::Days(23))),
			(2, 1, HubEvent::Started),
			(
				3,
				3,
				HubEvent::LeadChanged(Id(5), Some(Id(4)), Score::Games(23)),
			),
		] {
			let fields = body
				.replace(r#""event":3"#, &format!(r#""event":{event}"#))
				.replace(r#""stat":1"#, &format!(r#""stat":{stat}"#));
			assert_eq!(
				decode_row(&fields).extra_content.hub.as_deref(),
				Some(&expected)
			);
		}
		let song = r#""music":{"event":1,"track_title":"Example"}"#;
		let fields =
			format!(r#", "type":69,"guild_space_data":{{"leaderboard":{{"event":1}},{song}}}"#);
		assert_eq!(
			decode_row(&fields).extra_content.hub.as_deref(),
			Some(&HubEvent::Song("Example".into()))
		);
		for music in [r#"{"event":"bad"}"#, r#"{"event":1,"track_title":""}"#] {
			let fields = body.replace(
				r#""leaderboard":"#,
				&format!(r#""music":{music},"leaderboard":"#),
			);
			assert_eq!(decode_row(&fields).extra_content.hub, row.extra_content.hub);
		}
		let users: Vec<_> = row
			.system_message()
			.unwrap()
			.segments
			.into_iter()
			.filter_map(|s| s.user.map(|u| u.id))
			.collect();
		assert_eq!(users, [model::Id(5), model::Id(4)]);
		for bad in [
			body.replace("69", "0"),
			body.replace("\"stat\":1", "\"stat\":99"),
			body.replace("83400000", "-1"),
		] {
			assert!(decode_row(&bad).extra_content.hub.is_none());
		}
		let update = |fields: &str| {
			decode::<PatchDto>(wire(fields).as_bytes())
				.unwrap()
				.into_model()
				.extra_content
		};
		let oversized = body.replace(
			r#""event":3"#,
			&format!(r#""event":3,"extra":"{}""#, "a".repeat(8192)),
		);
		update(&oversized).apply(&mut row.extra_content);
		assert!(row.system_message().is_none());
		update(body).apply(&mut row.extra_content);
		update("").apply(&mut row.extra_content);
		assert!(row.system_message().is_some());
		update(r#", "guild_space_data":null"#).apply(&mut row.extra_content);
		assert!(row.system_message().is_none());
	}
	#[test]
	fn normal_messages_retain_presence_without_retaining_payloads() {
		for (fields, bits) in [
			("", 0),
			(r#", "poll":{}"#, 1),
			(
				r#", "sticker_items":[{"id":"4","name":"Wave","format_type":1}]"#,
				2,
			),
			(
				r#", "stickers":[{"id":"5","name":"Synthetic","format_type":1}]"#,
				4,
			),
			(
				r#", "components":[{"type":1,"components":[{"type":2}]}]"#,
				8,
			),
			(r#", "flags":32768"#, 16),
			(
				r#", "poll":null,"sticker_items":[],"stickers":null,"components":[]"#,
				0,
			),
		] {
			let message = decode::<MessageDto>(wire(fields).as_bytes())
				.unwrap()
				.into_model();
			assert!(!message.unsupported);
			assert_eq!(message.extra_content.bits(), bits);
			assert!(message.content.is_empty());
		}
		let short = decode::<MessageDto>(wire(r#", "poll":{}"#).as_bytes())
			.unwrap()
			.into_model();
		let fields = format!(
			r#", "poll":{{"question":{{"text":"{}"}}}}"#,
			"x".repeat(64 * 1024)
		);
		let large = decode::<MessageDto>(wire(&fields).as_bytes())
			.unwrap()
			.into_model();
		assert_eq!(short.bytes(), large.bytes());
		let system = decode::<MessageDto>(wire(r#", "type":7,"poll":{},"flags":32772"#).as_bytes())
			.unwrap()
			.into_model();
		assert!(system.unsupported);
		assert!(system.embeds_suppressed);
		assert_eq!(system.extra_content.bits(), 17);
	}

	#[test]
	fn field_patches_preserve_absence_and_clear_only_explicit_sources() {
		let mut message = decode::<MessageDto>(
			wire(
				r#", "poll":{},"sticker_items":[{"id":"4","name":"Wave","format_type":1}],"stickers":[{"id":"5","name":"Synthetic","format_type":1}],"components":[{}],"flags":32772"#,
			)
			.as_bytes(),
		)
		.unwrap()
		.into_model();
		let first =
			decode::<PatchDto>(wire(r#", "poll":null,"components":[],"flags":4"#).as_bytes())
				.unwrap()
				.into_model();
		assert!(matches!(first.extra_content.poll, Patch::Null));
		assert!(matches!(first.extra_content.sticker_items, Patch::Absent));
		assert!(matches!(
			first.extra_content.components,
			Patch::Value(false)
		));
		assert!(matches!(first.embeds_suppressed, Patch::Value(true)));
		first.extra_content.apply(&mut message.extra_content);
		assert_eq!(message.extra_content.bits(), 2 | 4);
		let mut pending = first.extra_content;
		let second =
			decode::<PatchDto>(wire(r#", "poll":{},"sticker_items":null,"flags":null"#).as_bytes())
				.unwrap()
				.into_model();
		assert!(matches!(second.extra_content.components_v2, Patch::Null));
		assert!(matches!(second.embeds_suppressed, Patch::Null));
		pending.merge(&second.extra_content);
		let unrelated = decode::<PatchDto>(wire(r#", "content":"changed""#).as_bytes())
			.unwrap()
			.into_model();
		assert!(matches!(
			unrelated.extra_content.components_v2,
			Patch::Absent
		));
		pending.merge(&unrelated.extra_content);
		pending.apply(&mut message.extra_content);
		assert_eq!(message.extra_content.bits(), 1 | 4);
	}

	#[test]
	fn malformed_shapes_and_local_wire_limits_are_rejected() {
		for fields in [
			r#", "poll":[]"#,
			r#", "poll":true"#,
			r#", "components":{}"#,
			r#", "components":[null]"#,
			r#", "stickers":["payload"]"#,
			r#", "sticker_items":1"#,
		] {
			let bytes = wire(fields);
			assert!(decode::<MessageDto>(bytes.as_bytes()).is_err());
			assert!(decode::<PatchDto>(bytes.as_bytes()).is_err());
		}
		for count in [40, 41] {
			let fields = format!(r#", "components":[{}]"#, vec!["{}"; count].join(","));
			let bytes = wire(&fields);
			assert_eq!(decode::<MessageDto>(bytes.as_bytes()).is_ok(), count == 40);
			assert_eq!(decode::<PatchDto>(bytes.as_bytes()).is_ok(), count == 40);
		}
		for count in [64, 65] {
			let fields = (0..count)
				.map(|n| format!(r#""field{n}":null"#))
				.collect::<Vec<_>>()
				.join(",");
			let bytes = wire(&format!(r#", "poll":{{{fields}}}"#));
			assert_eq!(decode::<MessageDto>(bytes.as_bytes()).is_ok(), count == 64);
			assert_eq!(decode::<PatchDto>(bytes.as_bytes()).is_ok(), count == 64);
		}
		let bytes = wire(&format!(
			r#", "poll":{{"payload":"{}"}}"#,
			"x".repeat(crate::MAX_WIRE)
		));
		assert!(decode::<MessageDto>(bytes.as_bytes()).is_err());
		assert!(decode::<PatchDto>(bytes.as_bytes()).is_err());
	}

	#[test]
	fn unfamiliar_poll_layout_keeps_only_valid_previews() {
		let body = r#", "poll":{"question":{"text":"Pick"},"layout_type":9,"allow_multiselect":false,"answers":[{"answer_id":1,"poll_media":{"text":"A"}},{"answer_id":2,"poll_media":{"text":"B"}}]}"#;
		let poll = |fields: &str| {
			decode::<MessageDto>(wire(fields).as_bytes())
				.unwrap()
				.into_model()
				.poll
		};
		let preview = poll(body).unwrap();
		assert_eq!(preview.layout, 9);
		assert_eq!(preview.question, "Pick");
		assert_eq!(preview.answers[1].media.text, "B");
		assert!(poll(&body.replace("\"answer_id\":2", "\"answer_id\":1")).is_none());
	}
}

#[cfg(test)]
mod component_bounds {
	#[test]
	fn preserves_defaults_unknown_types_and_bounds_each_subtree() {
		let parsed: model::ComponentList = crate::decode(br#"[{"type":18,"component":{"type":4,"custom_id":"text"}},{"type":23,"default":true},{"type":250}]"#).unwrap();
		assert!(parsed.0[0].component.as_ref().unwrap().required);
		assert!(parsed.0[1].default);
		assert_eq!(parsed.0[2].kind, 250);
		let mut component = serde_json::json!({"type":2});
		for _ in 0..model::MAX_COMPONENT_DEPTH {
			component = serde_json::json!({"type":17,"components":[component]});
		}
		assert!(
			crate::decode::<model::ComponentList>(
				serde_json::to_string(&vec![component]).unwrap().as_bytes()
			)
			.is_err()
		);
	}
}
