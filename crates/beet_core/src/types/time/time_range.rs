use crate::prelude::*;

/// From [`since`](Self::since) up to but excluding [`until`](Self::until), so
/// ranges laid end to end share no instant. Equal ends are an empty range.
///
/// The machine's counterpart of a [`DateRange`], which holds its last unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct TimeRange {
	/// The first instant of the range.
	pub since: Timestamp,
	/// The instant the range ends before.
	pub until: Timestamp,
}

impl TimeRange {
	/// The range from `since` up to `until`.
	///
	/// # Errors
	/// Errors where `until` is before `since`.
	pub fn new(since: Timestamp, until: Timestamp) -> Result<Self> {
		if until < since {
			bevybail!(
				"the time range ends at {}, before it starts at {}",
				until.format_iso8601(),
				since.format_iso8601()
			);
		}
		Self { since, until }.xok()
	}

	/// Whether `instant` is in the range.
	pub fn contains(&self, instant: Timestamp) -> bool {
		(self.since..self.until).contains(&instant)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn excludes_its_end() {
		let at = Timestamp::from_secs;
		let range = TimeRange::new(at(10), at(20)).unwrap();
		range.contains(at(9)).xpect_false();
		range.contains(at(10)).xpect_true();
		range.contains(at(19)).xpect_true();
		range.contains(at(20)).xpect_false();
		TimeRange::new(at(10), at(10))
			.unwrap()
			.contains(at(10))
			.xpect_false();
		TimeRange::new(at(20), at(10))
			.unwrap_err()
			.to_string()
			.xpect_contains("before it starts");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn round_trips_serde() {
		let range =
			TimeRange::new(Timestamp::from_secs(-1), Timestamp::from_secs(1))
				.unwrap();
		Value::from_serde(range)
			.unwrap()
			.into_serde::<TimeRange>()
			.unwrap()
			.xpect_eq(range);
	}
}
