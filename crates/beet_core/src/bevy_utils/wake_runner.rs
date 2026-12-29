//! [`WakeRunnerPlugin`]: the headless schedule loop that rests while nothing
//! happens, spending the gap between updates running the main thread's task
//! executors.
use super::frame_request::Wake;
use crate::prelude::*;
use bevy::app::PluginsState;
use bevy::tasks::AsyncComputeTaskPool;
use bevy::tasks::ComputeTaskPool;
use bevy::tasks::IoTaskPool;
use core::time::Duration;

/// The native headless runner: one [`App::update`] per frame while anything
/// is happening, none while nothing is, and between updates the world's own
/// executor and the task pools' main-thread executors run.
///
/// After an update the runner rests, parked on the executors' wakers, until
/// its [`FrameWaker`] wakes or the [`rest`](Self::rest) heartbeat elapses.
/// The waker wakes for an update when one of the world's tasks does (a
/// request arriving, a file changing, a timer firing, each waking the task
/// awaiting it), and when a system with work advancing by [`Time`] writes
/// [`RequestFrame`]. Updates are never closer than a [`frame`](Self::frame)
/// apart, so a system's work advances at the frame rate rather than spinning.
///
/// A task on a worker thread reaches the world through requests the sync
/// point serves, one at a time when it awaits each in turn. Those the runner
/// serves the moment they are queued, running the sync point alone, so a
/// chain of them, ie the hops of an http request through its router, costs
/// what its work costs rather than a frame each. The update its changes need
/// follows a frame later.
///
/// The virtual clock, which [`Time`] is, moves at most its `max_delta` an
/// update, a quarter of a second, so at rest it falls far behind. What is due
/// by the wall clock runs by `Time<Real>`, ie `on_real_timer` rather than
/// `on_timer`.
///
/// Bevy's `ScheduleRunnerPlugin::run_loop` sleeps out the gap, and a task
/// spawned onto the world thread (every `spawn_local`, and every spawn in a
/// single-threaded build) is only polled by the sync point's tick burst once
/// per update. A future that hops off the thread for a moment, ie any file or
/// store call landing on the `blocking` pool, is woken microseconds later and
/// then waits for the next frame, so each sequential `.await` costs a whole
/// frame however fast its work was. Here the gap is a `block_on` parked on
/// the executors' wakers: a woken task is polled at once.
///
/// A poll that computes for longer than the frame still holds the loop for
/// that long, as it does under any single-threaded executor.
pub struct WakeRunnerPlugin {
	/// The minimum time between updates.
	pub frame: Duration,
	/// The longest time between updates, for a system that polls a source
	/// with no waker, ie bevy's asset server draining its finished loads.
	pub rest: Duration,
	/// Whether each schedule runs its systems across the compute pool, as
	/// bevy's multithreaded executor does, rather than one after another on
	/// this thread. Off by default: the updates of a server or a tool are
	/// hundreds of systems with little to do, where handing each to another
	/// thread costs more than the work, around four hundred context switches
	/// an update in the all-features build against two. A headless
	/// simulation whose systems compute turns it on.
	pub parallel: bool,
}

impl WakeRunnerPlugin {
	/// The default heartbeat at rest.
	pub const REST: Duration = Duration::from_secs(10);

	/// A runner updating at most every `frame`.
	pub fn new(frame: Duration) -> Self {
		Self {
			frame,
			rest: Self::REST,
			parallel: false,
		}
	}

	/// Bevy's [`MinimalPlugins`] under this runner, updating at most every
	/// millisecond, where bevy's own updates without rest, a core taken for as
	/// long as it runs. For a test's server on a thread of its own, which runs
	/// until the process ends.
	pub fn minimal() -> bevy::app::PluginGroupBuilder {
		MinimalPlugins
			.build()
			.disable::<bevy::app::ScheduleRunnerPlugin>()
			.add(Self::new(Duration::from_millis(1)))
	}

	/// Gives every schedule bevy's single-threaded executor.
	fn run_single_threaded(app: &mut App) {
		for (_, schedule) in
			app.world_mut().resource_mut::<Schedules>().iter_mut()
		{
			schedule.set_executor(
				bevy::ecs::schedule::SingleThreadedExecutor::new(),
			);
		}
	}

	/// Rests between the update that began at `start` and the next, serving
	/// the world's requests as they arrive. The next is due a frame after
	/// `start` once anything wakes the runner, else at rest's end. A loop
	/// another runner owns rests by [`rest_in_update`](Self::rest_in_update).
	///
	/// A world with no [`AsyncSpawner`] or [`FrameWaker`] rests on an empty
	/// executor, woken by nothing but the heartbeat.
	pub fn rest(&self, world: &mut World, start: Instant) {
		let spawner = world
			.get_resource::<AsyncSpawner>()
			.cloned()
			.unwrap_or_default();
		let waker = world
			.get_resource::<FrameWaker>()
			.cloned()
			.unwrap_or_default();
		let mut due = start + self.rest;
		while let Some(wake) = Self::run_tasks_until(&spawner, &waker, due) {
			if wake == Wake::Requests {
				beet_async::async_world_sync_point::<BeetAsyncSyncPoint>(world);
			}
			due = due.min(start + self.frame);
		}
	}

	/// As [`rest`](Self::rest), at the end of an update whose loop another
	/// runner owns, ie the windowless winit loop.
	///
	/// Such a loop ends with the update an [`AppExit`] was written in, so one
	/// a request writes as this rests has no later update to be seen by.
	/// [`Last`] runs again for it: what is ordered before [`AppExitSet`] is
	/// done and the process leaves by [`process_ext::exit`], never by
	/// returning from `main` with a thread still in the gpu's driver.
	pub fn rest_in_update(&self, world: &mut World, start: Instant) {
		let was_exiting = world.should_exit().is_some();
		self.rest(world, start);
		if !was_exiting && world.should_exit().is_some() {
			world.run_schedule(Last);
		}
	}

	/// Runs the world's tasks and serves their requests, with no update
	/// between, until `done` answers true or `within` passes, answering
	/// whether it did. `done` is asked first and after each wake.
	///
	/// What a runtime finishes as it ends, from a system ordered before
	/// [`AppExitSet`]: no update follows the one an [`AppExit`] is seen in, so
	/// a task still on its way then is dropped with the process.
	pub fn serve_until(
		world: &mut World,
		within: Duration,
		mut done: impl FnMut(&mut World) -> bool,
	) -> bool {
		let due = Instant::now() + within;
		let spawner = world
			.get_resource::<AsyncSpawner>()
			.cloned()
			.unwrap_or_default();
		let waker = world
			.get_resource::<FrameWaker>()
			.cloned()
			.unwrap_or_default();
		while !done(world) {
			// what was asked before this began is served without a wake
			beet_async::async_world_sync_point::<BeetAsyncSyncPoint>(world);
			if done(world) {
				break;
			}
			if Self::run_tasks_until(&spawner, &waker, due).is_none() {
				return false;
			}
		}
		true
	}

	/// Runs the world's executor and every main-thread executor, parked on
	/// their wakers, until `waker` wakes or `due` passes, `None` for the
	/// latter. The deadline wins a tie, so a stream of wakes never starves
	/// the update.
	fn run_tasks_until(
		spawner: &AsyncSpawner,
		waker: &FrameWaker,
		due: Instant,
	) -> Option<Wake> {
		// boxed, else each executor below keeps its own copy of it on the
		// stack every task runs on
		let gap = Box::pin(spawner.run(futures_lite::future::or(
			async {
				time_ext::sleep(due.saturating_duration_since(Instant::now()))
					.await;
				None
			},
			async { Some(waker.woken().await) },
		)));
		IoTaskPool::get().with_local_executor(|io| {
			AsyncComputeTaskPool::get().with_local_executor(|async_compute| {
				ComputeTaskPool::get().with_local_executor(|compute| {
					futures_lite::future::block_on(
						io.run(async_compute.run(compute.run(gap))),
					)
				})
			})
		})
	}
}

impl Plugin for WakeRunnerPlugin {
	fn build(&self, app: &mut App) {
		let runner = Self {
			frame: self.frame,
			rest: self.rest,
			parallel: self.parallel,
		};
		app.set_runner(move |mut app: App| {
			// as bevy's runner: let the plugins finish before the first update
			if app.plugins_state() != PluginsState::Cleaned {
				while app.plugins_state() == PluginsState::Adding {
					bevy::tasks::tick_global_task_pools_on_main_thread();
				}
				app.finish();
				app.cleanup();
			}
			let waker = app
				.world()
				.get_resource::<FrameWaker>()
				.cloned()
				.unwrap_or_default();
			if !runner.parallel {
				Self::run_single_threaded(&mut app);
			}
			loop {
				let start = Instant::now();
				// a wake before this update is answered by it
				waker.clear();
				app.update();
				if let Some(exit) = app.should_exit() {
					drop(app);
					#[cfg(unix)]
					ExitSignalPlugin::end_as_asked();
					return exit;
				}
				runner.rest(app.world_mut(), start);
			}
		});
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::app::MainScheduleOrder;
	use bevy::app::ScheduleRunnerPlugin;
	use bevy::ecs::schedule::ScheduleLabel;
	use bevy::ecs::schedule::common_conditions;
	use core::sync::atomic::AtomicU32;
	use core::sync::atomic::Ordering;
	use core::time::Duration;
	use std::sync::Arc;

	const FRAME: Duration = Duration::from_millis(30);

	/// Runs `func` as a task on an `App` under the wake runner, exits the
	/// `App` when it ends, and returns the updates run: the `App` is moved
	/// into the runner, so the count lives outside it.
	fn run<Fut>(func: impl 'static + Send + FnOnce(AsyncWorld) -> Fut) -> u32
	where
		Fut: 'static + Send + Future<Output = ()>,
	{
		run_requesting(false, func)
	}

	/// As [`run`], every update writing [`RequestFrame`] when `request`.
	fn run_requesting<Fut>(
		request: bool,
		func: impl 'static + Send + FnOnce(AsyncWorld) -> Fut,
	) -> u32
	where
		Fut: 'static + Send + Future<Output = ()>,
	{
		let frames = Arc::new(AtomicU32::new(0));
		let counter = frames.clone();
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins
				.build()
				.disable::<ScheduleRunnerPlugin>()
				.add(WakeRunnerPlugin::new(FRAME)),
			AsyncPlugin::default(),
		))
		.add_systems(
			Update,
			move |mut frames: MessageWriter<RequestFrame>| {
				counter.fetch_add(1, Ordering::SeqCst);
				if request {
					frames.write(RequestFrame);
				}
			},
		);
		app.world_mut().run_async(async move |world| {
			func(world.clone()).await;
			world.write_message(AppExit::Success).await;
		});
		app.run();
		frames.load(Ordering::SeqCst)
	}

	/// Fifty sequential hops off the thread take fifty frames on a sleeping
	/// runner; here they complete inside a few.
	#[crate::test]
	fn polls_a_woken_task_before_the_next_frame() {
		let start = Instant::now();
		let frames = run(async |_| {
			for _ in 0..50 {
				// the async-io reactor thread wakes this one
				time_ext::sleep(Duration::from_millis(1)).await;
			}
		});
		(start.elapsed() < FRAME * 10).xpect_true();
		(frames < 10).xpect_true();
	}

	/// At rest no frame runs until a task wakes: a task sleeping ten frames
	/// costs the update that spawned it and the one its wake brings.
	///
	/// No exact count: the gap runs this thread's executors, which in a test
	/// binary also carry sibling tests' futures.
	#[crate::test]
	fn rests_until_a_task_wakes() {
		run(async |_| {
			time_ext::sleep(FRAME * 10).await;
		})
		.xpect_less_than(5);
	}

	/// REGRESSION: with `bevy_multithreaded` a world task runs on a worker
	/// thread, whose wakes never reached the runner, so what a timer there was
	/// to bring waited for the heartbeat.
	#[crate::test]
	fn a_task_on_any_thread_wakes_the_runner() {
		let start = Instant::now();
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins
				.build()
				.disable::<ScheduleRunnerPlugin>()
				.add(WakeRunnerPlugin::new(FRAME)),
			AsyncPlugin::default(),
		))
		.add_systems(Update, move |mut exit: MessageWriter<AppExit>| {
			if start.elapsed() > FRAME * 4 {
				exit.write(AppExit::Success);
			}
		});
		// asks nothing of the world, whose request would wake it by itself
		app.world_mut().run_async(async move |_| -> () {
			loop {
				time_ext::sleep(FRAME).await;
			}
		});
		app.run();
		start.elapsed().xpect_less_than(WakeRunnerPlugin::REST / 2);
	}

	/// Fifty world requests a worker thread awaits in turn are served as
	/// they are queued, not one a frame.
	#[crate::test]
	fn serves_a_workers_requests_at_once() {
		let start = Instant::now();
		let frames = run(async |world| {
			let (send, recv) = async_channel::bounded(1);
			std::thread::spawn(move || {
				futures_lite::future::block_on(async {
					for _ in 0..50 {
						world.with(|_| {}).await;
					}
				});
				send.try_send(()).ok();
			});
			recv.recv().await.ok();
		});
		(start.elapsed() < FRAME * 10).xpect_true();
		frames.xpect_less_than(10);
	}

	/// A request queued as the rest before an update ends is served by that
	/// update, past the systems ahead of its sync point, which see what it
	/// changed in the next rather than at the heartbeat.
	#[crate::test]
	fn a_request_served_by_an_update_brings_the_next() {
		#[derive(Component)]
		struct Asked;

		let start = Instant::now();
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins
				.build()
				.disable::<ScheduleRunnerPlugin>()
				.add(WakeRunnerPlugin::new(FRAME)),
			AsyncPlugin::default(),
		))
		.add_systems(
			First,
			|_: Populated<(), With<Asked>>,
			 mut exit: MessageWriter<AppExit>| {
				exit.write(AppExit::Success);
			},
		);
		app.world_mut().run_async_local(async move |world| {
			// past the first update, then holding the thread till the next is
			// due, the request queued in the meantime
			time_ext::sleep(Duration::from_millis(1)).await;
			std::thread::spawn(move || {
				futures_lite::future::block_on(async {
					world
						.with(|world: &mut World| {
							world.spawn(Asked);
						})
						.await;
				});
			});
			std::thread::sleep(FRAME * 2);
		});
		app.run();
		start.elapsed().xpect_less_than(WakeRunnerPlugin::REST / 2);
	}

	/// A system asking for a frame at a time has one then, rather than at the
	/// heartbeat, and none before.
	#[crate::test]
	fn runs_a_frame_at_its_time() {
		const WAIT: Duration = Duration::from_millis(200);
		let start = Instant::now();
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins
				.build()
				.disable::<ScheduleRunnerPlugin>()
				.add(WakeRunnerPlugin::new(FRAME)),
			AsyncPlugin::default(),
		))
		.add_systems(
			Update,
			move |mut frames: MessageWriter<RequestFrameAt>,
			      mut exit: MessageWriter<AppExit>| {
				if start.elapsed() >= WAIT {
					exit.write(AppExit::Success);
				}
				frames.write(RequestFrameAt { at: start + WAIT });
			},
		);
		app.run();
		start.elapsed().xpect_greater_than(WAIT);
		start.elapsed().xpect_less_than(WakeRunnerPlugin::REST / 2);
	}

	/// REGRESSION: an exit written by a request served at rest, within the
	/// update of a loop another runner owns, was seen by nothing in [`Last`]:
	/// that loop ended first, and a shell's holder kept its socket.
	#[crate::test]
	fn an_exit_at_rest_is_seen_in_the_same_update() {
		#[derive(Debug, Clone, PartialEq, Eq, Hash, ScheduleLabel)]
		struct RestSchedule;

		let seen = Store::new(0);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin::default()))
			.init_schedule(RestSchedule)
			.add_systems(
				Last,
				(move || seen.set(seen.get() + 1))
					.run_if(common_conditions::on_message::<AppExit>),
			)
			.add_systems(RestSchedule, |world: &mut World| {
				// asked past the update's own systems, so served as it rests
				world.run_async(async |world| {
					world.write_message(AppExit::Success).await;
				});
				WakeRunnerPlugin::new(FRAME)
					.rest_in_update(world, Instant::now());
			})
			.world_mut()
			.resource_mut::<MainScheduleOrder>()
			.insert_after(Last, RestSchedule);
		app.update();
		app.should_exit().xpect_some();
		seen.get().xpect_eq(1);
	}

	/// A task on its way as a system serves until it is done ends within that
	/// system, its request of the world served, and one that never ends is
	/// waited for no longer than was said.
	#[crate::test]
	fn serves_a_task_until_it_is_done() {
		#[derive(Default, Resource)]
		struct Landed(bool);

		let mut world = AsyncPlugin.into_world();
		world.init_resource::<Landed>();
		world.run_async_local(async |world: AsyncWorld| {
			time_ext::sleep(FRAME).await;
			world
				.with(|world: &mut World| {
					world.resource_mut::<Landed>().0 = true;
				})
				.await;
		});
		let landed = |world: &mut World| world.resource::<Landed>().0;
		WakeRunnerPlugin::serve_until(&mut world, FRAME * 100, landed)
			.xpect_true();
		WakeRunnerPlugin::serve_until(&mut world, FRAME, |_| false)
			.xpect_false();
	}

	/// A system requesting frames keeps them coming while nothing else
	/// happens.
	#[crate::test]
	fn runs_a_requested_frame() {
		run_requesting(true, async |_| {
			time_ext::sleep(FRAME * 10).await;
		})
		.xpect_greater_than(5);
	}
}
