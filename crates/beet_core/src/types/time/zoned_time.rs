//! Wall clocks: an instant read in an IANA time zone.
//!
//! The zones are compiled in, so a host's own time zone database, or its lack
//! of one on wasm and bare metal, never changes an answer.
use crate::prelude::*;
use jiff::civil;
use jiff::tz::TimeZone;
use jiff::tz::TimeZoneDatabase;

/// An IANA time zone name, ie `Australia/Sydney`, checked when parsed.
///
/// ```
/// # use beet_core::prelude::*;
/// TimeZoneId::parse("australia/sydney")
/// 	.unwrap()
/// 	.as_str()
/// 	.xpect_eq("Australia/Sydney");
/// TimeZoneId::parse("Australia/Wollongong").unwrap_err();
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[reflect(Debug, PartialEq, Hash)]
#[reflect(@ValueSchema::String(StringSchema::default()))]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct TimeZoneId(SmolStr);

impl TimeZoneId {
	/// Parse a zone's name in either case, kept as the database spells it.
	///
	/// # Errors
	/// Errors on a name the database does not hold, an offset included.
	pub fn parse(name: &str) -> Result<Self> {
		match Self::find(name)?.iana_name() {
			Some(name) => Self(name.into()).xok(),
			None => bevybail!("the time zone `{name}` has no IANA name"),
		}
	}

	/// Coordinated universal time, `UTC`.
	pub fn utc() -> Self { Self(SmolStr::new_static("UTC")) }

	fn find(name: &str) -> Result<TimeZone> {
		TimeZoneDatabase::bundled()
			.get(name)
			.ok()
			.filter(|zone| !zone.is_unknown())
			.ok_or_else(|| {
				bevyhow!(
					"`{name}` is not an IANA time zone, ie `Australia/Sydney`"
				)
			})
	}
}

/// An instant and the zone its wall clock is read in.
///
/// ```
/// # use beet_core::prelude::*;
/// let zone = TimeZoneId::parse("Australia/Sydney").unwrap();
/// let time = ZonedTime::from_local("2026-12-14T09:00", zone).unwrap();
/// time.at.format_iso8601_secs().xpect_eq("2026-12-13T22:00:00Z");
/// time.format_rfc3339()
/// 	.unwrap()
/// 	.xpect_eq("2026-12-14T09:00:00+11:00");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct ZonedTime {
	/// The instant.
	pub at: Timestamp,
	/// The zone whose wall clock reads it.
	pub zone: TimeZoneId,
}

impl ZonedTime {
	/// The instant `at` read in `zone`.
	pub fn new(at: Timestamp, zone: TimeZoneId) -> Self { Self { at, zone } }

	/// The instant a wall clock in `zone` reads `local`, ie `2026-12-14T09:00`
	/// with optional seconds.
	///
	/// Where the clocks go back and read `local` twice it is the first, and
	/// where they go forward and skip it, as far past the gap as `local` is
	/// into it, as calendars do (RFC 5545).
	///
	/// # Errors
	/// Errors on any other shape, an offset included since the zone decides
	/// it, and outside the years -9999 to 9999.
	pub fn from_local(local: &str, zone: TimeZoneId) -> Result<Self> {
		let is_local = local.split_once('T').is_some_and(|(_, time)| {
			time.bytes()
				.all(|byte| matches!(byte, b'0'..=b'9' | b':' | b'.'))
		});
		local
			.parse::<civil::DateTime>()
			.ok()
			.filter(|_| is_local)
			.ok_or_else(|| {
				bevyhow!(
					"`{local}` is not a wall clock time, ie `2026-12-14T09:00`"
				)
			})?
			.xmap(|local| Self::from_civil(local, zone))
	}

	/// The instant `date` begins in `zone`.
	///
	/// # Errors
	/// Errors outside the years -9999 to 9999.
	pub fn start_of_day(date: Date, zone: TimeZoneId) -> Result<Self> {
		let (year, month, day) = date.civil();
		let out_of_range =
			|| bevyhow!("`{date}` is out of a time zone's range");
		let year = i16::try_from(year).map_err(|_| out_of_range())?;
		civil::Date::new(year, month as i8, day as i8)
			.map_err(|_| out_of_range())?
			.at(0, 0, 0, 0)
			.xmap(|local| Self::from_civil(local, zone))
	}

	/// The wall clock's reading, ie `2026-12-14T09:00:00`.
	///
	/// # Errors
	/// Errors outside the years -9999 to 9999, as each reading here does.
	pub fn format_local(&self) -> Result<String> {
		let local = self.civil()?.0;
		format!("{}", local.strftime("%Y-%m-%dT%H:%M:%S")).xok()
	}

	/// The wall clock's reading and its offset from UTC, ie
	/// `2026-12-14T09:00:00+11:00`.
	///
	/// # Errors
	/// As [`format_local`](Self::format_local).
	pub fn format_rfc3339(&self) -> Result<String> {
		let (_, offset_minutes) = self.civil()?;
		let sign = if offset_minutes < 0 { '-' } else { '+' };
		let minutes = offset_minutes.unsigned_abs();
		format!(
			"{}{sign}{:02}:{:02}",
			self.format_local()?,
			minutes / 60,
			minutes % 60
		)
		.xok()
	}

	/// The day the wall clock reads.
	///
	/// # Errors
	/// As [`format_local`](Self::format_local).
	pub fn date(&self) -> Result<Date> {
		let (local, _) = self.civil()?;
		Date::from_civil(
			local.year() as i64,
			local.month() as u32,
			local.day() as u32,
		)
	}

	fn from_civil(local: civil::DateTime, zone: TimeZoneId) -> Result<Self> {
		TimeZoneId::find(zone.as_str())?
			.to_ambiguous_timestamp(local)
			.compatible()
			.map(|at| Self {
				at: Timestamp::from_millis(at.as_millisecond()),
				zone: zone.clone(),
			})
			.map_err(|err| bevyhow!("`{local}` in {zone}: {err}"))
	}

	/// The wall clock's reading, and its offset from UTC in whole minutes.
	fn civil(&self) -> Result<(civil::DateTime, i32)> {
		let at = jiff::Timestamp::from_millisecond(self.at.millis())
			.map_err(|err| bevyhow!("an instant in {}: {err}", self.zone))?;
		let zone = TimeZoneId::find(self.zone.as_str())?;
		let offset = zone.to_offset(at);
		(offset.to_datetime(at), offset.seconds() / 60).xok()
	}
}

/// From one zoned time up to but excluding another, each end in a zone of its
/// own, as a flight's are.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct TimeSpan {
	/// The first instant of the span.
	pub start: ZonedTime,
	/// The instant the span ends before.
	pub end: ZonedTime,
}

impl TimeSpan {
	/// The span from `start` up to `end`.
	///
	/// # Errors
	/// Errors where `end` is before `start`.
	pub fn new(start: ZonedTime, end: ZonedTime) -> Result<Self> {
		TimeRange::new(start.at, end.at)?;
		Self { start, end }.xok()
	}

	/// The instants alone.
	pub fn range(&self) -> TimeRange {
		TimeRange {
			since: self.start.at,
			until: self.end.at,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn sydney() -> TimeZoneId { TimeZoneId::parse("Australia/Sydney").unwrap() }

	fn local(text: &str) -> ZonedTime {
		ZonedTime::from_local(text, sydney()).unwrap()
	}

	#[crate::test]
	fn checks_a_zones_name() {
		TimeZoneId::parse("AUSTRALIA/sydney")
			.unwrap()
			.xpect_eq(sydney());
		TimeZoneId::parse("UTC")
			.unwrap()
			.xpect_eq(TimeZoneId::utc());
		for name in ["", "Sydney", "+10:00", "Mars/Olympus", "Etc/Unknown"] {
			TimeZoneId::parse(name)
				.unwrap_err()
				.to_string()
				.xpect_contains("not an IANA time zone");
		}
	}

	#[crate::test]
	fn reads_and_writes_a_wall_clock() {
		let summer = local("2026-12-14T09:00");
		summer
			.at
			.format_iso8601_secs()
			.xpect_eq("2026-12-13T22:00:00Z");
		summer
			.format_local()
			.unwrap()
			.xpect_eq("2026-12-14T09:00:00");
		summer.date().unwrap().to_string().xpect_eq("2026-12-14");
		local("2026-07-01T09:00:30")
			.format_rfc3339()
			.unwrap()
			.xpect_eq("2026-07-01T09:00:30+10:00");
		// an offset west of UTC, and one of a part hour
		let read = |zone: &str| {
			ZonedTime::new(summer.at, TimeZoneId::parse(zone).unwrap())
				.format_rfc3339()
				.unwrap()
		};
		read("America/St_Johns").xpect_eq("2026-12-13T18:30:00-03:30");
		read("UTC").xpect_eq("2026-12-13T22:00:00+00:00");
	}

	/// The zone decides the offset, so one written beside it is refused
	/// rather than dropped.
	#[crate::test]
	fn refuses_anything_but_a_wall_clock() {
		for text in [
			"2026-12-14",
			"2026-12-14T09:00Z",
			"2026-12-14T09:00+11:00",
			"2026-12-14T09:00[Australia/Sydney]",
			"2026-02-30T09:00",
			"09:00",
			"",
		] {
			ZonedTime::from_local(text, sydney())
				.unwrap_err()
				.to_string()
				.xpect_contains("not a wall clock time");
		}
	}

	#[crate::test]
	fn settles_a_clock_change() {
		// 2:30 happens twice as daylight saving ends, the first still in it
		local("2026-04-05T02:30")
			.format_rfc3339()
			.unwrap()
			.xpect_eq("2026-04-05T02:30:00+11:00");
		// and never as it starts
		local("2026-10-04T02:30")
			.format_rfc3339()
			.unwrap()
			.xpect_eq("2026-10-04T03:30:00+11:00");
	}

	#[crate::test]
	fn starts_a_day() {
		let start = |date: &str, zone: &str| {
			ZonedTime::start_of_day(
				Date::parse(date).unwrap(),
				TimeZoneId::parse(zone).unwrap(),
			)
		};
		start("2026-12-14", "Australia/Sydney")
			.unwrap()
			.xpect_eq(local("2026-12-14T00:00"));
		// midnight skipped, so the day begins at one
		start("2026-09-06", "America/Santiago")
			.unwrap()
			.format_local()
			.unwrap()
			.xpect_eq("2026-09-06T01:00:00");
		start("20260-01-01", "UTC").xpect_err();
	}

	#[crate::test]
	fn refuses_an_instant_outside_its_years() {
		ZonedTime::new(Timestamp::from_millis(i64::MAX), sydney())
			.format_local()
			.xpect_err();
	}

	#[crate::test]
	fn spans_two_zones() {
		let landing = ZonedTime::from_local(
			"2026-12-14T06:00",
			TimeZoneId::parse("America/Los_Angeles").unwrap(),
		)
		.unwrap();
		let flight =
			TimeSpan::new(local("2026-12-14T11:00"), landing.clone()).unwrap();
		flight.range().contains(landing.at).xpect_false();
		TimeSpan::new(landing, local("2026-12-14T11:00")).xpect_err();
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	async fn serde_checks_the_zone() {
		let time = local("2026-12-14T09:00");
		let mut value = Value::from_serde(&time).unwrap();
		ValueSchema::of::<ZonedTime>()
			.assert_valid("time", &mut value)
			.await
			.unwrap();
		value.into_serde::<ZonedTime>().unwrap().xpect_eq(time);
		json_ext::from_str::<ZonedTime>(r#"{"at":0,"zone":"Mars/Olympus"}"#)
			.unwrap_err()
			.to_string()
			.xpect_contains("not an IANA time zone");
	}
}
