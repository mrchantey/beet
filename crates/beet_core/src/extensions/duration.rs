use crate::prelude::*;
use extend::ext;

/// Serde for a [`Duration`] as a unit-suffixed string, eg `"1.5s"` or `"800ms"` — the
/// format [`Duration::from_human_str`] parses and a [`Duration`] markup attribute coerces
/// from. Use via `#[serde(with = "beet_core::prelude::duration_str")]`.
///
/// Serialization always writes a seconds string (`"1.5s"`). Deserialization REQUIRES a
/// unit: a bare number (a JSON number `1.5`, or a unit-less string `"1.5"`) errors rather
/// than silently assuming seconds. Reflect renders a [`Duration`] as this same string, so a
/// model authoring a value against the reflected tool schema emits one the deserializer
/// accepts. Upstreamed here so any crate serializing a wire/config [`Duration`] adopts the
/// same unit-required shape rather than re-deriving a lenient one.
#[cfg(feature = "serde")]
pub mod duration_str {
	use crate::prelude::*;
	use core::fmt;
	use serde::Deserializer;
	use serde::Serializer;
	use serde::de::Visitor;

	/// Serialize as a unit-suffixed seconds string, eg `"1.5s"`.
	pub fn serialize<S>(
		duration: &Duration,
		serializer: S,
	) -> Result<S::Ok, S::Error>
	where
		S: Serializer,
	{
		serializer.serialize_str(&format!("{}s", duration.as_secs_f64()))
	}

	/// Deserialize a unit-suffixed string like `"1.5s"`. A bare number — a JSON number
	/// or a unit-less string like `"1.5"` — errors, so a unit is always required.
	pub fn deserialize<'de, D>(deserializer: D) -> Result<Duration, D::Error>
	where
		D: Deserializer<'de>,
	{
		deserializer.deserialize_str(DurationVisitor)
	}

	struct DurationVisitor;

	impl Visitor<'_> for DurationVisitor {
		type Value = Duration;

		fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
			f.write_str("a unit-suffixed duration like \"1.5s\" or \"800ms\"")
		}

		fn visit_str<E>(self, value: &str) -> Result<Duration, E>
		where
			E: serde::de::Error,
		{
			Duration::from_human_str(value).ok_or_else(|| {
				E::custom(format!(
					"expected a unit-suffixed duration like \"1.5s\" or \"800ms\", got {value:?}"
				))
			})
		}
	}
}

/// Nanoseconds in a second.
const NANOS_PER_SEC: u128 = 1_000_000_000;

/// The units of a human duration string, smallest first, each in nanoseconds.
const HUMAN_UNITS: [(&str, u128); 7] = [
	("ns", 1),
	("us", 1_000),
	("ms", 1_000_000),
	("s", NANOS_PER_SEC),
	("m", 60 * NANOS_PER_SEC),
	("h", 60 * 60 * NANOS_PER_SEC),
	("d", 24 * 60 * 60 * NANOS_PER_SEC),
];

/// Extension trait for [`Duration`] providing convenient constructors and
/// its human string form.
#[ext]
pub impl Duration {
	/// Creates a duration from hours, minutes, and seconds.
	///
	/// # Examples
	///
	/// ```
	/// use beet_core::prelude::*;
	///
	/// let duration = Duration::from_hms(1, 30, 45);
	/// assert_eq!(duration.as_secs(), 5445); // 1*3600 + 30*60 + 45
	/// ```
	fn from_hms(hour: u64, minute: u64, second: u64) -> Duration {
		Duration::from_secs(hour * 3600 + minute * 60 + second)
	}

	/// Parse a human duration like `"50ms"`, `"1.5s"`, `"2m"`, `"1h"` or `"7d"`. The
	/// unit (`ns`, `us`/`µs`, `ms`, `s`, `m`, `h`, `d`) is required; returns `None` on a
	/// missing or unknown unit, so a bare number is never silently assumed to be seconds.
	/// A whole number is exact, a fraction rounds to the nearest nanosecond.
	/// Shared by markup attribute coercion and the drive-command wire serde.
	fn from_human_str(string: &str) -> Option<Duration> {
		let string = string.trim();
		let split = string
			.find(|c: char| !c.is_ascii_digit() && c != '.')
			.unwrap_or(string.len());
		let (number, unit) = string.split_at(split);
		let unit = match unit.trim() {
			"µs" => "us",
			unit => unit,
		};
		let (_, unit_nanos) =
			HUMAN_UNITS.iter().find(|(name, _)| *name == unit)?;
		match number.parse::<u128>() {
			Ok(count) => {
				let nanos = count.checked_mul(*unit_nanos)?;
				Duration::new(
					u64::try_from(nanos / NANOS_PER_SEC).ok()?,
					(nanos % NANOS_PER_SEC) as u32,
				)
				.xmap(Some)
			}
			Err(_) => Duration::try_from_secs_f64(
				number.parse::<f64>().ok()? * *unit_nanos as f64
					/ NANOS_PER_SEC as f64,
			)
			.ok(),
		}
	}

	/// The shortest exact form [`from_human_str`](DurationExt::from_human_str)
	/// reads back: a whole count of the largest unit dividing it.
	///
	/// ```
	/// use beet_core::prelude::*;
	///
	/// assert_eq!(Duration::from_secs(30).to_human_str(), "30s");
	/// assert_eq!(Duration::from_millis(1500).to_human_str(), "1500ms");
	/// assert_eq!(Duration::ZERO.to_human_str(), "0s");
	/// ```
	fn to_human_str(&self) -> String {
		let nanos = self.as_nanos();
		if nanos == 0 {
			return "0s".into();
		}
		// nanoseconds divide every duration, so the walk always ends
		let (name, unit_nanos) = HUMAN_UNITS
			.iter()
			.rev()
			.find(|(_, unit_nanos)| nanos % unit_nanos == 0)
			.unwrap_or(&HUMAN_UNITS[0]);
		format!("{}{name}", nanos / unit_nanos)
	}

	/// Parse an ISO 8601 duration of whole units as APIs write them, ie
	/// `PT4M13S`, `PT1H`, `P1DT2H3M4S`, `P0D`. Days are the largest unit
	/// (a month or a year has no fixed length); returns `None` for anything
	/// else, a fraction included.
	///
	/// ```
	/// use beet_core::prelude::*;
	///
	/// assert_eq!(Duration::from_iso8601("PT4M13S"), Some(Duration::from_secs(253)));
	/// assert_eq!(Duration::from_iso8601("garbage"), None);
	/// ```
	fn from_iso8601(string: &str) -> Option<Duration> {
		let rest = string.strip_prefix('P')?;
		let (date, time) = rest.split_once('T').unwrap_or((rest, ""));
		let mut seconds = 0u64;
		// each unit optional, in order, each at most once
		let mut take =
			|input: &mut &str, unit: char, scale: u64| -> Option<()> {
				let digits =
					input.chars().take_while(char::is_ascii_digit).count();
				if digits > 0 && input[digits..].starts_with(unit) {
					seconds = seconds.checked_add(
						input[..digits].parse::<u64>().ok()? * scale,
					)?;
					*input = &input[digits + 1..];
				}
				Some(())
			};
		let (mut date, mut time) = (date, time);
		take(&mut date, 'D', 86_400)?;
		take(&mut time, 'H', 3_600)?;
		take(&mut time, 'M', 60)?;
		take(&mut time, 'S', 1)?;
		(date.is_empty() && time.is_empty() && string.len() > 1)
			.then(|| Duration::from_secs(seconds))
	}
}

#[cfg(test)]
mod strings {
	use crate::prelude::*;

	/// A whole count is exact at every size, and the human form reads back.
	#[crate::test]
	fn human_strings_round_trip() {
		Duration::from_human_str("123456789123ns")
			.xpect_eq(Some(Duration::from_nanos(123_456_789_123)));
		Duration::from_human_str("1.5s")
			.xpect_eq(Some(Duration::from_millis(1500)));
		for duration in [
			Duration::ZERO,
			Duration::from_secs(30),
			Duration::from_millis(1500),
			Duration::from_secs(7200),
			Duration::from_nanos(123_456_789_123),
			Duration::MAX,
		] {
			Duration::from_human_str(&duration.to_human_str())
				.xpect_eq(Some(duration));
		}
		Duration::from_millis(1500)
			.to_human_str()
			.xpect_eq("1500ms");
		Duration::from_secs(7200).to_human_str().xpect_eq("2h");
	}

	#[crate::test]
	fn parses_whole_unit_durations() {
		let secs =
			|string: &str| Duration::from_iso8601(string).map(|d| d.as_secs());
		secs("PT4M13S").xpect_eq(Some(253));
		secs("PT1H").xpect_eq(Some(3600));
		secs("P1DT2H3M4S").xpect_eq(Some(93784));
		secs("P0D").xpect_eq(Some(0));
		secs("PT").xpect_eq(Some(0));
		secs("PT4M13").xpect_none();
		secs("PT1.5S").xpect_none();
		secs("P1M").xpect_none();
		secs("garbage").xpect_none();
		secs("P").xpect_none();
		secs("").xpect_none();
	}
}

#[cfg(all(test, feature = "json"))]
mod test {
	use crate::prelude::*;

	/// A single [`Duration`] field, serialized via the [`duration_str`] helper.
	#[derive(Debug, PartialEq, serde::Serialize, serde::Deserialize)]
	struct Wrap(#[serde(with = "crate::prelude::duration_str")] Duration);

	/// [`duration_str`] serializes a unit-suffixed string and round-trips one back;
	/// a bare number — a JSON number or a unit-less string — is rejected, so a unit
	/// is always required.
	#[crate::test]
	fn duration_str_requires_a_unit() {
		// a unit string round-trips as `"1.5s"`
		let bytes = MediaBytes::serialize(
			MediaType::Json,
			&Wrap(Duration::from_secs_f64(1.5)),
		)
		.unwrap();
		bytes.as_utf8().unwrap().xpect_eq(r#""1.5s""#);
		bytes
			.deserialize::<Wrap>()
			.unwrap()
			.xpect_eq(Wrap(Duration::from_secs_f64(1.5)));
		// other units decode
		MediaType::Json
			.deserialize::<Wrap>(br#""250ms""#)
			.unwrap()
			.0
			.xpect_eq(Duration::from_millis(250));
		// a bare number is rejected, whether a JSON number or a unit-less string
		MediaType::Json.deserialize::<Wrap>(b"1.5").xpect_err();
		MediaType::Json.deserialize::<Wrap>(br#""1.5""#).xpect_err();
	}
}
