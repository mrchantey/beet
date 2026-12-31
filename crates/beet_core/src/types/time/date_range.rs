//! A span of dates, declared by a markdown frontmatter `[DateRange]` table,
//! its EDTF interval (`DateRange = "2016-03/2018-11"`) or a BSX root spread,
//! beside the document's own metadata.
//!
//! ```toml
//! title = "Teaching"
//!
//! [DateRange]
//! start = "2016-03"
//! end = "2018-11"
//! ```

use crate::prelude::*;
use core::fmt;

/// A span from one [`PrecisionDate`] through another, each at the precision
/// it was written: a job held, a project's life, a stay.
///
/// The span covers whole units: [`start`](Self::start) from the instant its
/// unit begins, [`end`](Self::end) through the end of its unit, so
/// `2016/2018` runs through 31 December 2018, and a missing end is ongoing.
/// Each side compares as the instant it implies
/// ([`start_instant`](Self::start_instant), [`end_instant`](Self::end_instant)),
/// so as ends `2018` is later than `2018-06`, where [`PrecisionDate`]'s own
/// order, reading each date as its start, puts it first.
///
/// Authored as a table of its fields or as an
/// [EDTF](https://www.loc.gov/standards/datetime/) interval through
/// [`parse`](Self::parse), and refused at either where the end falls before
/// the start. It has no default, since a span with no start is none.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Component, Reflect, LexiconDef,
)]
#[reflect(Component, LexiconDef)]
// the name published records hold
#[lexicon_def(def = "org.beet.ui#dateRange")]
// read field by field, as authored: no `ReflectDeserialize`
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Frontmatter))]
pub struct DateRange {
	/// The first unit of the span.
	pub start: PrecisionDate,
	/// The last unit of the span, `None` while it is ongoing.
	#[reflect(default)]
	#[cfg_attr(
		feature = "serde",
		serde(default, skip_serializing_if = "Option::is_none")
	)]
	pub end: Option<PrecisionDate>,
}

impl DateRange {
	/// The EDTF spelling of an open end, ie `2016/..`.
	const OPEN: &'static str = "..";

	/// The span from `start` through `end`, ongoing where `end` is `None`.
	///
	/// # Errors
	///
	/// Errors when `end` ends before `start` begins, or either side lies
	/// outside the range of an instant.
	pub fn new(
		start: PrecisionDate,
		end: Option<PrecisionDate>,
	) -> Result<Self> {
		let range = Self { start, end };
		if let Some(end_instant) = range.end_instant()?
			&& end_instant <= range.start_instant()?
		{
			bevybail!("the date range `{range}` ends before it starts");
		}
		range.xok()
	}

	/// The whole days from `first` through `last`, in no time zone.
	///
	/// # Errors
	///
	/// Errors when `last` is before `first`.
	pub fn days(first: Date, last: Date) -> Result<Self> {
		Self::new(first.into(), Some(last.into()))
	}

	/// The first and last day, the last included.
	///
	/// # Errors
	///
	/// Errors where the range has no end, or either date is coarser or finer
	/// than a day.
	pub fn to_days(&self) -> Result<(Date, Date)> {
		let day = |date: PrecisionDate| match date {
			PrecisionDate::YearMonthDay(day) => day.xok(),
			_ => bevybail!("`{date}` in the date range `{self}` is not a day"),
		};
		let Some(end) = self.end else {
			bevybail!("the date range `{self}` has no last day");
		};
		(day(self.start)?, day(end)?).xok()
	}

	/// Parse an EDTF interval, its two dates either side of a `/`:
	/// `2016-03/2018-11`, or `2016/..` for one that is ongoing. Each date is
	/// written as [`PrecisionDate::parse`] reads one.
	///
	/// # Errors
	///
	/// Errors on any other shape, an open or unknown start included, and
	/// where [`new`](Self::new) does.
	pub fn parse(text: &str) -> Result<Self> {
		let Some((start, end)) = text.split_once('/') else {
			bevybail!(
				"`{text}` is not a date range, expected an EDTF interval, ie \
				 `2016-03/2018-11`, or `2016/..` for one that is ongoing"
			);
		};
		if start.is_empty() || start == Self::OPEN {
			bevybail!("the date range `{text}` has no start");
		}
		let end = match end {
			Self::OPEN => None,
			end => Some(PrecisionDate::parse(end)?),
		};
		Self::new(PrecisionDate::parse(start)?, end)
	}

	/// Whether the span has no end yet.
	pub fn is_ongoing(&self) -> bool { self.end.is_none() }

	/// This span spelled for a reader, each side by
	/// [`PrecisionDate::format_long`]: `March 2016 to 2018`, `2017 to present`,
	/// or `2020` for a span of one unit.
	pub fn format_long(&self) -> String {
		match &self.end {
			Some(end) if *end == self.start => self.start.format_long(),
			Some(end) => {
				format!("{} to {}", self.start.format_long(), end.format_long())
			}
			None => format!("{} to present", self.start.format_long()),
		}
	}

	/// The instant the span begins, where its start's unit does.
	///
	/// # Errors
	///
	/// Errors where [`PrecisionDate::timestamp`] does.
	pub fn start_instant(&self) -> Result<Timestamp> { self.start.timestamp() }

	/// The instant the span ends, where its end's unit does, `None` while it
	/// is ongoing: `2018` ends at midnight on `2019-01-01`.
	///
	/// # Errors
	///
	/// Errors where [`PrecisionDate::end_timestamp`] does.
	pub fn end_instant(&self) -> Result<Option<Timestamp>> {
		self.end
			.as_ref()
			.map(PrecisionDate::end_timestamp)
			.transpose()
	}

	/// The authoring parser every literal seam reads a range through: a
	/// string as its EDTF interval, a map as its fields, each date a string,
	/// either checked as [`new`](Self::new) checks one.
	pub fn literal_parser() -> LiteralParser {
		LiteralParser::new(|value: &Value| match value {
			Value::Str(text) => Self::parse(text).map(Some),
			Value::Map(fields) => Self::from_fields(fields).map(Some),
			_ => Ok(None),
		})
		.with_hint("an EDTF date range, ie `2016-03/2018-11` or `2016/..`")
		.with_format(|value| match value {
			Value::Map(fields) => Self::from_fields(fields)
				.ok()
				.map(|range| range.to_string().into()),
			_ => None,
		})
	}

	/// The range a map of its fields declares.
	fn from_fields(fields: &Map) -> Result<Self> {
		let date = |name: &str| -> Result<Option<PrecisionDate>> {
			match fields.0.get(name) {
				None | Some(Value::Null) => None.xok(),
				Some(Value::Str(text)) => {
					PrecisionDate::parse(text)?.xsome().xok()
				}
				Some(other) => bevybail!(
					"the date range's `{name}` is `{other}`, expected a date \
					 string, ie `\"2016-03\"`"
				),
			}
		};
		if let Some(field) = fields
			.0
			.keys()
			.find(|field| !matches!(field.as_str(), "start" | "end"))
		{
			bevybail!(
				"a date range has no field `{field}`: its fields are start, end"
			);
		}
		let start = date("start")?
			.ok_or_else(|| bevyhow!("a date range needs its `start`"))?;
		Self::new(start, date("end")?)
	}
}

/// The EDTF interval, `2016-03/2018-11` or `2016/..`.
impl fmt::Display for DateRange {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match &self.end {
			Some(end) => write!(formatter, "{}/{end}", self.start),
			None => write!(formatter, "{}/{}", self.start, Self::OPEN),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn date(text: &str) -> PrecisionDate { PrecisionDate::parse(text).unwrap() }

	fn range(text: &str) -> DateRange { DateRange::parse(text).unwrap() }

	#[crate::test]
	fn an_open_range_is_ongoing() {
		let range = range("2016/..");
		range.is_ongoing().xpect_true();
		range.start.xpect_eq(date("2016"));
		range.end_instant().unwrap().xpect_none();
		range.to_string().xpect_eq("2016/..");
		DateRange::parse("2016-03/2018-11")
			.unwrap()
			.is_ongoing()
			.xpect_false();
	}

	/// The end runs through its unit, so a range ending within its start's
	/// unit is whole, and only an end before the start begins is refused.
	#[crate::test]
	fn date_range_refuses_an_end_before_its_start() {
		DateRange::parse("2018/2016")
			.unwrap_err()
			.to_string()
			.xpect_contains("ends before it starts");
		DateRange::parse("2016-06/2016-03").xpect_err();
		// through the end of 2016, so March is within it
		DateRange::parse("2016-03/2016").xpect_ok();
		DateRange::parse("2016/2016").xpect_ok();
		DateRange::parse("../2016")
			.unwrap_err()
			.to_string()
			.xpect_contains("has no start");
		DateRange::parse("2016")
			.unwrap_err()
			.to_string()
			.xpect_contains("an EDTF interval");
	}

	/// Records are published under this name, whichever crate holds the type.
	#[crate::test]
	fn keeps_its_published_name() {
		DateRange::DEF.as_str().xpect_eq("org.beet.ui#dateRange");
	}

	#[crate::test]
	fn whole_days_hold_their_last() {
		let day = |text: &str| Date::parse(text).unwrap();
		let days = DateRange::days(day("2026-12-14"), day("2026-12-16"));
		days.unwrap().xpect_eq(range("2026-12-14/2026-12-16"));
		range("2026-12-14/2026-12-16")
			.to_days()
			.unwrap()
			.xpect_eq((day("2026-12-14"), day("2026-12-16")));
		DateRange::days(day("2026-12-14"), day("2026-12-14")).xpect_ok();
		DateRange::days(day("2026-12-16"), day("2026-12-14")).xpect_err();
		for text in [
			"2026-12-14/..",
			"2026-12/2026-12-16",
			"2026-12-14/2026",
			"2026-12-14/2026-12-16T09:00:00Z",
		] {
			range(text).to_days().xpect_err();
		}
	}

	#[crate::test]
	fn format_long_spells_the_span() {
		range("2020/2020").format_long().xpect_eq("2020");
		range("2016-03/2018")
			.format_long()
			.xpect_eq("March 2016 to 2018");
		range("2017/..").format_long().xpect_eq("2017 to present");
	}

	/// An end compares as the instant its unit ends, so a coarser end is the
	/// later one, the order `DateRange.end` sorts by.
	#[crate::test]
	fn ends_at_the_end_of_its_unit() {
		let end = |text: &str| range(text).end_instant().unwrap().unwrap();
		end("2016/2018").xpect_greater_than(end("2016/2018-06"));
		end("2016/2018").xpect_eq(end("2016/2018-12-31"));
		end("2016/2018").xpect_eq(date("2019").timestamp().unwrap());
	}
}
