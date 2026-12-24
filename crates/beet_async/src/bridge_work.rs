use bevy::ecs::world::World;
use bevy::platform::prelude::Box;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::Weak;

/// What one bridge future wants of the world, and its answer once run.
///
/// The future runs it when polled while the world is published, the ordinary
/// path. A future the driver cannot have polled (one on the JS event loop, or
/// awaited beside the updates by the thread making them) never is, so the
/// driver runs the work itself and the future finds the answer at its next poll.
pub(crate) struct BridgeWork<Attempt, Out>(Mutex<WorkState<Attempt, Out>>);

struct WorkState<Attempt, Out> {
	/// Answers `None` where the typed system state is held by a sibling.
	attempt: Attempt,
	/// Set by the driver, taken by the future.
	answer: Option<Answer<Out>>,
	/// The future has its answer, and nothing is left to run.
	taken: bool,
}

/// What the driver got from running the work, a panic being the future's to
/// raise rather than the driver's.
enum Answer<Out> {
	Done(Out),
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	Panicked(Box<dyn core::any::Any + Send>),
}

impl<Attempt, Out> BridgeWork<Attempt, Out>
where
	Attempt: FnMut(&mut World) -> Option<Out>,
{
	pub(crate) fn new(attempt: Attempt) -> Self {
		Self(Mutex::new(WorkState {
			attempt,
			answer: None,
			taken: false,
		}))
	}

	/// The answer, where the driver ran the work.
	pub(crate) fn take(&self) -> Option<Out> {
		let answer = {
			let mut state = self.0.try_lock().ok()?;
			let answer = state.answer.take()?;
			state.taken = true;
			answer
		};
		match answer {
			Answer::Done(out) => Some(out),
			#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
			Answer::Panicked(payload) => std::panic::resume_unwind(payload),
		}
	}

	/// Run the work for the future polling it.
	///
	/// The lock is only ever tried: work that updates its own world may meet
	/// itself in a nested sync point.
	pub(crate) fn run(&self, world: &mut World) -> Option<Out> {
		let mut state = self.0.try_lock().ok()?;
		let out = (state.attempt)(world)?;
		state.taken = true;
		Some(out)
	}
}

/// A [`BridgeWork`] as the driver holds it, whatever its types.
pub(crate) trait DriverWork: Send + Sync {
	/// Run the work unless its future has, answering whether that future has
	/// an answer to collect or must ask again, ie whether to wake it.
	fn run(&self, world: &mut World) -> bool;
}

/// Held weakly, so work whose future was dropped is never run.
struct WeakWork<Attempt, Out>(Weak<BridgeWork<Attempt, Out>>);

impl<Attempt, Out> DriverWork for WeakWork<Attempt, Out>
where
	Attempt: Send + FnMut(&mut World) -> Option<Out>,
	Out: Send,
{
	fn run(&self, world: &mut World) -> bool {
		let Some(work) = self.0.upgrade() else {
			return false;
		};
		// held, it is running further up this thread's own stack
		let Ok(mut state) = work.0.try_lock() else {
			return false;
		};
		if !state.taken && state.answer.is_none() {
			state.answer = run_caught(&mut state.attempt, world);
		}
		!state.taken
	}
}

/// Erase `work` for the driver.
pub(crate) fn erase<Attempt, Out>(
	work: &Arc<BridgeWork<Attempt, Out>>,
) -> Arc<dyn DriverWork>
where
	Attempt: 'static + Send + FnMut(&mut World) -> Option<Out>,
	Out: 'static + Send,
{
	// through a box, since a target without atomics has an `Arc` that cannot
	// coerce to a trait object
	Arc::from(Box::new(WeakWork(Arc::downgrade(work))) as Box<dyn DriverWork>)
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
fn run_caught<Out>(
	attempt: &mut impl FnMut(&mut World) -> Option<Out>,
	world: &mut World,
) -> Option<Answer<Out>> {
	std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| attempt(world)))
		.map_or_else(
			|payload| Some(Answer::Panicked(payload)),
			|out| out.map(Answer::Done),
		)
}

/// Nothing unwinds here.
#[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
fn run_caught<Out>(
	attempt: &mut impl FnMut(&mut World) -> Option<Out>,
	world: &mut World,
) -> Option<Answer<Out>> {
	attempt(world).map(Answer::Done)
}
