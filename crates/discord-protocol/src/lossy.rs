//! Login snapshots degrade per element: one malformed channel, DM, contact or member row is
//! dropped (and reported as a startup warning) instead of rejecting the whole account.
use serde::{
	Deserialize, Deserializer,
	de::{IgnoredAny, MapAccess, SeqAccess, Visitor},
};
use serde_json::value::RawValue;
use std::marker::PhantomData;

/// `#[serde(default)]` covers an absent field; this also maps an explicit `null` to the default.
pub(crate) fn null_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(
	d: D,
) -> Result<T, D::Error> {
	Option::<T>::deserialize(d).map(Option::unwrap_or_default)
}

/// Permission bit strings; some payloads send the same value as a JSON number.
pub(crate) fn text_or_number<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
	struct Text;
	impl Visitor<'_> for Text {
		type Value = String;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("a string or unsigned integer")
		}
		fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<String, E> {
			Ok(value.to_owned())
		}
		fn visit_u64<E: serde::de::Error>(self, value: u64) -> Result<String, E> {
			Ok(value.to_string())
		}
	}
	d.deserialize_any(Text)
}

pub(crate) fn recipients<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<crate::UserDto>, D::Error> {
	Lossy::<crate::UserDto, 64, true>::deserialize(d).map(|rows| rows.items)
}

/// Discard any JSON value without buffering it.
fn skip_value<'de, A: SeqAccess<'de>>(mut seq: A) -> Result<(), A::Error> {
	while seq.next_element::<IgnoredAny>()?.is_some() {}
	Ok(())
}
fn skip_map<'de, A: MapAccess<'de>>(mut map: A) -> Result<(), A::Error> {
	while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
	Ok(())
}

/// A bounded unsigned integer, else unknown. Out-of-range, signed, float, text and
/// composite values degrade to `None` instead of rejecting the enclosing object,
/// mirroring [`crate::lenient_id`]. Use with `#[serde(default, deserialize_with = ...)]`
/// so an absent field stays absent.
pub(crate) fn bounded_u8<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u8>, D::Error> {
	bounded_uint(d)
}
/// See [`bounded_u8`].
pub(crate) fn bounded_u32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
	bounded_uint(d)
}
fn bounded_uint<'de, D: Deserializer<'de>, T: BoundedUint>(d: D) -> Result<Option<T>, D::Error> {
	struct Num<T>(PhantomData<T>);
	impl<'de, T: BoundedUint> Visitor<'de> for Num<T> {
		type Value = Option<T>;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("a bounded unsigned integer")
		}
		fn visit_u8<E: serde::de::Error>(self, v: u8) -> Result<Self::Value, E> {
			Ok(Some(T::from_u8(v)))
		}
		fn visit_u16<E: serde::de::Error>(self, v: u16) -> Result<Self::Value, E> {
			Ok(T::from_u64(v.into()))
		}
		fn visit_u32<E: serde::de::Error>(self, v: u32) -> Result<Self::Value, E> {
			Ok(T::from_u64(v.into()))
		}
		fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
			Ok(T::from_u64(v))
		}
		fn visit_i8<E: serde::de::Error>(self, _: i8) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_i16<E: serde::de::Error>(self, _: i16) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_i32<E: serde::de::Error>(self, _: i32) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_f32<E: serde::de::Error>(self, _: f32) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
			d.deserialize_any(Num::<T>(PhantomData))
		}
		fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
			skip_value(seq)?;
			Ok(None)
		}
		fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
			skip_map(map)?;
			Ok(None)
		}
	}
	d.deserialize_any(Num::<T>(PhantomData))
}
trait BoundedUint: Sized {
	fn from_u8(v: u8) -> Self;
	fn from_u64(v: u64) -> Option<Self>;
}
impl BoundedUint for u8 {
	fn from_u8(v: u8) -> Self {
		v
	}
	fn from_u64(v: u64) -> Option<Self> {
		u8::try_from(v).ok()
	}
}
impl BoundedUint for u32 {
	fn from_u8(v: u8) -> Self {
		v.into()
	}
	fn from_u64(v: u64) -> Option<Self> {
		u32::try_from(v).ok()
	}
}

/// A `model::Patch` unsigned integer: a value present in range, `Null` for explicit
/// `null` or any malformed/out-of-range value, and never an error. Absence is handled
/// by `#[serde(default)]` at the field site. Use with
/// `#[serde(default, deserialize_with = ...)]`.
pub(crate) fn bounded_u8_patch<'de, D: Deserializer<'de>>(
	d: D,
) -> Result<model::Patch<u8>, D::Error> {
	bounded_uint_patch(d)
}
/// See [`bounded_u8_patch`].
pub(crate) fn bounded_u32_patch<'de, D: Deserializer<'de>>(
	d: D,
) -> Result<model::Patch<u32>, D::Error> {
	bounded_uint_patch(d)
}
fn bounded_uint_patch<'de, D: Deserializer<'de>, T: BoundedUint + Clone>(
	d: D,
) -> Result<model::Patch<T>, D::Error> {
	struct Num<T>(PhantomData<T>);
	impl<'de, T: BoundedUint + Clone> Visitor<'de> for Num<T> {
		type Value = model::Patch<T>;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("a bounded unsigned integer patch")
		}
		fn visit_u8<E: serde::de::Error>(self, v: u8) -> Result<Self::Value, E> {
			Ok(model::Patch::Value(T::from_u8(v)))
		}
		fn visit_u16<E: serde::de::Error>(self, v: u16) -> Result<Self::Value, E> {
			Ok(T::from_u64(v.into()).map_or(model::Patch::Null, model::Patch::Value))
		}
		fn visit_u32<E: serde::de::Error>(self, v: u32) -> Result<Self::Value, E> {
			Ok(T::from_u64(v.into()).map_or(model::Patch::Null, model::Patch::Value))
		}
		fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
			Ok(T::from_u64(v).map_or(model::Patch::Null, model::Patch::Value))
		}
		fn visit_i8<E: serde::de::Error>(self, _: i8) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_i16<E: serde::de::Error>(self, _: i16) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_i32<E: serde::de::Error>(self, _: i32) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_f32<E: serde::de::Error>(self, _: f32) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
			d.deserialize_any(Num::<T>(PhantomData))
		}
		fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
			skip_value(seq)?;
			Ok(model::Patch::Null)
		}
		fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
			skip_map(map)?;
			Ok(model::Patch::Null)
		}
	}
	d.deserialize_any(Num::<T>(PhantomData))
}

/// A boolean flag, else unknown. Non-boolean values (including `1` and `"true"`)
/// degrade to `None` instead of rejecting the enclosing object. Use with
/// `#[serde(default, deserialize_with = ...)]` so an absent field stays absent.
pub(crate) fn lenient_bool<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
	struct Flag;
	impl Visitor<'_> for Flag {
		type Value = Option<bool>;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("a boolean")
		}
		fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
			Ok(Some(v))
		}
		fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
			d.deserialize_any(Flag)
		}
		fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
			Ok(None)
		}
		fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
			skip_value(seq)?;
			Ok(None)
		}
		fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
			skip_map(map)?;
			Ok(None)
		}
	}
	d.deserialize_any(Flag)
}

/// A `model::Patch<bool>` flag: `Value` for a boolean, `Null` for explicit `null` or
/// any malformed value, and never an error. Absence is handled by `#[serde(default)]`.
pub(crate) fn lenient_bool_patch<'de, D: Deserializer<'de>>(
	d: D,
) -> Result<model::Patch<bool>, D::Error> {
	struct Flag;
	impl Visitor<'_> for Flag {
		type Value = model::Patch<bool>;
		fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
			f.write_str("a boolean patch")
		}
		fn visit_bool<E: serde::de::Error>(self, v: bool) -> Result<Self::Value, E> {
			Ok(model::Patch::Value(v))
		}
		fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_none<E: serde::de::Error>(self) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_some<D2: Deserializer<'de>>(self, d: D2) -> Result<Self::Value, D2::Error> {
			d.deserialize_any(Flag)
		}
		fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
			Ok(model::Patch::Null)
		}
		fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Self::Value, A::Error> {
			skip_value(seq)?;
			Ok(model::Patch::Null)
		}
		fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
			skip_map(map)?;
			Ok(model::Patch::Null)
		}
	}
	d.deserialize_any(Flag)
}

pub(crate) fn recipient_ids<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<model::Id>, D::Error> {
	Lossy::<model::Id, 64, true>::deserialize(d).map(|rows| rows.items)
}

/// Positions are kept: a malformed element becomes `None`, so index-aligned lists
/// (`merged_members`) still line up. More than `N` elements is an error unless `TRUNCATE`.
/// Elements are split as borrowed raw values, so only use it on borrowed JSON input.
pub(crate) struct Slots<T, const N: usize, const TRUNCATE: bool = false> {
	pub(crate) items: Vec<Option<T>>,
	pub(crate) truncated: bool,
}
impl<T, const N: usize, const TRUNCATE: bool> Default for Slots<T, N, TRUNCATE> {
	fn default() -> Self {
		Self {
			items: Vec::new(),
			truncated: false,
		}
	}
}
impl<'de, T: Deserialize<'de>, const N: usize, const TRUNCATE: bool> Deserialize<'de>
	for Slots<T, N, TRUNCATE>
{
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		struct Elements<T, const N: usize, const TRUNCATE: bool>(PhantomData<T>);
		impl<'de, T: Deserialize<'de>, const N: usize, const TRUNCATE: bool> Visitor<'de>
			for Elements<T, N, TRUNCATE>
		{
			type Value = Slots<T, N, TRUNCATE>;
			fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
				f.write_str("a bounded list")
			}
			fn visit_unit<E>(self) -> Result<Self::Value, E> {
				Ok(Slots::default())
			}
			fn visit_none<E>(self) -> Result<Self::Value, E> {
				Ok(Slots::default())
			}
			fn visit_some<D: Deserializer<'de>>(self, d: D) -> Result<Self::Value, D::Error> {
				d.deserialize_seq(self)
			}
			fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
				let mut slots = Slots::default();
				while let Some(raw) = seq.next_element::<&'de RawValue>()? {
					if slots.items.len() == N {
						if TRUNCATE {
							slots.truncated = true;
							continue;
						}
						return Err(serde::de::Error::custom("List capacity exceeded"));
					}
					slots.items.push(serde_json::from_str(raw.get()).ok());
				}
				Ok(slots)
			}
		}
		d.deserialize_option(Elements::<T, N, TRUNCATE>(PhantomData))
	}
}

/// Malformed elements are dropped; `skipped` reports that anything was lost.
pub(crate) struct Lossy<T, const N: usize, const TRUNCATE: bool = false> {
	pub(crate) items: Vec<T>,
	pub(crate) skipped: bool,
}
impl<T, const N: usize, const TRUNCATE: bool> Default for Lossy<T, N, TRUNCATE> {
	fn default() -> Self {
		Self {
			items: Vec::new(),
			skipped: false,
		}
	}
}
impl<'de, T: Deserialize<'de>, const N: usize, const TRUNCATE: bool> Deserialize<'de>
	for Lossy<T, N, TRUNCATE>
{
	fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
		let slots = Slots::<T, N, TRUNCATE>::deserialize(d)?;
		let total = slots.items.len();
		let items: Vec<T> = slots.items.into_iter().flatten().collect();
		Ok(Self {
			skipped: slots.truncated || items.len() != total,
			items,
		})
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[derive(Deserialize)]
	struct Row {
		id: u8,
		#[serde(default, deserialize_with = "null_default")]
		flag: bool,
	}
	#[derive(Deserialize)]
	struct Rows {
		#[serde(default)]
		rows: Lossy<Row, 3>,
		#[serde(default)]
		slots: Slots<Row, 3>,
		#[serde(default)]
		capped: Lossy<Row, 1, true>,
	}

	#[test]
	fn drops_only_malformed_elements_and_keeps_positions_in_slots() {
		let rows: Rows = serde_json::from_slice(
			br#"{"rows":[{"id":1,"flag":null},{"id":"bad"},{"id":3}],"slots":[{"id":"bad"},{"id":2}],"capped":[{"id":1},{"id":2}]}"#,
		)
		.unwrap();
		assert_eq!(
			rows.rows.items.iter().map(|r| r.id).collect::<Vec<_>>(),
			[1, 3]
		);
		assert!(rows.rows.skipped && !rows.rows.items[0].flag);
		assert!(rows.slots.items[0].is_none() && rows.slots.items[1].is_some());
		assert!(rows.capped.skipped && rows.capped.items.len() == 1);
		let rows: Rows = serde_json::from_slice(br#"{"rows":null}"#).unwrap();
		assert!(rows.rows.items.is_empty() && !rows.rows.skipped);
		assert!(
			serde_json::from_slice::<Rows>(br#"{"rows":[{"id":1},{"id":2},{"id":3},{"id":4}]}"#)
				.is_err()
		);
	}
}
