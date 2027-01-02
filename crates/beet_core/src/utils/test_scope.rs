//! The test a thread is running code for, so a fault that escapes the test's
//! own catch scope is still attributed to it.
//!
//! The runner enters a test's scope around its call and each poll of its
//! future, and every task [`AsyncSpawner`] spawns carries the scope it was
//! spawned in, so a panic on a task pool thread or an error raised through
//! [`World::handle_command_error`](crate::prelude::WorldExt::handle_command_error)
//! names the test that caused it. [`PanicContext`] records each escape
//! against [`TestScope::current`].
use crate::prelude::*;
use core::pin::Pin;
use core::sync::atomic::AtomicU64;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use core::task::Context;
use core::task::Poll;
use std::cell::Cell;
use std::sync::Mutex;
use std::sync::MutexGuard;

std::thread_local! {
	/// The scope of the test whose code this thread is running.
	static CURRENT: Cell<Option<TestScope>> = const { Cell::new(None) };
}

/// One test run's identity, unique across every runner in the process, a
/// runner nested inside a test included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Component)]
pub struct TestScope(u64);

impl TestScope {
	/// A scope no other test run shares.
	pub fn new() -> Self {
		static NEXT: AtomicU64 = AtomicU64::new(0);
		let scope = Self(NEXT.fetch_add(1, Ordering::Relaxed));
		if let Some(outer) = Self::current() {
			Holds::lock().outer.insert(scope, outer);
		}
		scope
	}

	/// The scope this thread is running code for, if any.
	pub fn current() -> Option<Self> { CURRENT.with(Cell::get) }

	/// Run `func` in `scope`, restoring the previous scope after, even on
	/// unwind.
	pub fn enter<T>(scope: Option<Self>, func: impl FnOnce() -> T) -> T {
		let _restore = Restore(CURRENT.with(|cell| cell.replace(scope)));
		func()
	}

	/// Run `func` in this scope, its time counted as this test's hold on the
	/// thread every test shares.
	pub fn hold<T>(self, func: impl FnOnce() -> T) -> T {
		let _hold = OpenHold::new(self);
		Self::enter(Some(self), func)
	}

	/// [`hold`](Self::hold) the thread for `duration`, computing all the while
	/// as a busy test does, since wasm has no sleep.
	#[cfg(test)]
	pub(crate) fn hold_for(self, duration: Duration) {
		self.hold(|| {
			let started = Instant::now();
			while started.elapsed() < duration {
				core::hint::spin_loop();
			}
		})
	}

	/// `fut` with every poll a [`hold`](Self::hold) by this scope.
	pub fn scope<F: Future>(self, fut: F) -> Scoped<F> {
		Scoped {
			scope: Some(self),
			holds: true,
			fut,
		}
	}

	/// How long tests beside this one have held the thread, in all. A test
	/// running a suite of its own holds it for as long as that suite does, so
	/// what is beside the outer test is beside each of the inner ones too.
	pub(crate) fn held_by_others(self) -> Duration {
		let holds = Holds::lock();
		let mut total = Duration::ZERO;
		let mut scope = Some(self);
		while let Some(inner) = scope {
			let outer = holds.outer.get(&inner).copied();
			let of = |held: &HashMap<_, Duration>, key| {
				held.get(&key).copied().unwrap_or_default()
			};
			total += of(&holds.within, outer) - of(&holds.held, Some(inner));
			// one still going, seen from another thread
			total += holds
				.open
				.iter()
				.filter(|(open, _)| {
					*open != inner && holds.outer.get(open).copied() == outer
				})
				.map(|(_, since)| since.elapsed())
				.sum::<Duration>();
			scope = outer;
		}
		total
	}

	/// Give this test `limit` from now, or from when it was first given one.
	pub(crate) fn set_limit(self, limit: Duration) {
		// started in its own scope, outside the lock its clock takes
		let clock = Self::enter(Some(self), OwnClock::start);
		TestLimits::lock()
			.entry(self)
			.and_modify(|held| held.limit = limit)
			.or_insert(TestLimit {
				limit,
				clock,
				passed: None,
			});
	}

	/// Panic where the test this thread runs code for, or one it runs in, is
	/// past its limit: asked by whatever steps a world, so a test stepping
	/// one forever, never returning to its runner, is ended there.
	pub(crate) fn check_limit() {
		// what a panic drops may step a world too
		if std::thread::panicking() {
			return;
		}
		let mut scope = Self::current();
		while let Some(test) = scope {
			let limit = TestLimits::lock().get(&test).copied();
			if let Some(TestLimit { limit, clock, .. }) = limit {
				let elapsed = clock.elapsed();
				if elapsed >= limit {
					if let Some(held) = TestLimits::lock().get_mut(&test) {
						held.passed = Some(elapsed);
					}
					panic!("still stepping a world after {elapsed:?}");
				}
			}
			scope = Holds::lock().outer.get(&test).copied();
		}
	}

	/// Forget this test's limit, answering how long it had run where
	/// [`check_limit`](Self::check_limit) ended it.
	pub(crate) fn take_limit(self) -> Option<Duration> {
		TestLimits::lock().remove(&self)?.passed
	}

	/// Tell the host a turn of this test begins, at most ten times a second
	/// for one, and never for one in a suite a test runs.
	#[cfg(target_arch = "wasm32")]
	fn tell_host(self) {
		std::thread_local! {
			static TOLD: Cell<Option<(TestScope, Instant)>> =
				const { Cell::new(None) };
		}
		const EVERY: Duration = Duration::from_millis(100);
		if TOLD.get().is_some_and(|(scope, told)| {
			scope == self && told.elapsed() < EVERY
		}) || Holds::lock().outer.contains_key(&self)
		{
			return;
		}
		let limit = TestLimits::lock().get(&self).map(|held| held.limit);
		if let Some(limit) = limit {
			TOLD.set(Some((self, Instant::now())));
			crate::testing::SuiteGuard::turn_started(self, limit);
		}
	}

	/// The turn of a test on the thread every test shares still going, its
	/// limit, and how long it has gone on, one in a suite of its own left to
	/// the test running that.
	#[cfg(not(target_arch = "wasm32"))]
	pub(crate) fn open_turn() -> Option<(Self, Duration, Duration)> {
		let (scope, elapsed) = {
			let holds = Holds::lock();
			holds
				.open
				.iter()
				.find(|(scope, _)| !holds.outer.contains_key(scope))
				.map(|(scope, since)| (*scope, since.elapsed()))?
		};
		let limit = TestLimits::lock().get(&scope)?.limit;
		Some((scope, limit, elapsed))
	}

	/// Run `func`, marking every escape while it runs expected, for a test
	/// that escapes on purpose, ie a panicking thread it spawns. The mark is
	/// process wide, so an unrelated escape in the same window is excused too.
	pub fn expect_escapes<T>(func: impl FnOnce() -> T) -> T {
		let _close = CloseExpecting::open();
		func()
	}

	/// Excuse each escape already fired in the calling test that says `needle`,
	/// for a test driving a refusal raised in a task of its world.
	pub fn excuse_escapes(needle: &str) {
		PanicContext::excuse_escaped(Self::current(), needle);
	}

	/// Whether a [`Self::expect_escapes`] scope is open.
	pub(crate) fn expecting() -> bool { EXPECTING.load(Ordering::SeqCst) > 0 }

	/// `fut` with every poll run in the scope current now, ie the scope a
	/// task is spawned in follows it to whatever thread polls it.
	pub fn propagate<F: Future>(fut: F) -> Scoped<F> {
		Scoped {
			scope: Self::current(),
			holds: false,
			fut,
		}
	}
}

/// How many [`TestScope::expect_escapes`] scopes are open.
static EXPECTING: AtomicUsize = AtomicUsize::new(0);

/// An open [`TestScope::expect_escapes`] scope, closed on drop, even on
/// unwind.
struct CloseExpecting;

impl CloseExpecting {
	fn open() -> Self {
		EXPECTING.fetch_add(1, Ordering::SeqCst);
		Self
	}
}

impl Drop for CloseExpecting {
	fn drop(&mut self) { EXPECTING.fetch_sub(1, Ordering::SeqCst); }
}

/// How long a test may run.
#[derive(Debug, Clone, Copy)]
struct TestLimit {
	limit: Duration,
	/// Started as it was.
	clock: OwnClock,
	/// How long it had run when it was ended for it.
	passed: Option<Duration>,
}

/// The [`TestLimit`] of each test running.
struct TestLimits;

impl TestLimits {
	fn lock() -> MutexGuard<'static, HashMap<TestScope, TestLimit>> {
		static LIMITS: std::sync::LazyLock<
			Mutex<HashMap<TestScope, TestLimit>>,
		> = std::sync::LazyLock::new(default);
		LIMITS.lock().unwrap_or_else(|err| err.into_inner())
	}
}

/// Every [`TestScope::hold`] of the process.
#[derive(Default)]
struct Holds {
	/// The scope each was made in, where it was made in one.
	outer: HashMap<TestScope, TestScope>,
	/// Each scope's ended holds, in all.
	held: HashMap<Option<TestScope>, Duration>,
	/// The ended holds of the scopes made in each, in all.
	within: HashMap<Option<TestScope>, Duration>,
	/// The holds still going, and since when.
	open: Vec<(TestScope, Instant)>,
}

impl Holds {
	fn lock() -> MutexGuard<'static, Self> {
		static HOLDS: std::sync::LazyLock<Mutex<Holds>> =
			std::sync::LazyLock::new(default);
		HOLDS.lock().unwrap_or_else(|err| err.into_inner())
	}
}

/// A [`TestScope::hold`] still going, ended on drop, even on unwind.
struct OpenHold(TestScope);

impl OpenHold {
	fn new(scope: TestScope) -> Self {
		Holds::lock().open.push((scope, Instant::now()));
		#[cfg(target_arch = "wasm32")]
		scope.tell_host();
		Self(scope)
	}
}

impl Drop for OpenHold {
	fn drop(&mut self) {
		let mut holds = Holds::lock();
		let Some(index) =
			holds.open.iter().rposition(|(scope, _)| *scope == self.0)
		else {
			return;
		};
		let held = holds.open.remove(index).1.elapsed();
		let outer = holds.outer.get(&self.0).copied();
		*holds.held.entry(Some(self.0)).or_default() += held;
		*holds.within.entry(outer).or_default() += held;
	}
}

/// What every guard here had open on this thread, for a catch that runs none
/// of their drops: a wasm trap unwinds nothing, so a panic beneath it would
/// leave its test's hold open, which stops every other test's [`OwnClock`],
/// and its scope current.
#[cfg(target_arch = "wasm32")]
pub(crate) struct OpenGuards {
	scope: Option<TestScope>,
	holds: usize,
	expecting: usize,
}

#[cfg(target_arch = "wasm32")]
impl OpenGuards {
	/// Those open now.
	pub fn note() -> Self {
		Self {
			scope: TestScope::current(),
			holds: Holds::lock().open.len(),
			expecting: EXPECTING.load(Ordering::SeqCst),
		}
	}

	/// End each opened since, innermost first as an unwind would, a hold's
	/// time until now counted as its test's.
	pub fn close_later(self) {
		loop {
			let last = Holds::lock()
				.open
				.get(self.holds..)
				.and_then(|later| later.last())
				.map(|(scope, _)| *scope);
			match last {
				Some(scope) => drop(OpenHold(scope)),
				None => break,
			}
		}
		EXPECTING.store(self.expecting, Ordering::SeqCst);
		CURRENT.with(|cell| cell.set(self.scope));
	}
}

/// Restores the scope a [`TestScope::enter`] replaced.
struct Restore(Option<TestScope>);

impl Drop for Restore {
	fn drop(&mut self) { CURRENT.with(|cell| cell.set(self.0)); }
}

/// A future polled in a [`TestScope`], see [`TestScope::scope`].
pub struct Scoped<F> {
	scope: Option<TestScope>,
	/// Whether each poll is a [`TestScope::hold`].
	holds: bool,
	fut: F,
}

impl<F: Future> Future for Scoped<F> {
	type Output = F::Output;
	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
		let scope = self.scope;
		let _hold = scope.filter(|_| self.holds).map(OpenHold::new);
		// SAFETY: structural pinning of `fut`, which is never moved out of
		// `self`, and `Scoped` implements neither `Drop` nor `Unpin` by hand.
		let fut = unsafe { self.map_unchecked_mut(|this| &mut this.fut) };
		TestScope::enter(scope, || fut.poll(cx))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn enter_nests_and_restores() {
		let outer = TestScope::new();
		let inner = TestScope::new();
		TestScope::enter(Some(outer), || {
			TestScope::current().xpect_eq(Some(outer));
			TestScope::enter(Some(inner), || {
				TestScope::current().xpect_eq(Some(inner));
			});
			TestScope::current().xpect_eq(Some(outer));
		});
	}

	/// REGRESSION: a panic caught outside its test's hold, as the runner
	/// catches a test that is not async, left the hold open for good, so no
	/// deadline of any test beside it ever passed.
	#[cfg(target_arch = "wasm32")]
	#[crate::test]
	fn a_trap_ends_what_it_was_within() {
		const HOLD: Duration = Duration::from_millis(20);
		let (test, neighbour) =
			TestScope::enter(Some(TestScope::new()), || {
				(TestScope::new(), TestScope::new())
			});
		TestScope::enter(Some(test), || {
			let wall = Instant::now();
			let clock = OwnClock::start();
			js_runtime::catch_no_abort(|| {
				TestScope::expect_escapes(|| {
					neighbour.hold(|| {
						let held = Instant::now();
						while held.elapsed() < HOLD {}
						panic!("a trap")
					})
				})
			})
			.xpect_err();
			// the hold was the neighbour's, and what follows is this test's
			clock
				.elapsed()
				.xpect_less_or_equal_to(wall.elapsed() - HOLD);
			let resumed = clock.elapsed();
			test.hold_for(HOLD);
			(clock.elapsed() - resumed).xpect_greater_or_equal_to(HOLD);
			TestScope::current().xpect_eq(Some(test));
			TestScope::expecting().xpect_false();
		});
	}

	/// A task spawned in a scope is polled in it on whatever thread runs it,
	/// natively: wasm has the one thread.
	#[cfg(not(target_arch = "wasm32"))]
	#[crate::test]
	fn spawned_tasks_carry_the_scope() {
		let scope = TestScope::new();
		let task = TestScope::enter(Some(scope), || {
			TestScope::propagate(async { TestScope::current() })
		});
		std::thread::spawn(move || futures_lite::future::block_on(task))
			.join()
			.unwrap()
			.xpect_eq(Some(scope));
	}
}
