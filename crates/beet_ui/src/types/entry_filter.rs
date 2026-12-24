//! Which entries a listing keeps, written as one literal over fields of their
//! frontmatter beside its [`SortOrder`](crate::prelude::SortOrder), its fields
//! spelled alike: `"Approach.fit >= 2, Organization.sector = Aged care"`.
//!
//! ```
//! # use beet_core::prelude::*;
//! # use beet_ui::prelude::*;
//! let filter = EntryFilter::parse("fit>=2, sector = Aged care | Health").unwrap();
//! filter.to_string().xpect_eq("fit >= 2, sector = Aged care | Health");
//! let keeps = |fit: f64, sector: &str| {
//! 	filter.keeps(|field| match field.to_string().as_str() {
//! 		"fit" => vec![SortKey::Number(fit)],
//! 		_ => vec![SortKey::Text(sector.into())],
//! 	})
//! };
//! keeps(3., "Health").xpect_true();
//! keeps(1., "Health").xpect_false();
//! keeps(3., "Retail").xpect_false();
//! ```

use crate::prelude::*;
use beet_core::prelude::*;
use core::cmp::Ordering;
use core::fmt;

/// The entries a listing keeps: those every [`FilterItem`] holds of, all of
/// them where there is none.
///
/// Written as a comma separated list of items through [`parse`](Self::parse),
/// a value holding a comma or a `|` in double quotes:
///
/// | item | keeps an entry whose |
/// |---|---|
/// | `created` | field holds a value, blank text being none |
/// | `!created` | field holds none |
/// | `sector = Health \| Aged care` | field is one of these |
/// | `sector != Health \| Aged care` | field is none of these |
/// | `fit >= 2`, `>`, `<=`, `<` | field compares so, as [`SortOrder`] orders it |
///
/// A value is read as the field's own kind, `2` as a number and `2025-07` as a
/// date, and a list's field holds an item where any of its own does.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, PartialEq, Hash, Default)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct EntryFilter(Vec<FilterItem>);

/// One condition of an [`EntryFilter`]: a field and what it holds.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Get)]
pub struct FilterItem {
	/// The field read, a path into the entry's frontmatter.
	field: FieldPath,
	/// What it is tested for.
	test: FilterTest,
}

/// What a [`FilterItem`] asks of its field.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum FilterTest {
	/// It holds a value.
	Present,
	/// It holds none.
	Absent,
	/// It is one of these.
	Is(Vec<SmolStr>),
	/// It is none of these, as an absent field is.
	IsNot(Vec<SmolStr>),
	/// It compares with this value so.
	Compare(FilterCompare, SmolStr),
}

/// The comparison of a [`FilterTest::Compare`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FilterCompare {
	/// `<`
	Less,
	/// `<=`
	LessOrEqual,
	/// `>`
	Greater,
	/// `>=`
	GreaterOrEqual,
}

impl EntryFilter {
	/// Parse a comma separated list of items, see the type docs.
	///
	/// # Errors
	/// Errors on an empty item, a field that is no path, and an operator with
	/// no value.
	pub fn parse(text: &str) -> Result<Self> {
		if text.trim().is_empty() {
			return Self::default().xok();
		}
		Self::split(text, ',')
			.into_iter()
			.map(FilterItem::parse)
			.collect::<Result<Vec<_>>>()
			.map(Self)
	}

	/// The conditions, each of which holds of an entry kept.
	pub fn items(&self) -> &[FilterItem] { &self.0 }

	/// Whether an entry is kept, `keys` reading every key it holds at a field.
	pub fn keeps(&self, keys: impl Fn(&FieldPath) -> Vec<SortKey>) -> bool {
		self.0.iter().all(|item| {
			let mut held = keys(&item.field);
			held.retain(|key| !key.is_blank());
			item.test.holds(&held)
		})
	}

	/// The authoring parser every literal seam reads a filter through, a
	/// string as [`parse`](Self::parse) reads it.
	pub fn literal_parser() -> LiteralParser {
		LiteralParser::new(|value: &Value| match value {
			Value::Str(text) => Self::parse(text).map(Some),
			_ => Ok(None),
		})
		.with_hint("a filter, ie `DateRange.start >= 2020, !link_url`")
	}

	/// `text` split at each `separator` outside double quotes.
	fn split(text: &str, separator: char) -> Vec<&str> {
		let mut quoted = false;
		text.split(|ch| {
			quoted ^= ch == '"';
			ch == separator && !quoted
		})
		.collect()
	}
}

impl FilterItem {
	/// Parse one item, a field path, an operator and its values.
	fn parse(text: &str) -> Result<Self> {
		let text = text.trim();
		// the first operator, the longer of two starting alike first
		let found = text.find(['=', '!', '<', '>']).and_then(|idx| {
			["!=", "<=", ">=", "=", "<", ">"]
				.into_iter()
				.find(|operator| text[idx..].starts_with(operator))
				.map(|operator| {
					(&text[..idx], operator, &text[idx + operator.len()..])
				})
		});
		let (field, test) = match found {
			None => match text.strip_prefix('!') {
				Some(field) => (field, FilterTest::Absent),
				None => (text, FilterTest::Present),
			},
			Some((field, operator, values)) => {
				let values = EntryFilter::split(values, '|')
					.into_iter()
					.map(|value| match value.trim().trim_matches('"') {
						"" => bevybail!(
							"the filter `{text}` has `{operator}` with no \
								 value"
						),
						value => SmolStr::new(value).xok(),
					})
					.collect::<Result<Vec<_>>>()?;
				let compare = |compare| match values.as_slice() {
					[value] => {
						FilterTest::Compare(compare, value.clone()).xok()
					}
					_ => bevybail!(
						"the filter `{text}` compares with several values: \
						 `|` is for `=` and `!=`"
					),
				};
				let test = match operator {
					"<" => compare(FilterCompare::Less)?,
					"<=" => compare(FilterCompare::LessOrEqual)?,
					">" => compare(FilterCompare::Greater)?,
					">=" => compare(FilterCompare::GreaterOrEqual)?,
					"!=" => FilterTest::IsNot(values),
					_ => FilterTest::Is(values),
				};
				(field, test)
			}
		};
		let field = field.trim();
		if field.is_empty() || field.contains(char::is_whitespace) {
			bevybail!(
				"the filter `{text}` names no field, expected a field path \
				 ahead of any `=`, `!=`, `<`, `<=`, `>` or `>=`"
			);
		}
		Self {
			field: FieldPath::parse(field),
			test,
		}
		.xok()
	}
}

impl FilterTest {
	/// Whether this holds of a field holding `keys`.
	fn holds(&self, keys: &[SortKey]) -> bool {
		let any = |values: &[SmolStr]| {
			keys.iter().any(|key| {
				values.iter().any(|value| {
					key.parse_like(value)
						.is_some_and(|value| key.matches(&value))
				})
			})
		};
		match self {
			Self::Present => !keys.is_empty(),
			Self::Absent => keys.is_empty(),
			Self::Is(values) => any(values),
			Self::IsNot(values) => !any(values),
			Self::Compare(compare, value) => keys.iter().any(|key| {
				key.parse_like(value)
					.is_some_and(|value| compare.holds(key.compare(&value)))
			}),
		}
	}
}

impl FilterCompare {
	/// Whether this holds of two keys ordered so.
	fn holds(&self, ordering: Ordering) -> bool {
		match self {
			Self::Less => ordering.is_lt(),
			Self::LessOrEqual => ordering.is_le(),
			Self::Greater => ordering.is_gt(),
			Self::GreaterOrEqual => ordering.is_ge(),
		}
	}
}

/// The literal [`EntryFilter::parse`] reads.
impl fmt::Display for EntryFilter {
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

impl fmt::Display for FilterItem {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let quoted = |value: &SmolStr| match value.contains([',', '|']) {
			true => format!("\"{value}\""),
			false => value.to_string(),
		};
		let any = |values: &[SmolStr]| {
			values.iter().map(quoted).collect::<Vec<_>>().join(" | ")
		};
		let field = &self.field;
		match &self.test {
			FilterTest::Present => write!(formatter, "{field}"),
			FilterTest::Absent => write!(formatter, "!{field}"),
			FilterTest::Is(values) => {
				write!(formatter, "{field} = {}", any(values))
			}
			FilterTest::IsNot(values) => {
				write!(formatter, "{field} != {}", any(values))
			}
			FilterTest::Compare(compare, value) => {
				write!(formatter, "{field} {compare} {}", quoted(value))
			}
		}
	}
}

impl fmt::Display for FilterCompare {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(match self {
			Self::Less => "<",
			Self::LessOrEqual => "<=",
			Self::Greater => ">",
			Self::GreaterOrEqual => ">=",
		})
	}
}

impl core::str::FromStr for EntryFilter {
	type Err = BevyError;
	fn from_str(text: &str) -> Result<Self> { Self::parse(text) }
}

#[cfg(feature = "serde")]
impl serde::Serialize for EntryFilter {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for EntryFilter {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<Self, D::Error> {
		let text = <alloc::borrow::Cow<str>>::deserialize(deserializer)?;
		Self::parse(&text).map_err(serde::de::Error::custom)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Whether `filter` keeps an entry whose every field holds `keys`.
	fn keeps(filter: &str, keys: &[SortKey]) -> bool {
		EntryFilter::parse(filter).unwrap().keeps(|_| keys.to_vec())
	}

	fn text(value: &str) -> SortKey { SortKey::Text(value.into()) }

	#[beet_core::test]
	fn round_trips_its_literal() {
		for literal in [
			"created",
			"!link_url",
			"sector = Aged care | Health",
			"sector != \"Arts, culture\"",
			"fit >= 2, DateRange.start < 2020-03",
		] {
			EntryFilter::parse(literal)
				.unwrap()
				.to_string()
				.xpect_eq(literal);
		}
		EntryFilter::parse(" ").unwrap().items().len().xpect_eq(0);
	}

	#[beet_core::test]
	fn blank_text_is_no_value() {
		keeps("approached", &[text("2026-01-05")]).xpect_true();
		keeps("approached", &[text("")]).xpect_false();
		keeps("!approached", &[text("")]).xpect_true();
	}

	#[beet_core::test]
	fn a_value_reads_as_the_fields_kind() {
		keeps("fit = 2", &[SortKey::Number(2.)]).xpect_true();
		keeps("fit > 9", &[SortKey::Number(10.)]).xpect_true();
		keeps("fit = high", &[SortKey::Number(2.)]).xpect_false();
		keeps("draft = false", &[SortKey::Bool(false)]).xpect_true();
		let date = SortKey::Date(PrecisionDate::parse("2025-07-11").unwrap());
		keeps("created >= 2025-07", &[date.clone()]).xpect_true();
		keeps("created < 2025", &[date]).xpect_false();
	}

	#[beet_core::test]
	fn a_list_holds_any_of_its_items() {
		let tags = [text("bevy"), text("rust")];
		keeps("tags = rust", &tags).xpect_true();
		keeps("tags = go | bevy", &tags).xpect_true();
		keeps("tags != rust", &tags).xpect_false();
		keeps("tags != go", &[]).xpect_true();
	}

	#[beet_core::test]
	fn refuses_what_it_cannot_read() {
		for (literal, reason) in [
			("fit >=", "no value"),
			("= 2", "names no field"),
			("fit, ", "names no field"),
			("the fit = 2", "names no field"),
			("fit > 1 | 2", "several values"),
		] {
			EntryFilter::parse(literal)
				.unwrap_err()
				.to_string()
				.xpect_contains(reason);
		}
	}
}
