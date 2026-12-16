use crate::prelude::*;

/// Lets an action through at most once per interval, the first at once.
///
/// A leading throttle: [`try_pass`](Self::try_pass) passes when the interval
/// since the last pass has run, else refuses, so a caller keeping what was
/// refused and trying again on a later tick writes the last of a burst, its
/// trailing edge. Compare [`Debounce`], which waits for a burst to end, and
/// [`Backoff`], which spaces retries of a failing action.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut throttle = Throttle::new(Duration::from_millis(100));
/// let start = Instant::now();
/// throttle.try_pass(start).xpect_true();
/// throttle.try_pass(start + Duration::from_millis(50)).xpect_false();
/// throttle.try_pass(start + Duration::from_millis(100)).xpect_true();
/// ```
#[derive(Debug, Clone)]
pub struct Throttle {
	/// The least time between two passes.
	interval: Duration,
	/// When the last pass was let through.
	passed: Option<Instant>,
}

impl Throttle {
	/// A throttle passing at most once per `interval`.
	pub const fn new(interval: Duration) -> Self {
		Self {
			interval,
			passed: None,
		}
	}

	/// Whether a pass at `now` would be let through.
	pub fn is_open(&self, now: Instant) -> bool {
		self.passed.is_none_or(|passed| {
			now.saturating_duration_since(passed) >= self.interval
		})
	}

	/// Pass at `now` if the interval since the last pass has run, counting
	/// the interval from here.
	pub fn try_pass(&mut self, now: Instant) -> bool {
		let open = self.is_open(now);
		if open {
			self.passed = Some(now);
		}
		open
	}
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;

	const INTERVAL: Duration = Duration::from_millis(100);

	#[crate::test]
	fn a_refusal_counts_nothing() {
		let mut throttle = Throttle::new(INTERVAL);
		let start = Instant::now();
		throttle.try_pass(start).xpect_true();
		throttle.try_pass(start + INTERVAL / 2).xpect_false();
		// measured from the last pass, never the refusal
		throttle.try_pass(start + INTERVAL).xpect_true();
		throttle.is_open(start + INTERVAL * 3 / 2).xpect_false();
	}
}
