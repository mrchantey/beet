//! [`OwnClock`], a deadline's clock that a busy neighbour does not run down.
use crate::prelude::*;

/// How long a wait has gone on, less the time other tests held the thread.
///
/// Async tests take turns on one thread, so while one computes, every other
/// stops, whatever it waits on too. A deadline by the wall clock passes
/// meanwhile, and fails a wait that never had its turn. The runner's own
/// timeout counts the same way. Outside a test it is the wall clock.
///
/// ```
/// # use beet_core::prelude::*;
/// let clock = OwnClock::start();
/// while clock.elapsed() < Duration::from_millis(1) {}
/// ```
#[derive(Debug, Clone, Copy)]
pub struct OwnClock {
	started: Instant,
	/// The test it was started in, and how long others had held the thread.
	#[cfg(feature = "testing")]
	test: Option<(TestScope, Duration)>,
}

impl OwnClock {
	/// A clock started now, for the test this runs in.
	pub fn start() -> Self {
		Self {
			started: Instant::now(),
			#[cfg(feature = "testing")]
			test: TestScope::current()
				.map(|scope| (scope, scope.held_by_others())),
		}
	}

	/// The time since it started that was not another test's.
	pub fn elapsed(&self) -> Duration {
		let elapsed = self.started.elapsed();
		#[cfg(feature = "testing")]
		if let Some((scope, before)) = self.test {
			return elapsed
				.saturating_sub(scope.held_by_others().saturating_sub(before));
		}
		elapsed
	}
}

#[cfg(all(test, feature = "testing"))]
mod test {
	use crate::prelude::*;

	const HOLD: Duration = Duration::from_millis(20);

	/// Two tests side by side in one suite.
	fn neighbours() -> (TestScope, TestScope) {
		TestScope::enter(Some(TestScope::new()), || {
			(TestScope::new(), TestScope::new())
		})
	}

	fn hold() { std::thread::sleep(HOLD); }

	#[crate::test]
	fn passes_over_a_neighbours_hold() {
		let (test, neighbour) = neighbours();
		TestScope::enter(Some(test), || {
			let wall = Instant::now();
			let clock = OwnClock::start();
			neighbour.hold(hold);
			clock
				.elapsed()
				.xpect_less_or_equal_to(wall.elapsed() - HOLD);
			// a test within the neighbour holds no longer than it does
			let within = TestScope::enter(Some(neighbour), TestScope::new);
			neighbour.hold(|| within.hold(hold));
			clock
				.elapsed()
				.xpect_less_or_equal_to(wall.elapsed() - HOLD * 2);
		});
	}

	#[crate::test]
	fn counts_its_own_hold() {
		let (test, _) = neighbours();
		let clock = TestScope::enter(Some(test), OwnClock::start);
		test.hold(hold);
		clock.elapsed().xpect_greater_or_equal_to(HOLD);
		// a suite of its own is its own time
		let within = TestScope::enter(Some(test), TestScope::new);
		test.hold(|| within.hold(hold));
		clock.elapsed().xpect_greater_or_equal_to(HOLD * 2);
	}

	/// What is beside the test running a suite is beside that suite's tests.
	#[crate::test]
	fn passes_over_a_hold_beside_its_suite() {
		let (outer, neighbour) = neighbours();
		let test = TestScope::enter(Some(outer), TestScope::new);
		let wall = Instant::now();
		let clock = TestScope::enter(Some(test), OwnClock::start);
		neighbour.hold(hold);
		clock
			.elapsed()
			.xpect_less_or_equal_to(wall.elapsed() - HOLD);
	}
}
