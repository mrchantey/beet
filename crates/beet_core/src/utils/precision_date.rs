use crate::prelude::*;
use core::cmp::Ordering;
use core::fmt;

/// A date at the precision it was written: a year, a month, a day or an
/// instant, so an authored `2016` stays `2016` rather than becoming the first
/// of January.
///
/// The authoring type, read by a lenient [`parse`](Self::parse) of `2016`,
/// `2016-03`, `2016-03-14` or an RFC 3339 datetime, whose offset normalizes to
/// UTC. A machine's day is a [`Date`] and its instant a [`Timestamp`], each
/// strict about its one form.
///
/// ## Order
///
/// Two dates compare at the coarser of their precisions, a tie putting the
/// coarser first, so `2016` sorts just before `2016-01-01`, which sorts before
/// `2016-01-02`. In effect a date stands for the start of its unit, `2016` for
/// `2016-01-01`, while staying a different value: [`Eq`] and [`Hash`] see the
/// variant. For years `0000` to `9999` the calendar variants' string order is
/// this order, which a table key relies on.
///
/// ## Precision
///
/// Truncating to a coarser precision is infallible, widening to the start of a
/// finer unit is checked, since `Year(i64::MAX)` has no first day.
///
/// Reflect-opaque, serde as its string and schema a string with no `datetime`
/// format, since a partial date is not one, for the reasons [`Date`] is.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// let year = PrecisionDate::parse("2016").unwrap();
/// let day = PrecisionDate::parse("2016-01-01").unwrap();
/// year.to_string().xpect_eq("2016");
/// (year < day).xpect_true();
/// year.timestamp().unwrap().xpect_eq(day.timestamp().unwrap());
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, PartialEq, Hash)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub enum PrecisionDate {
	/// A year, ie `2016`.
	Year(Year),
	/// A month of a year, ie `2016-03`.
	YearMonth(YearMonth),
	/// A day, ie `2016-03-14`.
	YearMonthDay(Date),
	/// An instant, ie `2016-03-14T14:00:00Z`.
	YearMonthDayTime(Timestamp),
}

/// The unit a [`PrecisionDate`] was written at, ordered coarse to fine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
pub enum DatePrecision {
	/// A [`Year`].
	Year,
	/// A [`YearMonth`].
	YearMonth,
	/// A [`Date`].
	YearMonthDay,
	/// A [`Timestamp`].
	YearMonthDayTime,
}

impl PrecisionDate {
	/// Parse a date at the precision its text names: `2016`, `2016-03`,
	/// `2016-03-14` or an RFC 3339 datetime, its offset normalized to UTC so
	/// the day may shift with it.
	///
	/// # Errors
	///
	/// Errors on any other shape, a datetime without an offset included, since
	/// it names no instant.
	pub fn parse(text: &str) -> Result<Self> {
		if let Ok(year) = Year::parse(text) {
			return Self::Year(year).xok();
		}
		if let Ok(month) = YearMonth::parse(text) {
			return Self::YearMonth(month).xok();
		}
		if let Ok(day) = Date::parse(text) {
			return Self::YearMonthDay(day).xok();
		}
		match (Timestamp::parse_rfc3339(text), text.contains('T')) {
			(Some(timestamp), _) => Self::YearMonthDayTime(timestamp).xok(),
			(None, true) => bevybail!(
				"`{text}` is not a datetime, expected RFC 3339 with an \
				offset, ie `2016-03-14T14:00:00Z`"
			),
			(None, false) => bevybail!(
				"`{text}` is not a date, expected `2016`, `2016-03`, \
				`2016-03-14` or an RFC 3339 datetime"
			),
		}
	}

	/// The unit this date was written at.
	pub fn precision(&self) -> DatePrecision {
		match self {
			Self::Year(_) => DatePrecision::Year,
			Self::YearMonth(_) => DatePrecision::YearMonth,
			Self::YearMonthDay(_) => DatePrecision::YearMonthDay,
			Self::YearMonthDayTime(_) => DatePrecision::YearMonthDayTime,
		}
	}

	/// This date at `precision` or coarser, the unit it falls in: a day
	/// truncated to a month is its month, a year truncated to a day is itself.
	pub fn truncate(&self, precision: DatePrecision) -> Self {
		match (*self, precision) {
			(date, precision) if date.precision() <= precision => date,
			(Self::YearMonth(month), _) => Self::Year(month.into()),
			(Self::YearMonthDay(day), DatePrecision::Year) => {
				Self::Year(day.into())
			}
			(Self::YearMonthDay(day), _) => Self::YearMonth(day.into()),
			(Self::YearMonthDayTime(timestamp), precision) => {
				Self::YearMonthDay(timestamp.into()).truncate(precision)
			}
			// a year is the coarsest, caught by the first arm
			(Self::Year(_), _) => *self,
		}
	}

	/// This date at `precision` or finer, the start of its unit: a year
	/// widened to a day is its first of January, a day widened to a year is
	/// itself.
	///
	/// # Errors
	///
	/// Errors when the start lies outside the finer type's range, ie
	/// `Year(i64::MAX)` has no first month.
	pub fn widen(&self, precision: DatePrecision) -> Result<Self> {
		match *self {
			date if date.precision() >= precision => date.xok(),
			Self::Year(year) => {
				Self::YearMonth(year.first_month()?).widen(precision)
			}
			Self::YearMonth(month) => {
				Self::YearMonthDay(month.first_day()?).widen(precision)
			}
			Self::YearMonthDay(day) => {
				Self::YearMonthDayTime(day.timestamp()).xok()
			}
			// an instant is the finest, caught by the first arm
			Self::YearMonthDayTime(_) => (*self).xok(),
		}
	}

	/// The instant this date's unit begins, UTC: `2016` is midnight on
	/// `2016-01-01`.
	///
	/// # Errors
	///
	/// Errors where [`widen`](Self::widen) does.
	pub fn timestamp(&self) -> Result<Timestamp> {
		match self.widen(DatePrecision::YearMonthDayTime)? {
			Self::YearMonthDayTime(timestamp) => timestamp.xok(),
			// `widen` to the finest precision always lands on an instant
			other => bevybail!("{other} did not widen to an instant"),
		}
	}

	/// The instant this date's unit ends, which is where the next one begins:
	/// `2016` ends at midnight on `2017-01-01`, an instant at itself.
	///
	/// # Errors
	///
	/// Errors when the next unit lies outside the range of its type, as
	/// [`timestamp`](Self::timestamp) does.
	pub fn end_timestamp(&self) -> Result<Timestamp> {
		let next = match *self {
			Self::Year(year) => {
				year.0.checked_add(1).map(|next| Self::Year(Year(next)))
			}
			Self::YearMonth(month) => month
				.0
				.checked_add(1)
				.map(|next| Self::YearMonth(YearMonth(next))),
			Self::YearMonthDay(day) => day
				.timestamp()
				.millis()
				.checked_add(Date::MILLIS_PER_DAY)
				.map(|millis| {
					Self::YearMonthDayTime(Timestamp::from_millis(millis))
				}),
			Self::YearMonthDayTime(timestamp) => {
				return timestamp.xok();
			}
		};
		next.ok_or_else(|| bevyhow!("{self} has no end in range"))?
			.timestamp()
	}

	/// This date spelled for a reader at its own precision: `2016`,
	/// `March 2016`, `14 March 2016` or `14 March 2016, 14:00` (UTC).
	pub fn format_long(&self) -> String {
		match self {
			Self::Year(year) => year.year().to_string(),
			Self::YearMonth(month) => month.format_long(),
			Self::YearMonthDay(day) => day.format_long(),
			Self::YearMonthDayTime(timestamp) => {
				let (hour, min, ..) = timestamp.civil_time();
				let day = Date::from(*timestamp).format_long();
				format!("{day}, {hour:02}:{min:02}")
			}
		}
	}

	/// The count of units since that unit's zero, comparable between two
	/// dates of one precision.
	fn units(&self) -> i64 {
		match self {
			Self::Year(year) => year.year(),
			Self::YearMonth(month) => month.months(),
			Self::YearMonthDay(day) => day.days(),
			Self::YearMonthDayTime(timestamp) => timestamp.millis(),
		}
	}
}

/// The module docs' order: compared at the coarser precision, the coarser
/// first on a tie.
impl Ord for PrecisionDate {
	fn cmp(&self, other: &Self) -> Ordering {
		let coarser = self.precision().min(other.precision());
		self.truncate(coarser)
			.units()
			.cmp(&other.truncate(coarser).units())
			.then_with(|| self.precision().cmp(&other.precision()))
	}
}

impl PartialOrd for PrecisionDate {
	fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
		Some(self.cmp(other))
	}
}

/// Each variant at its own precision, an instant as RFC 3339 in `Z`, its
/// fraction only where it has one.
impl fmt::Display for PrecisionDate {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			Self::Year(year) => year.fmt(formatter),
			Self::YearMonth(month) => month.fmt(formatter),
			Self::YearMonthDay(day) => day.fmt(formatter),
			Self::YearMonthDayTime(timestamp)
				if timestamp.millis().rem_euclid(1_000) == 0 =>
			{
				formatter.write_str(&timestamp.format_iso8601_secs())
			}
			Self::YearMonthDayTime(timestamp) => {
				formatter.write_str(&timestamp.format_iso8601())
			}
		}
	}
}

impl From<Year> for PrecisionDate {
	fn from(year: Year) -> Self { Self::Year(year) }
}

impl From<YearMonth> for PrecisionDate {
	fn from(month: YearMonth) -> Self { Self::YearMonth(month) }
}

impl From<Date> for PrecisionDate {
	fn from(day: Date) -> Self { Self::YearMonthDay(day) }
}

impl From<Timestamp> for PrecisionDate {
	fn from(timestamp: Timestamp) -> Self { Self::YearMonthDayTime(timestamp) }
}

/// A calendar year, ie `2016`: the year number itself, `0` being 1 BCE as
/// ISO 8601 counts, negative before it.
///
/// Spelled with at least four digits, a negative year signed, and serde as
/// that string, as [`Date`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, PartialEq, Hash)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct Year(i64);

impl Year {
	/// The year `year`, `0` being 1 BCE.
	pub fn new(year: i64) -> Self { Self(year) }

	/// The year number.
	pub fn year(&self) -> i64 { self.0 }

	/// Parse `YYYY`, at least four digits, a leading `-` a negative year.
	///
	/// # Errors
	///
	/// Errors on any other shape, unpadded included.
	pub fn parse(text: &str) -> Result<Self> {
		text.parse::<i64>()
			.ok()
			.map(Self)
			.filter(|year| year.to_string() == text)
			.ok_or_else(|| bevyhow!("`{text}` is not a year, expected YYYY"))
	}

	/// January of this year.
	///
	/// # Errors
	///
	/// Errors when the month count overflows, a year beyond `i64::MAX / 12`.
	pub fn first_month(&self) -> Result<YearMonth> {
		self.0
			.checked_mul(12)
			.map(YearMonth)
			.ok_or_else(|| bevyhow!("year {} has no months in range", self.0))
	}
}

/// The year `month` falls in.
impl From<YearMonth> for Year {
	fn from(month: YearMonth) -> Self { Self(month.0.div_euclid(12)) }
}

/// The year `day` falls in.
impl From<Date> for Year {
	fn from(day: Date) -> Self { Self(day.civil().0) }
}

/// `YYYY`, a negative year as ISO 8601 writes it, ie `-0044`.
impl fmt::Display for Year {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let sign = if self.0 < 0 { "-" } else { "" };
		write!(formatter, "{sign}{:04}", self.0.unsigned_abs())
	}
}

/// A month of a year, ie `2016-03`: the months since January of year `0`.
///
/// Spelled `YYYY-MM` and serde as that string, as [`Date`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, PartialEq, Hash)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct YearMonth(i64);

impl YearMonth {
	/// The month `month` of `year`, `1..=12`.
	///
	/// # Errors
	///
	/// Errors on a month outside `1..=12` or a year whose months overflow.
	pub fn new(year: i64, month: u32) -> Result<Self> {
		if !(1..=12).contains(&month) {
			bevybail!("{year}-{month} is not a calendar month");
		}
		Year(year)
			.first_month()?
			.0
			.checked_add(month as i64 - 1)
			.map(Self)
			.ok_or_else(|| bevyhow!("{year}-{month} is out of range"))
	}

	/// The months since January of year `0`.
	pub fn months(&self) -> i64 { self.0 }

	/// This month's `(year, month)`, the month `1..=12`.
	pub fn civil(&self) -> (i64, u32) {
		(self.0.div_euclid(12), self.0.rem_euclid(12) as u32 + 1)
	}

	/// Parse `YYYY-MM`, the one spelling this type writes.
	///
	/// # Errors
	///
	/// Errors on any other shape, unpadded fields included.
	pub fn parse(text: &str) -> Result<Self> {
		let (sign, rest) = match text.strip_prefix('-') {
			Some(rest) => (-1, rest),
			None => (1, text),
		};
		rest.split_once('-')
			.and_then(|(year, month)| {
				Self::new(
					sign * year.parse::<i64>().ok()?,
					month.parse::<u32>().ok()?,
				)
				.ok()
			})
			.filter(|month| month.to_string() == text)
			.ok_or_else(|| {
				bevyhow!("`{text}` is not a month, expected YYYY-MM")
			})
	}

	/// The first day of this month.
	///
	/// # Errors
	///
	/// Errors outside [`Date`]'s range.
	pub fn first_day(&self) -> Result<Date> {
		let (year, month) = self.civil();
		Date::from_civil(year, month, 1)
	}

	/// This month spelled for a reader, ie `March 2016`.
	pub fn format_long(&self) -> String {
		let (year, month) = self.civil();
		// `civil`'s month is always 1..=12
		let month = Date::month_name(month).unwrap_or_default();
		format!("{month} {year}")
	}
}

/// The month `day` falls in.
impl From<Date> for YearMonth {
	fn from(day: Date) -> Self {
		let (year, month, _) = day.civil();
		// a day's year is within `Date`'s range, far inside a month count's
		Self(year * 12 + month as i64 - 1)
	}
}

/// `YYYY-MM`, a negative year as ISO 8601 writes it, ie `-0044-03`.
impl fmt::Display for YearMonth {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let (year, month) = self.civil();
		write!(formatter, "{}-{month:02}", Year(year))
	}
}

/// [`FromStr`](core::str::FromStr) through the type's `parse`, and serde as
/// its [`Display`](fmt::Display) string read back the same way.
macro_rules! string_serde {
	($($ty:ty),*) => {$(
		impl core::str::FromStr for $ty {
			type Err = BevyError;
			fn from_str(text: &str) -> Result<Self> { Self::parse(text) }
		}

		#[cfg(feature = "serde")]
		impl serde::Serialize for $ty {
			fn serialize<S: serde::Serializer>(
				&self,
				serializer: S,
			) -> core::result::Result<S::Ok, S::Error> {
				serializer.collect_str(self)
			}
		}

		#[cfg(feature = "serde")]
		impl<'de> serde::Deserialize<'de> for $ty {
			fn deserialize<D: serde::Deserializer<'de>>(
				deserializer: D,
			) -> core::result::Result<Self, D::Error> {
				let text = <alloc::borrow::Cow<str>>::deserialize(deserializer)?;
				Self::parse(&text).map_err(serde::de::Error::custom)
			}
		}
	)*};
}

string_serde!(PrecisionDate, Year, YearMonth, Date);

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn date(text: &str) -> PrecisionDate { PrecisionDate::parse(text).unwrap() }

	#[crate::test]
	fn parses_each_precision() {
		date("2026").xpect_eq(Year::new(2026).into());
		date("2026-12").xpect_eq(YearMonth::new(2026, 12).unwrap().into());
		date("2026-12-14")
			.xpect_eq(Date::from_civil(2026, 12, 14).unwrap().into());
		date("2026-12-14T14:00:00Z")
			.precision()
			.xpect_eq(DatePrecision::YearMonthDayTime);
		date("-0044").xpect_eq(Year::new(-44).into());
		date("-0044-03").to_string().xpect_eq("-0044-03");
		for bad in ["26", "2026-1", "2026-13", "2026-02-30", "someday", ""] {
			PrecisionDate::parse(bad).xpect_err();
		}
	}

	#[crate::test]
	fn refuses_a_datetime_without_an_offset() {
		PrecisionDate::parse("2026-12-14T14:00:00")
			.unwrap_err()
			.to_string()
			.xpect_contains("with an offset");
	}

	/// The offset is read as the instant it names, the day shifting with it.
	#[crate::test]
	fn normalizes_an_offset_to_utc() {
		date("2026-12-15T08:00:00+10:00")
			.to_string()
			.xpect_eq("2026-12-14T22:00:00Z");
	}

	#[crate::test]
	fn orders_across_precisions() {
		let ordered = [
			"2015-12-31T23:59:59.999Z",
			"2016",
			"2016-01",
			"2016-01-01",
			"2016-01-01T00:00:00Z",
			"2016-01-01T00:00:01Z",
			"2016-01-02",
			"2016-02",
			"2016-12-31",
			"2017",
		]
		.map(date);
		for pair in ordered.windows(2) {
			pair[0].xpect_less_than(pair[1]);
		}
		let mut shuffled = ordered;
		shuffled.reverse();
		shuffled.sort();
		shuffled.xpect_eq(ordered);
		// equal starts, different values
		(date("2016") == date("2016-01-01")).xpect_false();
	}

	#[crate::test]
	fn truncates_infallibly_widens_checked() {
		let instant = date("2016-03-14T14:00:00Z");
		instant
			.truncate(DatePrecision::YearMonthDay)
			.xpect_eq(date("2016-03-14"));
		instant
			.truncate(DatePrecision::YearMonth)
			.xpect_eq(date("2016-03"));
		instant.truncate(DatePrecision::Year).xpect_eq(date("2016"));
		// truncating to a finer precision is the date itself
		date("2016")
			.truncate(DatePrecision::YearMonthDay)
			.xpect_eq(date("2016"));
		date("2016")
			.widen(DatePrecision::YearMonthDay)
			.unwrap()
			.xpect_eq(date("2016-01-01"));
		date("2016-03")
			.timestamp()
			.unwrap()
			.xpect_eq(date("2016-03-01T00:00:00Z").timestamp().unwrap());
		PrecisionDate::Year(Year::new(i64::MAX))
			.widen(DatePrecision::YearMonth)
			.xpect_err();
		PrecisionDate::Year(Year::new(i64::MAX / 12))
			.widen(DatePrecision::YearMonthDay)
			.xpect_err();
	}

	/// A unit ends where the next begins, so a year and its last day end
	/// together, and an instant ends at itself.
	#[crate::test]
	fn ends_where_the_next_unit_begins() {
		let end = |text: &str| date(text).end_timestamp().unwrap();
		let new_year = date("2017-01-01").timestamp().unwrap();
		end("2016").xpect_eq(new_year);
		end("2016-12").xpect_eq(new_year);
		end("2016-12-31").xpect_eq(new_year);
		end("2016-02").xpect_eq(date("2016-03").timestamp().unwrap());
		end("2016-03-14T14:00:00Z")
			.xpect_eq(date("2016-03-14T14:00:00Z").timestamp().unwrap());
		PrecisionDate::Year(Year::new(i64::MAX))
			.end_timestamp()
			.xpect_err();
	}

	#[crate::test]
	fn formats_at_its_precision() {
		for text in [
			"2016",
			"2016-03",
			"2016-03-14",
			"2016-03-14T14:00:00Z",
			"2016-03-14T14:00:00.250Z",
		] {
			date(text).to_string().xpect_eq(text);
		}
		date("2016").format_long().xpect_eq("2016");
		date("2016-03").format_long().xpect_eq("March 2016");
		date("2016-03-14").format_long().xpect_eq("14 March 2016");
		date("2016-03-14T14:00:00Z")
			.format_long()
			.xpect_eq("14 March 2016, 14:00");
	}

	#[crate::test]
	fn string_order_is_ord() {
		let texts = [
			"0999",
			"1969-12-31",
			"1970",
			"1970-01",
			"1970-01-01",
			"2016-01-31",
			"2016-02",
			"2016-02-01",
			"2016-10",
			"2016-10-09",
			"9999-12-31",
		];
		for left in texts {
			for right in texts {
				date(left).cmp(&date(right)).xpect_eq(left.cmp(right));
			}
		}
	}

	/// Each unit is its own string in serde, the precision surviving the
	/// round trip, and the schema reads it as one.
	#[cfg(feature = "serde")]
	#[crate::test]
	async fn serde_is_the_date_string() {
		for text in ["2016", "2016-03", "2016-03-14", "2016-03-14T14:00:00Z"] {
			let mut value = Value::from_serde(date(text)).unwrap();
			value.clone().xpect_eq(Value::Str(text.into()));
			ValueSchema::of::<PrecisionDate>()
				.assert_valid("date", &mut value)
				.await
				.unwrap();
			value
				.into_serde::<PrecisionDate>()
				.unwrap()
				.xpect_eq(date(text));
		}
	}
}
