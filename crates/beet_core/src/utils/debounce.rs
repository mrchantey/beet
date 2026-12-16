use crate::prelude::*;

/// Settles once a quiet interval has passed since the last touch.
///
/// Each [`touch`](Self::touch) restarts the wait, so a burst settles once,
/// after it ends. Compare [`Throttle`], which lets the first of a burst
/// through and then one per interval.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut debounce = Debounce::new(Duration::from_millis(100));
/// let start = Instant::now();
/// debounce.touch(start);
/// debounce.touch(start + Duration::from_millis(80));
/// debounce.try_settle(start + Duration::from_millis(150)).xpect_false();
/// debounce.try_settle(start + Duration::from_millis(180)).xpect_true();
/// // settling clears the touch
/// debounce.try_settle(start + Duration::from_millis(300)).xpect_false();
/// ```
#[derive(Debug, Clone)]
pub struct Debounce {
	/// How long after the last touch it settles.
	quiet: Duration,
	/// When it was last touched, cleared as it settles.
	touched: Option<Instant>,
}

impl Debounce {
	/// A debounce settling `quiet` after its last touch.
	pub const fn new(quiet: Duration) -> Self {
		Self {
			quiet,
			touched: None,
		}
	}

	/// Restart the quiet wait from `now`.
	pub fn touch(&mut self, now: Instant) { self.touched = Some(now); }

	/// Whether it was touched and has been quiet since for its interval.
	pub fn is_settled(&self, now: Instant) -> bool {
		self.touched.is_some_and(|touched| {
			now.saturating_duration_since(touched) >= self.quiet
		})
	}

	/// Settle at `now` if quiet long enough, clearing the touch so a burst
	/// settles once.
	pub fn try_settle(&mut self, now: Instant) -> bool {
		let settled = self.is_settled(now);
		if settled {
			self.touched = None;
		}
		settled
	}
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;

	#[crate::test]
	fn untouched_never_settles() {
		Debounce::new(Duration::ZERO)
			.is_settled(Instant::now())
			.xpect_false();
	}
}
