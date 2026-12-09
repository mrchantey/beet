//! Async [`App`] runner for Bevy.
//!
//! This module provides the [`AsyncRunner`] which allows running a Bevy [`App`]
//! asynchronously to completion, useful for environments like wasm where
//! `App::run` returns immediately.
//!
//! Two orthogonal concerns compose here: *driving the `App`* (`app.update()`,
//! which runs the [`BeetAsyncSyncPoint`] driver) and *the task executor* (the
//! pluggable [`AsyncSpawner`]). The runner only drives the `App` and can itself
//! be `.await`ed inside any host runtime.

use crate::prelude::*;
use core::future::Future;
use core::pin::Pin;

/// Runner for executing a Bevy [`App`] asynchronously.
///
/// This is particularly useful in wasm environments where `App::run`
/// returns immediately without actually running the `App`.
pub struct AsyncRunner;

/// Progress `world`'s local tasks.
///
/// This is required because `spawn_local` tasks can only be polled by the
/// thread that owns the executor.
///
/// That is the world's own [`AsyncSpawner`] executor, and driving *that* one
/// is the point: a tick that reached every executor in the process would poll
/// the tasks of unrelated worlds, which is how a re-entrant tick chains
/// through a whole test binary. Natively bevy's global task pools are ticked
/// too, for a future spawned onto them directly.
#[inline]
fn tick_task_pools(world: &World) {
	match world.get_resource::<AsyncSpawner>() {
		Some(spawner) => tick_spawner(spawner),
		None => tick_bevy_pools(),
	}
}

/// The [`tick_task_pools`] twin for a caller holding the spawner rather than the
/// world, ie [`AsyncRunner::poll_and_update`], whose `update` closure has the
/// world borrowed mutably for the length of the loop.
#[inline]
fn tick_spawner(spawner: &AsyncSpawner) {
	spawner.tick();
	tick_bevy_pools();
}

/// Tick bevy's global task pools, natively the main thread's executor; on wasm
/// bevy's `spawn_local` is the JS event loop, which only yielding drives.
#[inline]
fn tick_bevy_pools() {
	#[cfg(not(target_arch = "wasm32"))]
	bevy::tasks::tick_global_task_pools_on_main_thread();
}

/// Yields control to the host executor.
///
/// On native this is a single-poll yield; on wasm we go through `setTimeout(0)`
/// because the JS event loop won't fire pending callbacks (timers, fetches)
/// until we hand control back to it.
async fn yield_to_executor() {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			time_ext::sleep_millis(0).await;
		} else {
			async_ext::yield_now().await;
		}
	}
}

impl AsyncRunner {
	/// Consecutive idle frames that bridge an event → `Changed` → spawn latency.
	pub(crate) const STABLE_IDLE_FRAMES: usize = 8;

	/// Runs an [`App`] asynchronously until an [`AppExit`] is triggered.
	///
	/// Drives the whole [`App`] per frame — sub-apps included, eg the render
	/// extract — unlike the world-level loops below, which run only the main
	/// schedule for world-owning async contexts.
	pub(crate) async fn run(mut app: App) -> AppExit {
		app.install_types::<AsyncPlugin>();
		Self::init_async(&mut app).await;
		let mut gap = UpdateGap::new(app.world().resource::<AsyncSpawner>());
		// yield required for wasm to spawn tasks
		async_ext::yield_now().await;
		loop {
			// 1. update first to process the sync point + spawned commands
			app.update();
			// 2. tick local tasks so spawned futures progress between updates
			tick_task_pools(app.world());
			// 3. exit if AppExit
			if let Some(exit) = app.should_exit() {
				return exit;
			}
			// 4. wait for the next update
			gap.next().await;
		}
	}

	/// Initialize the `App`, yielding to the executor while plugins finish rather
	/// than busy-waiting like `App::init`. Load-bearing on wasm: a plugin may
	/// finish through a detached task on the JS event loop (eg the render
	/// plugin's async wgpu setup), which only progresses when the main thread
	/// yields, so a synchronous spin would wedge the tab forever.
	async fn init_async(app: &mut App) {
		while app.plugins_state() == bevy::app::PluginsState::Adding {
			tick_task_pools(app.world());
			yield_to_executor().await;
		}
		app.finish();
		app.cleanup();
	}

	/// Runs an update loop until all tasks have completed or an AppExit is triggered.
	///
	/// Note that some tasks like http/socket listeners will never complete,
	/// in which case this will never return.
	pub async fn flush_async_tasks(world: &mut World) -> Option<AppExit> {
		let mut gap = UpdateGap::new(world.resource::<AsyncSpawner>());
		// yield required for wasm to spawn tasks
		async_ext::yield_now().await;

		loop {
			// 1. update first to process the sync point + spawned commands
			world.update_local();
			// 2. tick local tasks in multi-threaded mode
			tick_task_pools(world);
			// 3. exit if AppExit
			if let Some(exit) = world.should_exit() {
				return Some(exit);
			}
			// 4. exit if no remaining tasks
			if world.resource::<AsyncSpawner>().in_flight() == 0 {
				return None;
			}
			// 5. wait for the next update
			gap.next().await;
		}
	}

	/// Advance the async runtime one tick: tick the task pools and yield to the
	/// executor so spawned tasks make progress. Pair with `app.update()` to drive
	/// a frame-by-frame loop that inspects state between ticks (eg a test polling a
	/// render buffer), where [`settle_async_tasks`](Self::settle_async_tasks) would
	/// over-run the awaited state.
	pub async fn tick(world: &World) {
		tick_task_pools(world);
		yield_to_executor().await;
	}

	/// Drives the `App` until it has been idle (no async tasks in flight) for
	/// several consecutive frames, settling pipelines that span multiple frames
	/// and only spawn a follow-up task after some synchronous frames (eg an
	/// event marking a component `Changed`, whose system then spawns an async
	/// re-list a frame later).
	///
	/// [`flush_async_tasks`](Self::flush_async_tasks) returns the instant
	/// `in_flight` hits zero, so it can exit inside such a synchronous-only
	/// window before the follow-up task spawns. This waits for stable idle.
	///
	/// A task parked on an outside event counts idle while it waits
	/// ([`AsyncSpawner::idle`]: a file watcher, a person's turn, a caller
	/// awaiting a call). Any other task that never completes (eg an http or
	/// socket server) keeps it from settling, so it returns at the safety cap
	/// instead of hanging indefinitely.
	pub async fn settle_async_tasks(world: &mut World) {
		// guard against pipelines that never quiesce (eg a live listener)
		const MAX_FRAMES: usize = 10_000;

		let mut gap = UpdateGap::new(world.resource::<AsyncSpawner>());
		async_ext::yield_now().await;
		let mut idle = 0;
		for _ in 0..MAX_FRAMES {
			world.update_local();
			tick_task_pools(world);
			if world.should_exit().is_some() {
				return;
			}
			idle = if world.resource::<AsyncSpawner>().in_flight() == 0 {
				idle + 1
			} else {
				0
			};
			if idle >= Self::STABLE_IDLE_FRAMES {
				return;
			}
			gap.next().await;
		}
	}

	/// Advance `app` one frame and let spawned tasks progress.
	///
	/// The [`App`]-level twin of the world loops above, for an async test or
	/// driver stepping a full `App` (sub-apps included) rather than a bare world:
	/// a task spawned by the frame just run is polled before the next one, so a
	/// pipeline that crosses frames actually crosses them.
	pub async fn step(app: &mut App) {
		app.update();
		tick_task_pools(app.world());
		yield_to_executor().await;
	}

	/// Updates the `App` until `fut` resolves, returning its output.
	///
	/// Ticks task pools after yielding to ensure spawned local tasks make progress.
	/// Runs one final update after the future resolves to process any pending commands.
	///
	/// On wasm a wait with nothing happening parks the loop until something is
	/// woken, at most a frame (see `FrameGap`), as it does in every loop here.
	pub async fn poll_and_update<F>(
		spawner: AsyncSpawner,
		mut update: impl FnMut(),
		fut: F,
	) -> F::Output
	where
		F: Future,
	{
		let mut fut = Box::pin(fut);
		let mut gap = UpdateGap::new(&spawner);
		loop {
			// Update to process the sync point + command queues.
			update();
			// Tick task pools BEFORE polling to ensure newly spawned
			// local tasks are polled in the same tick.
			tick_spawner(&spawner);
			if let Some(out) = gap.poll_once(fut.as_mut()).await {
				// Run one final update to process any commands the async task
				// produced before completing (e.g. resource modifications).
				update();
				return out;
			}
			// Wait to let the executor poll other tasks.
			gap.wait().await;
			// Tick again after yielding to progress any tasks that were
			// waiting on this task to yield.
			tick_spawner(&spawner);
		}
	}
}

/// The wait between one update of a loop and the next: natively a yield to
/// the host, on wasm a [`FrameGap`].
struct UpdateGap {
	#[cfg(target_arch = "wasm32")]
	gap: FrameGap,
}

impl UpdateGap {
	fn new(spawner: &AsyncSpawner) -> Self {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Self { gap: FrameGap::new(spawner.clone()) }
			} else {
				let _ = spawner;
				Self {}
			}
		}
	}

	/// Polls `fut` once, on wasm watching it for the next wake.
	async fn poll_once<Fut: Future>(
		&mut self,
		fut: Pin<&mut Fut>,
	) -> Option<Fut::Output> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				self.gap.poll_once(fut).await
			} else {
				futures_lite::future::poll_once(fut).await
			}
		}
	}

	/// Waits until the next update is due.
	async fn wait(&self) {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				self.gap.wait().await;
			} else {
				yield_to_executor().await;
			}
		}
	}

	/// Waits until the next update is due, for a loop driving no future of its
	/// own.
	async fn next(&mut self) {
		self.poll_once(core::pin::pin!(core::future::pending::<()>()))
			.await;
		self.wait().await;
	}
}

// natively the loop yields to a host that may be a `block_on`, so it polls
#[cfg(all(test, target_arch = "wasm32"))]
mod test {
	use crate::prelude::*;

	/// Counts the updates driven.
	#[derive(Default, Resource)]
	struct Updates(usize);

	/// An app counting its updates.
	fn app() -> App {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin))
			.init_resource::<Updates>()
			.add_systems(Update, |mut updates: ResMut<Updates>| updates.0 += 1);
		app
	}

	/// Twenty frames of waiting on the host, and the few updates either side.
	async fn wait() { time_ext::sleep_millis(320).await; }
	fn expect_parked(world: &World) {
		world.resource::<Updates>().0.xpect_less_than(50);
	}

	/// A wait on the host costs a frame rate of updates, not one per turn of
	/// the event loop.
	#[crate::test]
	async fn parks_while_waiting() {
		let mut app = app();
		app.world_mut()
			.run_async_local_then(async |_| wait().await)
			.await;
		expect_parked(app.world());
	}

	#[crate::test]
	async fn run_parks_while_waiting() {
		let mut app = app();
		let (send, recv) = OnceValue::oneshot();
		app.world_mut().run_async_local(async move |world| {
			wait().await;
			world
				.with(|world: &mut World| world.resource::<Updates>().0)
				.await
				.xmap(|updates| send.signal(updates));
			world.write_message(AppExit::Success).await;
		});
		app.run_async().await.xpect_eq(AppExit::Success);
		recv.wait().await.xpect_less_than(50);
	}

	#[crate::test]
	async fn flush_parks_while_waiting() {
		let mut app = app();
		app.world_mut().run_async_local(async |_| wait().await);
		AsyncRunner::flush_async_tasks(app.world_mut()).await;
		expect_parked(app.world());
	}

	#[crate::test]
	async fn settle_parks_while_waiting() {
		let mut app = app();
		app.world_mut().run_async_local(async |_| wait().await);
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		expect_parked(app.world());
	}
}
