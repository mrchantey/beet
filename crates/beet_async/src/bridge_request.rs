use crate::bridge_ticker::BridgeTicker;
use crate::bridge_work::DriverWork;
use crate::plugin::AsyncTickBudget;
use crate::plugin::StrongAsyncWorld;
use crate::system_state::ErasedSystemStateCell;
use crate::wake_signal::WakeSignaler;
use bevy::ecs::prelude::IntoSystemSet;
use bevy::ecs::prelude::SystemSet;
use bevy::ecs::prelude::World;
use bevy::ecs::schedule::InternedSystemSet;
use bevy::platform::prelude::vec;
use bevy::platform::sync::Arc;
use bevy::platform::sync::atomic::AtomicBool;
use bevy::platform::sync::atomic::AtomicUsize;
use bevy::platform::sync::atomic::Ordering;
use core::task::Context;

/// Drives the queued bridge work for `SyncPoint`.
///
/// Every queued bridge request is guaranteed to be *woken*, so a future this thread or a worker
/// polls runs its own work while the world is published. Work its future has not run by the time
/// the world is taken back, ie of a future on the JS event loop, which nothing here can poll, the
/// driver runs itself, waking the future to collect the answer.
///
/// This function attempts to tick queued work several times, up to `AsyncTickBudget`.
/// If one internal tick finds no work, we opportunistically tick the world's executor and
/// try once more before returning early.
///
/// We tick queued work multiple times for two reasons. The first is that serial `.await` calls
/// should try to all be completed within the same `SyncPoint` such as
/// ```rust,ignore
/// let health = task_1.run(|health: Single<&Health, With<Player>>| {
///     health.0
/// }).await;
/// if health == 0 {
///     return;
/// }
/// task_1.run(|commands: Commands| {
///     commands.trigger(PlayerDoesAttack);
/// }).await;
/// ```
/// The second reason is spoken of prior. Poll may fail to finish for a variety of reasons and
/// should be given several chances before giving up.
pub fn async_world_sync_point<SyncPoint: 'static>(world: &mut World) {
	// Derive the stable interned system-set key used to look up requests queued
	// for this exact sync point type.
	let sync_point = async_world_sync_point::<SyncPoint>
		.into_system_set()
		.intern();
	let async_world = world.get_resource::<StrongAsyncWorld>().unwrap().clone();
	// Read the configured maximum number of internal attempts we are willing to
	// perform during this `SyncPoint`.
	let max_ticks = world.get_resource::<AsyncTickBudget>().unwrap().0;
	async_world.0.answered.store(0, Ordering::Release);
	// the executor serving *this* world, resolved once and reused for every tick
	// below (see `BridgeTicker`).
	let ticker = BridgeTicker::resolve(world);
	for _ in 0..max_ticks {
		// Drive once. If no work was found, we may truly be done.
		// but we should give external task pools one more opportunity to make newly-woken
		// tasks runnable.
		if async_world.0.tick_sync_point(sync_point, world, &ticker)
			== TickResult::NoWork
		{
			ticker.tick();
			// Retry once after ticking. If we are still idle, there is no more
			// immediately available progress to make.
			if async_world.0.tick_sync_point(sync_point, world, &ticker)
				== TickResult::NoWork
			{
				return;
			}
		}
	}
}

#[derive(Default)]
pub(crate) struct AsyncWorldInner {
	pub(crate) bridge_requests:
		keyed_concurrent_queue::KeyedQueues<InternedSystemSet, BridgeRequest>,
	world_scope: scoped_static_storage::ScopedStatic<World>,
	/// Whether `world_scope` currently publishes a world. The pointer sits
	/// behind the scope mutex, which a future holds for the length of its
	/// closure, so a failed `try_with` cannot tell a contended lock from an
	/// unpublished world; this flag, held for a superset of the pointer's
	/// lifetime, answers that in [`park`](Self::park).
	published: AtomicBool,
	/// The requests the running sync point has answered in their own polls.
	answered: AtomicUsize,
	/// Called whenever a request is queued, set by [`AsyncWorld::on_request`].
	on_request: bevy::platform::sync::OnceLock<OnRequest>,
}

/// What [`AsyncWorld::on_request`] registers.
pub(crate) type OnRequest = Arc<dyn Fn() + Send + Sync>;

#[cfg(feature = "std")]
std::thread_local! {
	/// The worlds whose bridge closure is running on this thread, by inner
	/// address: a request contending for one of these from a nested tick (the
	/// closure spawns, the spawn ticks, the tick polls a sibling) has the
	/// holder up its own stack, so re-polling could never find it released.
	static HELD: core::cell::RefCell<bevy::platform::prelude::Vec<usize>> =
		const { core::cell::RefCell::new(bevy::platform::prelude::Vec::new()) };
}

impl AsyncWorldInner {
	/// The requests a sync point answers in their own polls. A task awaiting
	/// one after another never yields while each is answered at once, so one
	/// that loops on the world would otherwise hold the sync point for ever.
	/// Those past it are queued, [`AsyncTickBudget`] bounding how many of them
	/// the driver takes up.
	const MAX_ANSWERS: usize = 1_000;

	/// Whether the sync point has answered all the requests it will in their own
	/// polls.
	pub(crate) fn is_spent(&self) -> bool {
		self.answered.load(Ordering::Acquire) >= Self::MAX_ANSWERS
	}

	/// Count a request answered in its own poll. One that polled and found the
	/// world held is none, however often it asks again.
	pub(crate) fn count_answer(&self) {
		self.answered.fetch_add(1, Ordering::AcqRel);
	}

	/// Run `func` against the published world, `None` if none is published or
	/// another closure holds it.
	pub(crate) fn try_with<R>(
		&self,
		func: impl FnOnce(&mut World) -> R,
	) -> Option<R> {
		self.world_scope
			.try_with(|world| {
				#[cfg(feature = "std")]
				let _held = Held::enter(self.key());
				func(world)
			})
			.ok()
	}

	/// Park a future whose [`try_with`](Self::try_with) found no world: a
	/// queued request for the next sync point, or an immediate re-poll while
	/// the world is published on another thread's watch, meaning the scope
	/// lock was merely contended. A queued request only drains once the scope
	/// ends, and a driver ticking nested work (a test suite's sibling futures,
	/// each driving its own world) can hold the scope open for seconds, so
	/// queueing under it starves the future. One the sync point is too
	/// [spent](Self::is_spent) to answer is always queued.
	///
	/// Returns the wake signal to hold until the next poll, `None` on a re-poll.
	pub(crate) fn park(
		&self,
		system_set: InternedSystemSet,
		work: Arc<dyn DriverWork>,
		system_state: Option<Arc<dyn ErasedSystemStateCell>>,
		is_spent: bool,
		cx: &Context<'_>,
	) -> Option<WakeSignaler> {
		if !is_spent && self.contended() {
			cx.waker().wake_by_ref();
			return None;
		}
		let (wake_signal, wake_waiter) = crate::wake_signal::pair();
		self.bridge_requests
			.try_send(&system_set, BridgeRequest {
				waker: cx.waker().clone(),
				wake_waiter,
				work,
				system_state,
			})
			.ok()
			.unwrap();
		if let Some(on_request) = self.on_request.get() {
			on_request();
		}
		// the driver may have published and drained between the check above
		// and the push, leaving the request unseen until the scope ends: re-poll
		// to take the direct path instead. The stale entry costs one spurious
		// wake, its signal released by the next poll.
		if !is_spent && self.contended() {
			cx.waker().wake_by_ref();
		}
		Some(wake_signal)
	}

	/// Whether the world is published with its closure running on another
	/// thread, so a re-poll can find it released. A closure up this thread's
	/// own stack cannot finish until the poll returns; without threads it is
	/// the only kind.
	fn contended(&self) -> bool {
		#[cfg(feature = "std")]
		let held_here = HELD.with(|held| held.borrow().contains(&self.key()));
		#[cfg(not(feature = "std"))]
		let held_here = true;
		self.published.load(Ordering::Acquire) && !held_here
	}

	#[cfg(feature = "std")]
	fn key(&self) -> usize { self as *const Self as usize }

	/// Register `func` to run whenever a request is queued, keeping only the
	/// first.
	pub(crate) fn on_request(&self, func: OnRequest) {
		let _ = self.on_request.set(func);
	}

	/// Run `func` with `world` published to bridged futures, the pointer's
	/// scope nested inside the flag's so the flag never reads false while the
	/// pointer is set.
	fn publish<R>(&self, world: &mut World, func: impl FnOnce() -> R) -> R {
		struct Unpublish<'a>(&'a AtomicBool);
		impl Drop for Unpublish<'_> {
			fn drop(&mut self) { self.0.store(false, Ordering::Release); }
		}
		self.published.store(true, Ordering::Release);
		let _unpublish = Unpublish(&self.published);
		self.world_scope.scope(world, func)
	}

	/// This ticks a single sync point, requesting the poll of all tasks in that sync point.
	/// Each has its work run, by its own future or, where that never polled, by this driver.
	///
	/// The flow of logic is the following:
	/// 1. We first drain the queue for our `SyncPoint`.
	/// 2. Expose our `World` through `world_scope`.
	/// 3. Wake all our `BridgeFuture`s and give them the chance to poll.
	/// 4. Run the work of those that did not.
	/// 5. Apply our `SystemState` back into the `World`. (Things like `Commands`).
	fn tick_sync_point(
		&self,
		sync_point: InternedSystemSet,
		world: &mut World,
		ticker: &BridgeTicker,
	) -> TickResult {
		let mut queued_requests = vec![];
		while let Ok(queued_task_bridge) =
			self.bridge_requests.get_or_create(&sync_point).pop()
		{
			queued_requests.push(queued_task_bridge);
		}
		// If no requests were waiting then report idle so the caller can decide whether to stop
		// or attempt one more task-pool tick.
		if queued_requests.is_empty() {
			return TickResult::NoWork;
		}
		// Make this `World` temporarily visible to our waking futures, wake them all and
		// wait for them to poll.
		self.publish(world, || {
			wake_requests_and_wait(&queued_requests, ticker)
		});
		for request in queued_requests {
			request.finish(world);
		}
		TickResult::DidWork
	}
}

/// Marks a world's closure as running on the current thread for the length of
/// the closure (see [`AsyncWorldInner::contended`]).
#[cfg(feature = "std")]
struct Held(usize);

#[cfg(feature = "std")]
impl Held {
	fn enter(key: usize) -> Self {
		HELD.with(|held| held.borrow_mut().push(key));
		Self(key)
	}
}

#[cfg(feature = "std")]
impl Drop for Held {
	fn drop(&mut self) {
		HELD.with(|held| {
			let mut held = held.borrow_mut();
			if let Some(index) = held.iter().rposition(|key| *key == self.0) {
				held.swap_remove(index);
			}
		});
	}
}

/// We need to notify all our Wakers that have queued that we've dropped so they can error
impl Drop for AsyncWorldInner {
	fn drop(&mut self) {
		for bridge_requests in
			self.bridge_requests.inner().read().unwrap().values()
		{
			while let Ok(request) = bridge_requests.pop() {
				request.waker.wake();
			}
		}
	}
}

/// Whether a tick attempt made any progress.
#[derive(PartialEq)]
enum TickResult {
	/// We found and processed at least one queued bridge request.
	DidWork,
	/// There was no queued work available for the `SyncPoint`.
	NoWork,
}

/// A queued access request bridging an async task into ECS.
pub(crate) struct BridgeRequest {
	/// Waker for the async future (`crate::bridge_future::BridgeFuture`) that wants ECS access.
	/// When the `SyncPoint` is driven, this waker is fired so the future can
	/// poll while `world_scope` exposes the current `World`.
	pub(crate) waker: core::task::Waker,
	/// Our custom primitive that lets us wait until all the futures have tried to run before
	/// continuing.
	pub(crate) wake_waiter: crate::wake_signal::WakeWaiter,
	/// What the future wants of the world.
	pub(crate) work: Arc<dyn DriverWork>,
	/// Holds what the work deferred, `None` for exclusive access.
	pub(crate) system_state: Option<Arc<dyn ErasedSystemStateCell>>,
}

impl BridgeRequest {
	/// Run the work if its future has not, apply what it deferred, and wake a
	/// future that has an answer to collect.
	fn finish(self, world: &mut World) {
		let wake = self.work.run(world);
		if let Some(system_state) = self.system_state {
			system_state.apply(world);
		}
		if wake {
			self.waker.wake();
		}
	}
}

/// Wake every request's future, then tick until each has polled or
/// [`MAX_WAITS`] shows that nothing here polls it.
fn wake_requests_and_wait(requests: &[BridgeRequest], ticker: &BridgeTicker) {
	// all are woken before the first is waited for
	for request in requests {
		request.waker.wake_by_ref();
	}
	ticker.tick();

	let mut waits = 0;
	for request in requests {
		// a woken future may be polled by this thread alone (a local task, or
		// every task without worker threads), and one tick runs at most 100
		// tasks per executor, so keep ticking rather than block on a poll only
		// this thread makes
		while waits < MAX_WAITS
			&& !request.wake_waiter.wait_timeout(TICK_INTERVAL)
		{
			ticker.tick();
			waits += 1;
		}
	}
}

/// How long the driver waits on a woken future's signal between ticks.
const TICK_INTERVAL: core::time::Duration =
	core::time::Duration::from_millis(1);

/// How many times the driver waits before running what is left itself.
const MAX_WAITS: usize = 20;
