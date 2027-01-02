//! Stalls: a test holding the runner's one thread.
//!
//! Every test runs on the runner world's thread, async tests interleaved as
//! local tasks, so a test that blocks in one poll (CPU bound work never taken
//! off the executor, a blocking call) starves every other test in flight.
//! A test's timeout clock is charged only its own share of each frame: the
//! frame's length less the time other tests held the thread in it. A timeout
//! that still lands names every stall in its window.
use crate::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;

/// One test's hold on the runner's thread, at least
/// [`RunnerStalls::THRESHOLD`] in a single call or poll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunnerStall {
	/// The test that held the thread.
	pub test: String,
	/// How long it held it, summed over its stalls in the window.
	pub held: Duration,
}

/// The suite's log of [`RunnerStall`]s and each test's hold this frame,
/// shared with the test futures that record into it.
#[derive(Debug, Default, Clone, Resource)]
pub(crate) struct RunnerStalls(Arc<Mutex<StallLog>>);

#[derive(Debug)]
struct StallLog {
	/// Holds past [`RunnerStalls::THRESHOLD`], by when they ended.
	stalls: Vec<(Instant, RunnerStall)>,
	/// Every hold since the last [`RunnerStalls::take_frame`], by test.
	frame: HashMap<String, Duration>,
	/// When that last was, on `clock`.
	frame_start: Option<Duration>,
	/// Started with the suite, so one run within a test is not charged for
	/// what is beside that test, on whatever thread it is read.
	clock: OwnClock,
}

impl Default for StallLog {
	fn default() -> Self {
		Self {
			stalls: default(),
			frame: default(),
			frame_start: None,
			clock: OwnClock::start(),
		}
	}
}

/// Each test's hold on the thread over one runner frame.
#[derive(Debug, Default)]
pub(crate) struct FrameHolds {
	holds: HashMap<String, Duration>,
	total: Duration,
	/// How long the frame was, by the same clock as its holds.
	elapsed: Duration,
}

impl FrameHolds {
	/// The frame less the time tests other than `test` held the thread.
	pub fn own_share(&self, test: &str) -> Duration {
		let own = self.holds.get(test).copied().unwrap_or_default();
		self.elapsed.saturating_sub(self.total.saturating_sub(own))
	}
}

impl RunnerStalls {
	/// The shortest hold logged as a [`RunnerStall`].
	pub const THRESHOLD: Duration = Duration::from_millis(250);

	/// Run `func` as `test`, logging it when it holds the thread past
	/// [`Self::THRESHOLD`].
	pub fn time<T>(&self, test: &str, func: impl FnOnce() -> T) -> T {
		let start = Instant::now();
		let out = func();
		self.record(test, start.elapsed());
		out
	}

	/// `fut` with every poll timed as `test`.
	pub fn watch<F: Future>(&self, test: &str, fut: F) -> Watched<F> {
		Watched {
			stalls: self.clone(),
			test: test.to_string(),
			fut: Box::pin(fut),
		}
	}

	/// Every test that held the thread since `start`, longest first.
	pub fn since(&self, start: Instant) -> Vec<RunnerStall> {
		let mut held = Vec::<RunnerStall>::new();
		for (_, stall) in self
			.0
			.lock()
			.unwrap()
			.stalls
			.iter()
			.filter(|(end, _)| *end >= start)
		{
			match held.iter_mut().find(|entry| entry.test == stall.test) {
				Some(entry) => entry.held += stall.held,
				None => held.push(stall.clone()),
			}
		}
		held.sort_by(|a, b| b.held.cmp(&a.held));
		held
	}

	/// How long `test` has held the thread since the last
	/// [`take_frame`](Self::take_frame).
	pub fn held_this_frame(&self, test: &str) -> Duration {
		self.0
			.lock()
			.unwrap()
			.frame
			.get(test)
			.copied()
			.unwrap_or_default()
	}

	/// Every test's hold since the last call, clearing them, and how long ago
	/// that was: taken together, so no hold falls outside the frame it is in.
	pub fn take_frame(&self) -> FrameHolds {
		let mut log = self.0.lock().unwrap();
		let now = log.clock.elapsed();
		let elapsed = log
			.frame_start
			.replace(now)
			.map_or(Duration::ZERO, |start| now.saturating_sub(start));
		let holds = core::mem::take(&mut log.frame);
		let total = holds.values().sum();
		FrameHolds {
			holds,
			total,
			elapsed,
		}
	}

	fn record(&self, test: &str, held: Duration) {
		let mut log = self.0.lock().unwrap();
		*log.frame.entry(test.to_string()).or_default() += held;
		if held >= Self::THRESHOLD {
			log.stalls.push((Instant::now(), RunnerStall {
				test: test.to_string(),
				held,
			}));
		}
	}
}

/// A test future whose every poll is timed into [`RunnerStalls`].
pub(crate) struct Watched<F> {
	stalls: RunnerStalls,
	test: String,
	fut: Pin<Box<F>>,
}

impl<F: Future> Future for Watched<F> {
	type Output = F::Output;
	fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
		let this = &mut *self;
		let start = Instant::now();
		let out = this.fut.as_mut().poll(cx);
		this.stalls.record(&this.test, start.elapsed());
		out
	}
}
