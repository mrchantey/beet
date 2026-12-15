//! The order a listing's entries are in, written as one literal over fields
//! of their frontmatter: `"order, created desc"`.
//!
//! A [`SortOrder`] is a list of [`SortItem`]s, each a [`FieldPath`] and a
//! [`SortDirection`]. A listing hands it a key per entry and field, a
//! [`SortKey`], which compares a date as a date, a number as a number and
//! text in natural order, so `2-` sorts before `10-`. A
//! [`FrontmatterMirror`](crate::prelude::FrontmatterMirror) supplies those
//! keys for a document, so `DateRange.start desc` sorts by a component no
//! listing code knows.
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_ui::prelude::*;
//! let order = SortOrder::parse("order, created desc").unwrap();
//! order.to_string().xpect_eq("order, created desc");
//! SortOrder::default().to_string().xpect_eq("order, created, path");
//! ```

use crate::prelude::*;
use beet_core::prelude::*;
use bevy::reflect::PartialReflect;
use bevy::reflect::ReflectRef;
use core::cmp::Ordering;
use core::fmt;

/// How a listing orders its entries: by each [`SortItem`] in turn, a tie on
/// one falling to the next, and a tie on every one to the
/// [default](Self::default) sort, so two listings of the same entries always
/// agree.
///
/// A value an entry lacks sorts last, whatever the direction, so a listing
/// sorted by `DateRange.start desc` puts an undated entry at its end rather
/// than its start.
///
/// The default, `order, created, path`, is the one order for one folder or
/// several interspersed: the order a numbered filename or a `[RouteMeta]`
/// table sets, then the date a document was created, then its path.
///
/// Written as a comma separated list of items through [`parse`](Self::parse),
/// each a field path and an optional `asc` or `desc`, ie
/// `sort="order desc"` in markup.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, PartialEq, Hash, Default)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct SortOrder(Vec<SortItem>);

/// One key of a [`SortOrder`]: the field an entry is compared by, and which
/// way.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Get)]
pub struct SortItem {
	/// The field compared, a path into the entry's frontmatter, ie
	/// `created` or `DateRange.end`.
	field: FieldPath,
	/// Which way the field sorts.
	direction: SortDirection,
}

/// Which way a [`SortItem`] sorts.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortDirection {
	/// Lowest first, ie oldest first, written `asc` or left out.
	#[default]
	Ascending,
	/// Highest first, ie newest first, written `desc`.
	Descending,
}

/// The value an entry sorts by for one [`SortItem`], read off its reflected
/// field ([`SortKey::of_reflect`]).
///
/// Keys of one kind compare as their kind does. Keys of two kinds, which one
/// field holds only where entries disagree on its type, compare by kind, so
/// the order stays total. A date and an instant compare by the instant the
/// date's unit begins.
#[derive(Debug, Clone, PartialEq)]
pub enum SortKey {
	/// A flag, `false` first.
	Bool(bool),
	/// Any number, compared as a float.
	Number(f64),
	/// Text, compared in natural order ([`str_ext::natural_cmp`]).
	Text(SmolStr),
	/// A date at its precision, compared by [`PrecisionDate`]'s order.
	Date(PrecisionDate),
	/// An instant, ie a [`DateRange`] side as the instant it implies.
	Instant(Timestamp),
	/// The end of a span still going, later than every instant.
	Ongoing,
}

impl SortOrder {
	/// The order of `items`, each compared in turn.
	pub fn new(items: impl IntoIterator<Item = SortItem>) -> Self {
		Self(items.into_iter().collect())
	}

	/// Parse a comma separated list of items, each a field path followed by
	/// an optional `asc` or `desc`: `"order, created desc"`.
	///
	/// # Errors
	///
	/// Errors on an empty list, an empty item, or a direction other than
	/// `asc` or `desc`.
	pub fn parse(text: &str) -> Result<Self> {
		let items = text
			.split(',')
			.map(SortItem::parse)
			.collect::<Result<Vec<_>>>()?;
		match items.is_empty() {
			true => bevybail!("`{text}` names no field to sort by"),
			false => Self(items).xok(),
		}
	}

	/// The items compared, in order.
	pub fn items(&self) -> &[SortItem] { &self.0 }

	/// The authoring parser every literal seam reads an order through, a
	/// string as [`parse`](Self::parse) reads it.
	pub fn literal_parser() -> LiteralParser {
		LiteralParser::new(|value: &Value| match value {
			Value::Str(text) => Self::parse(text).map(Some),
			_ => Ok(None),
		})
		.with_hint("a sort order, ie `order, created desc`")
	}

	/// `entries` in this order, each entry's key for a field read once by
	/// `key`, `None` where the entry has no value there.
	pub fn sort<T>(
		&self,
		entries: impl IntoIterator<Item = T>,
		key: impl Fn(&T, &FieldPath) -> Option<SortKey>,
	) -> Vec<T> {
		let items = self.with_default();
		let mut keyed = entries
			.into_iter()
			.map(|entry| {
				let keys = items
					.iter()
					.map(|item| key(&entry, &item.field))
					.collect::<Vec<_>>();
				(keys, entry)
			})
			.collect::<Vec<_>>();
		keyed.sort_by(|(keys_a, _), (keys_b, _)| {
			items
				.iter()
				.zip(keys_a.iter().zip(keys_b))
				.map(|(item, (key_a, key_b))| item.compare(key_a, key_b))
				.find(|ordering| ordering.is_ne())
				.unwrap_or(Ordering::Equal)
		});
		keyed.into_iter().map(|(_, entry)| entry).collect()
	}

	/// This order's items followed by the default's, the tie breakers.
	fn with_default(&self) -> Vec<SortItem> {
		self.0.iter().cloned().chain(Self::default().0).collect()
	}
}

/// `order, created, path`, see the type docs.
impl Default for SortOrder {
	fn default() -> Self {
		Self::new(
			["order", "created", "path"]
				.into_iter()
				.map(|field| SortItem::new(FieldPath::parse(field), default())),
		)
	}
}

/// The literal [`SortOrder::parse`] reads, ie `order, created desc`.
impl fmt::Display for SortOrder {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		for (idx, item) in self.0.iter().enumerate() {
			if idx > 0 {
				formatter.write_str(", ")?;
			}
			write!(formatter, "{item}")?;
		}
		Ok(())
	}
}

impl core::str::FromStr for SortOrder {
	type Err = BevyError;
	fn from_str(text: &str) -> Result<Self> { Self::parse(text) }
}

#[cfg(feature = "serde")]
impl serde::Serialize for SortOrder {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for SortOrder {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<Self, D::Error> {
		let text = <alloc::borrow::Cow<str>>::deserialize(deserializer)?;
		Self::parse(&text).map_err(serde::de::Error::custom)
	}
}

impl SortItem {
	/// Sort by `field` in `direction`.
	pub fn new(field: FieldPath, direction: SortDirection) -> Self {
		Self { field, direction }
	}

	/// Parse one item, a field path and an optional `asc` or `desc`.
	fn parse(text: &str) -> Result<Self> {
		let mut words = text.split_whitespace();
		let Some(field) = words.next() else {
			bevybail!("a sort order has an empty item, expected a field path");
		};
		let direction = match words.next() {
			None | Some("asc") => SortDirection::Ascending,
			Some("desc") => SortDirection::Descending,
			Some(other) => bevybail!(
				"`{other}` is no sort direction, expected `asc` or `desc`"
			),
		};
		if let Some(extra) = words.next() {
			bevybail!("`{text}` has `{extra}` after its direction");
		}
		Self::new(FieldPath::parse(field), direction).xok()
	}

	/// Compare two entries' keys for this item, a missing key last whatever
	/// the direction.
	fn compare(
		&self,
		key_a: &Option<SortKey>,
		key_b: &Option<SortKey>,
	) -> Ordering {
		match (key_a, key_b) {
			(Some(key_a), Some(key_b)) => match self.direction {
				SortDirection::Ascending => key_a.compare(key_b),
				SortDirection::Descending => key_b.compare(key_a),
			},
			(Some(_), None) => Ordering::Less,
			(None, Some(_)) => Ordering::Greater,
			(None, None) => Ordering::Equal,
		}
	}
}

/// The field path, then ` desc` where it sorts descending.
impl fmt::Display for SortItem {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "{}", self.field)?;
		match self.direction {
			SortDirection::Ascending => Ok(()),
			SortDirection::Descending => formatter.write_str(" desc"),
		}
	}
}

impl SortKey {
	/// The key `value` sorts by: a `Some` unwrapped, a date, number, flag or
	/// text as itself, a unit variant by its name and a [`DateRange`] by the
	/// instant it starts. `None` for a `None` and for any other shape, which
	/// has no one value to compare.
	pub fn of_reflect(value: &dyn PartialReflect) -> Option<Self> {
		macro_rules! numbers {
			($($ty:ty),*) => {$(
				if let Some(number) = value.try_downcast_ref::<$ty>() {
					return Some(Self::Number(*number as f64));
				}
			)*};
		}
		numbers!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32, f64);
		if let Some(date) = value.try_downcast_ref::<PrecisionDate>() {
			return Some(Self::Date(*date));
		}
		if let Some(date) = value.try_downcast_ref::<Date>() {
			return Some(Self::Date((*date).into()));
		}
		if let Some(instant) = value.try_downcast_ref::<Timestamp>() {
			return Some(Self::Instant(*instant));
		}
		if let Some(range) = value.try_downcast_ref::<DateRange>() {
			return range.start_instant().ok().map(Self::Instant);
		}
		if let Some(flag) = value.try_downcast_ref::<bool>() {
			return Some(Self::Bool(*flag));
		}
		if let Some(text) = value.try_downcast_ref::<String>() {
			return Some(Self::Text(text.into()));
		}
		if let Some(text) = value.try_downcast_ref::<SmolStr>() {
			return Some(Self::Text(text.clone()));
		}
		if let Some(url) = value.try_downcast_ref::<Url>() {
			return Some(Self::Text(url.to_string().into()));
		}
		if let Some(path) = value.try_downcast_ref::<FwdPath>() {
			return Some(Self::Text(path.as_str().into()));
		}
		match value.reflect_ref() {
			ReflectRef::Enum(value) if value.variant_name() == "None" => None,
			ReflectRef::Enum(value) if value.variant_name() == "Some" => {
				value.field_at(0).and_then(Self::of_reflect)
			}
			ReflectRef::Enum(value) if value.field_len() == 0 => {
				Some(Self::Text(value.variant_name().into()))
			}
			_ => None,
		}
	}

	/// The key one side of `range` sorts by, `field` naming the side: its
	/// `start` as the instant it begins, its `end` as the instant it ends,
	/// [`Ongoing`](Self::Ongoing) while it has none, and the whole range as
	/// its start. `None` for any other field.
	pub fn of_date_range(
		range: &DateRange,
		field: &[FieldSegment],
	) -> Option<Self> {
		match field {
			[] => range.start_instant().ok().map(Self::Instant),
			[FieldSegment::ObjectKey(side)] if side == "start" => {
				range.start_instant().ok().map(Self::Instant)
			}
			[FieldSegment::ObjectKey(side)] if side == "end" => {
				match range.end_instant() {
					Ok(Some(instant)) => Some(Self::Instant(instant)),
					Ok(None) => Some(Self::Ongoing),
					Err(_) => None,
				}
			}
			_ => None,
		}
	}

	/// The key at `field` within `value`, stepping through each `Some`, struct
	/// field, list index and map key, a [`DateRange`] met on the way read by
	/// [`of_date_range`](Self::of_date_range).
	pub fn at_path(
		value: &dyn PartialReflect,
		field: &[FieldSegment],
	) -> Option<Self> {
		if let Some(range) = value.try_downcast_ref::<DateRange>() {
			return Self::of_date_range(range, field);
		}
		let Some((segment, rest)) = field.split_first() else {
			return Self::of_reflect(value);
		};
		let next = match (value.reflect_ref(), segment) {
			(ReflectRef::Enum(value), _) if value.variant_name() == "Some" => {
				return value
					.field_at(0)
					.and_then(|inner| Self::at_path(inner, field));
			}
			(ReflectRef::Struct(value), FieldSegment::ObjectKey(key)) => {
				value.field(key)
			}
			(ReflectRef::List(value), FieldSegment::ArrayIndex(index)) => {
				value.get(*index)
			}
			(ReflectRef::Array(value), FieldSegment::ArrayIndex(index)) => {
				value.get(*index)
			}
			(ReflectRef::Map(value), FieldSegment::ObjectKey(key)) => {
				value.get(&String::from(key.as_str()))
			}
			_ => None,
		}?;
		Self::at_path(next, rest)
	}

	/// The kind's place when two keys of different kinds meet.
	fn rank(&self) -> u8 {
		match self {
			Self::Bool(_) => 0,
			Self::Number(_) => 1,
			Self::Text(_) => 2,
			Self::Date(_) | Self::Instant(_) | Self::Ongoing => 3,
		}
	}

	/// Compare two keys, see the type docs.
	pub fn compare(&self, other: &Self) -> Ordering {
		match (self, other) {
			(Self::Bool(key_a), Self::Bool(key_b)) => key_a.cmp(key_b),
			(Self::Number(key_a), Self::Number(key_b)) => {
				key_a.total_cmp(key_b)
			}
			(Self::Text(key_a), Self::Text(key_b)) => {
				str_ext::natural_cmp(key_a, key_b)
			}
			(Self::Date(key_a), Self::Date(key_b)) => key_a.cmp(key_b),
			(Self::Instant(key_a), Self::Instant(key_b)) => key_a.cmp(key_b),
			(Self::Date(date), Self::Instant(instant)) => date
				.timestamp()
				.map_or(Ordering::Less, |start| start.cmp(instant)),
			(Self::Instant(_), Self::Date(_)) => other.compare(self).reverse(),
			(Self::Ongoing, Self::Ongoing) => Ordering::Equal,
			(Self::Ongoing, Self::Date(_) | Self::Instant(_)) => {
				Ordering::Greater
			}
			(Self::Date(_) | Self::Instant(_), Self::Ongoing) => Ordering::Less,
			_ => self.rank().cmp(&other.rank()),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn date(text: &str) -> SortKey {
		SortKey::Date(PrecisionDate::parse(text).unwrap())
	}

	#[beet_core::test]
	fn parses_and_writes_its_literal() {
		SortOrder::parse("order, created desc")
			.unwrap()
			.items()
			.iter()
			.map(|item| (item.field().to_string(), *item.direction()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("order".to_string(), SortDirection::Ascending),
				("created".to_string(), SortDirection::Descending),
			]);
		SortOrder::parse("DateRange.end desc")
			.unwrap()
			.to_string()
			.xpect_eq("DateRange.end desc");
		SortOrder::parse("order sideways")
			.unwrap_err()
			.to_string()
			.xpect_contains("no sort direction");
		SortOrder::parse("order,").unwrap_err();
	}

	/// A missing value sorts last in both directions, and a tie falls to
	/// the default sort.
	#[beet_core::test]
	fn missing_values_sort_last_descending() {
		let entries = vec![
			("a", None),
			("b", Some(date("2016"))),
			("c", Some(date("2018-06"))),
		];
		let key =
			|entry: &(&str, Option<SortKey>), field: &FieldPath| match field
				.to_string()
				.as_str()
			{
				"created" => entry.1.clone(),
				"path" => Some(SortKey::Text(entry.0.into())),
				_ => None,
			};
		let names = |order: &str| {
			SortOrder::parse(order)
				.unwrap()
				.sort(entries.clone(), key)
				.into_iter()
				.map(|entry| entry.0)
				.collect::<Vec<_>>()
		};
		names("created").xpect_eq(vec!["b", "c", "a"]);
		names("created desc").xpect_eq(vec!["c", "b", "a"]);
		// no entry has an order, so the default's created then path decide
		names("order").xpect_eq(vec!["b", "c", "a"]);
	}

	/// An end reads as the end of its unit, so as ends `2018` is later than
	/// `2018-06`, and an ongoing span ends after both.
	#[beet_core::test]
	fn date_range_ends_compare_by_their_instant() {
		let end = |text: &str| {
			SortKey::at_path(
				DateRange::parse(text).unwrap().as_partial_reflect(),
				&FieldPath::parse("end"),
			)
			.unwrap()
		};
		end("2016/2018")
			.compare(&end("2016/2018-06"))
			.xpect_eq(Ordering::Greater);
		end("2016/..")
			.compare(&end("2016/2018"))
			.xpect_eq(Ordering::Greater);
		// as dates the year comes first, its start being the earlier
		date("2018")
			.compare(&date("2018-06"))
			.xpect_eq(Ordering::Less);
	}

	#[beet_core::test]
	fn text_compares_naturally() {
		SortKey::Text("2-later".into())
			.compare(&SortKey::Text("10-later".into()))
			.xpect_eq(Ordering::Less);
	}
}
