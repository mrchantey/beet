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
pub(crate) struct BridgeWork<Out>(Mutex<WorkState<Out>>);

/// The work, asked again until it answers.
type Attempt<Out> = Box<dyn FnMut(&mut World) -> Option<Out> + Send>;

struct WorkState<Out> {
	/// Answers `None` where the typed system state is held by a sibling.
	///
	/// Boxed, since the future and the driver both run it and a generic one is
	/// compiled into each.
	attempt: Attempt<Out>,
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

impl<Out> BridgeWork<Out> {
	pub(crate) fn new(
		attempt: impl 'static + Send + FnMut(&mut World) -> Option<Out>,
	) -> Self {
		Self(Mutex::new(WorkState {
			attempt: Box::new(attempt),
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
struct WeakWork<Out>(Weak<BridgeWork<Out>>);

impl<Out: Send> DriverWork for WeakWork<Out> {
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
pub(crate) fn erase<Out: 'static + Send>(
	work: &Arc<BridgeWork<Out>>,
) -> Arc<dyn DriverWork> {
	// through a box, since a target without atomics has an `Arc` that cannot
	// coerce to a trait object
	Arc::from(Box::new(WeakWork(Arc::downgrade(work))) as Box<dyn DriverWork>)
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
std::thread_local! {
	/// Whether the driver runs a future's work on this thread.
	static IS_CATCHING: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

/// Whether a panic here is a future's to raise, its work run by the driver.
pub(crate) fn is_catching() -> bool {
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	return IS_CATCHING.get();
	#[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
	return false;
}

#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
fn run_caught<Out>(
	attempt: &mut Attempt<Out>,
	world: &mut World,
) -> Option<Answer<Out>> {
	// kept, since the work may drive another world's
	let outer = IS_CATCHING.replace(true);
	let result =
		std::panic::catch_unwind(core::panic::AssertUnwindSafe(|| {
			attempt(world)
		}));
	IS_CATCHING.set(outer);
	result.map_or_else(
		|payload| Some(Answer::Panicked(payload)),
		|out| out.map(Answer::Done),
	)
}

/// Nothing unwinds here.
#[cfg(not(all(feature = "std", not(target_arch = "wasm32"))))]
fn run_caught<Out>(
	attempt: &mut Attempt<Out>,
	world: &mut World,
) -> Option<Answer<Out>> {
	attempt(world).map(Answer::Done)
}
