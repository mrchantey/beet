//! What one account may use of its host.
use crate::prelude::*;
use beet_core::prelude::*;

/// The most one account may use of its host. A write costs three points to
/// create a record, two to update one and one to remove one, as Bluesky's
/// server counts them.
#[derive(
	Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Reflect, Component,
)]
#[reflect(Component, Default)]
#[serde(rename_all = "camelCase")]
pub struct PdsLimits {
	/// Points an hour.
	pub hourly_points: u64,
	/// Points a day.
	pub daily_points: u64,
	/// Uploads a day.
	pub daily_uploads: u64,
	/// The bytes of one file.
	pub file_bytes: u64,
	/// The bytes of everything it keeps, records and files together.
	pub total_bytes: u64,
}

/// What Bluesky's server allows, and 50 GB of files.
impl Default for PdsLimits {
	fn default() -> Self {
		Self {
			hourly_points: 5_000,
			daily_points: 35_000,
			daily_uploads: 1_000,
			file_bytes: 5_000_000,
			total_bytes: 50_000_000_000,
		}
	}
}

impl PdsLimits {
	/// No limit at all, an account of its host's own.
	pub const NONE: Self = Self {
		hourly_points: u64::MAX,
		daily_points: u64::MAX,
		daily_uploads: u64::MAX,
		file_bytes: u64::MAX,
		total_bytes: u64::MAX,
	};
}

/// What an uploaded file is to the account it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewFile {
	/// It is there already.
	Held,
	/// A record names it and it never came, which costs no upload: what an
	/// account arriving from another host brings.
	Owed,
	/// It is new here.
	Added,
}

/// What an account has used, each count of the window it was made in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PdsSpending {
	/// The hour since the epoch, and the points spent in it.
	hour: (u64, u64),
	/// The day since the epoch, and the points spent in it.
	day: (u64, u64),
	/// The day since the epoch, and the uploads made in it.
	uploads: (u64, u64),
	/// The bytes of every record and file held.
	bytes: u64,
}

impl PdsSpending {
	const HOUR: u64 = 3600;
	const DAY: u64 = 86400;

	/// The points `write` costs, `held` where it finds a record there.
	pub fn points(write: &RecordWrite, held: bool) -> u64 {
		match (write, held) {
			(RecordWrite::Delete { .. }, _) => 1,
			(_, true) => 2,
			(_, false) => 3,
		}
	}

	/// Spend `points`.
	///
	/// ## Errors
	/// Errors where it is more than `limits` has left.
	pub fn write(
		&mut self,
		limits: &PdsLimits,
		points: u64,
		now: Timestamp,
	) -> Result {
		Self::spend(
			&mut self.hour,
			Self::HOUR,
			points,
			limits.hourly_points,
			"writes this hour",
			now,
		)?;
		Self::spend(
			&mut self.day,
			Self::DAY,
			points,
			limits.daily_points,
			"writes today",
			now,
		)
	}

	/// Take in a file of `bytes`.
	///
	/// ## Errors
	/// Errors where it is more than `limits` has left.
	pub fn upload(
		&mut self,
		limits: &PdsLimits,
		bytes: u64,
		new: NewFile,
		now: Timestamp,
	) -> Result {
		if bytes > limits.file_bytes {
			return Err(PdsRefusal::new(
				"BlobTooLarge",
				format!(
					"a file here is at most {} bytes and this is {bytes}",
					limits.file_bytes
				),
			)
			.with_status(StatusCode::CONTENT_TOO_LARGE)
			.into());
		}
		Self::spend(
			&mut self.uploads,
			Self::DAY,
			u64::from(new != NewFile::Owed),
			limits.daily_uploads,
			"uploads today",
			now,
		)?;
		match new {
			NewFile::Held => OK,
			_ => self.take(limits, bytes),
		}
	}

	/// Begin an import, which counts as an upload does and costs no point of
	/// its records: an account arriving brings years of them at once.
	///
	/// ## Errors
	/// Errors where it is more than `limits` has left.
	pub fn import(&mut self, limits: &PdsLimits, now: Timestamp) -> Result {
		Self::spend(
			&mut self.uploads,
			Self::DAY,
			1,
			limits.daily_uploads,
			"uploads today",
			now,
		)
	}

	/// Take `bytes` more room.
	///
	/// ## Errors
	/// Errors where `limits` has less.
	pub fn take(&mut self, limits: &PdsLimits, bytes: u64) -> Result {
		let total = self.bytes.saturating_add(bytes);
		if total > limits.total_bytes {
			return Err(PdsRefusal::new(
				"AccountFull",
				format!(
					"an account here keeps at most {} bytes, and this would \
					 make it {total}",
					limits.total_bytes
				),
			)
			.into());
		}
		self.bytes = total;
		OK
	}

	/// Let `bytes` go.
	pub fn release(&mut self, bytes: u64) {
		self.bytes = self.bytes.saturating_sub(bytes);
	}

	/// The bytes of every record and file held.
	pub fn bytes(&self) -> u64 { self.bytes }

	fn spend(
		(window, spent): &mut (u64, u64),
		secs: u64,
		amount: u64,
		limit: u64,
		what: &str,
		now: Timestamp,
	) -> Result {
		let secs_now = SpaceToken::secs(now);
		let current = secs_now / secs;
		if *window != current {
			(*window, *spent) = (current, 0);
		}
		let total = spent.saturating_add(amount);
		if total > limit {
			return Err(PdsRefusal::new(
				"RateLimitExceeded",
				format!("the account has made all its {what}"),
			)
			.with_status(StatusCode::TOO_MANY_REQUESTS)
			.with_header(
				"retry-after",
				((current + 1) * secs - secs_now).to_string(),
			)
			.into());
		}
		*spent = total;
		OK
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn spends_by_the_window() {
		let limits = PdsLimits {
			hourly_points: 5,
			total_bytes: 10,
			..default()
		};
		let mut spent = PdsSpending::default();
		let now = Timestamp::from_secs(7200);
		spent.write(&limits, 5, now).unwrap();
		let err = spent.write(&limits, 1, now).unwrap_err();
		PdsRefusal::is(&err, "RateLimitExceeded").xpect_true();
		spent
			.write(&limits, 5, now + Duration::from_hours(1))
			.unwrap();
		spent.upload(&limits, 6, NewFile::Added, now).unwrap();
		// held already, it takes no more room
		spent.upload(&limits, 6, NewFile::Held, now).unwrap();
		spent.upload(&limits, 6, NewFile::Added, now).unwrap_err();
		spent.release(6);
		spent.upload(&limits, 6, NewFile::Added, now).unwrap();
	}
}
