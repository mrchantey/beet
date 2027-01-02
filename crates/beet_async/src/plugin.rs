use crate::bridge_future::AsyncSystemState;
use bevy::app::App;
use bevy::ecs::system::SystemParam;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Weak;

/// Plugin entry point for the async <-> ECS bridge system.
///
/// This plugin installs a configuration resource telling the driver([`crate::async_world_sync_point`]) how aggressively to drive work
/// at each sync point.
///
/// Conceptually, async tasks cannot directly access Bevy ECS state from arbitrary
/// threads or arbitrary times. Instead, they enqueue requests which are later
/// driven from a known `SyncPoint` on the world-owning thread.
///
/// This supports arbitrary async runtimes as well as multiple Bevy Worlds / Bevy Apps.
pub struct AsyncPlugin {
	/// Upper bound on how many internal async world ticks we perform each time a
	/// sync point system runs.
	///
	/// A single "tick" means:
	/// 1. collect queued bridge requests for that sync point,
	/// 2. wake the corresponding async tasks,
	/// 3. wait for each one to attempt a poll,
	/// 4. apply any deferred `SystemState` work back into the world.
	///
	/// We may need to do this multiple times because one task's progress can
	/// unblock another task that previously returned `Poll::Pending`.
	pub max_async_ticks_per_sync_point: usize,
}

impl Default for AsyncPlugin {
	fn default() -> Self {
		Self {
			max_async_ticks_per_sync_point: 100,
		}
	}
}

impl bevy::app::Plugin for AsyncPlugin {
	fn build(&self, app: &mut App) {
		let strong_world = StrongAsyncWorld::default();
		let weak_world = AsyncWorld(Arc::downgrade(&strong_world.0));
		app.insert_resource(AsyncTickBudget(
			self.max_async_ticks_per_sync_point,
		))
		.insert_resource(strong_world)
		.insert_resource(weak_world);
	}
}

/// Internal resource to manage a limit on how many times we try to drive the async <-> ecs bridge
/// per sync point.
#[derive(bevy::ecs::resource::Resource, Clone)]
pub struct AsyncTickBudget(pub usize);

/// This resource gives one the ability to create a bridge between an async task and the ecs.
/// By calling [`AsyncWorld::system_state`] you create a new bridge between an async task
/// and the ecs.
#[derive(bevy::ecs::resource::Resource, Default, Clone)]
pub struct AsyncWorld(pub(crate) Weak<crate::bridge_request::AsyncWorldInner>);

/// [`StrongAsyncWorld`] is the singular strong handle to the Inner that lives in a private Resource.
/// We only expose [`Weak`] handles publicly so we can rely on the behavior that if the `World`
/// is dropped then we can detect it by a failing [`Weak::upgrade`]
#[derive(bevy::ecs::resource::Resource, Default, Clone)]
pub(crate) struct StrongAsyncWorld(
	pub(crate) Arc<crate::bridge_request::AsyncWorldInner>,
);

impl AsyncWorld {
	/// Run `func` whenever a task queues a request for a sync point, from
	/// whichever thread polled it, ie to wake a runner resting between
	/// frames. Only the first registration is kept, and none once the world
	/// has dropped.
	pub fn on_request(&self, func: impl 'static + Fn() + Send + Sync) {
		if let Some(inner) = self.0.upgrade() {
			inner.on_request(Arc::new(func));
		}
	}

	/// Whether a panic on this thread now is one task's to raise rather than
	/// its caller's: the driver is running that task's work for it.
	pub fn is_catching() -> bool { crate::bridge_work::is_catching() }

	/// Creates a reusable async handle for accessing the ECS with the
	/// `SystemParam` type `P`.
	///
	/// This is the entry-point to let an
	/// async task interact with Bevy ECS state.
	///
	/// The returned [`AsyncSystemState<P>`]:
	/// - is cheap to clone,
	/// - can be moved into async tasks,
	/// - does not access the world immediately,
	///
	/// [`AsyncSystemState<P>`] waits until a matching sync point drives the bridge and
	/// temporarily grants safe ECS access.
	///
	/// You create one of these from a cloned [`AsyncWorld`] resource and
	/// then call [`AsyncSystemState::bridge`] inside async code whenever you want to access the ECS.
	///
	/// # Example
	/// ```rust
	/// use bevy::app::prelude::*;
	/// use bevy::app::ScheduleRunnerPlugin;
	/// use bevy::ecs::prelude::*;
	/// use bevy::tasks::AsyncComputeTaskPool;
	/// use bevy::platform::sync::atomic::AtomicBool;
	/// use bevy::platform::sync::atomic::Ordering;
	/// use beet_async::prelude::*;
	///
	/// struct ExampleSyncPoint;
	/// static ACCESS_RAN: AtomicBool = AtomicBool::new(false);
	/// fn main() {
	///   let mut app = App::new();
	///   app.add_plugins((AsyncPlugin::default(), ScheduleRunnerPlugin::default(), TaskPoolPlugin::default()));
	///   app.add_systems(Update, async_world_sync_point::<ExampleSyncPoint>);
	///   app.add_systems(Startup, move |world: Res<AsyncWorld>| {
	///       let world = world.clone();
	///       // `spawn_local`: the sync point ticks this thread's executor, so the
	///       // bridge completes within one update. A `spawn` onto a worker thread
	///       // races it, needing more updates.
	///       AsyncComputeTaskPool::get().spawn_local(async move {
	///           let system_state = world.system_state::<Commands>();
	///           system_state.bridge(ExampleSyncPoint, |mut commands: Commands| {
	///               commands.spawn_empty();
	///               ACCESS_RAN.store(true, Ordering::Relaxed);
	///           }).await.unwrap();
	///       }).detach();
	///   });
	///   app.update();
	///
	///   assert!(ACCESS_RAN.load(Ordering::Relaxed));
	/// }
	///
	/// ```
	///
	/// `P` is stored lazily, meaning the underlying `SystemState<P>` is only
	/// initialized when the bridge is first driven against a real `World`.
	pub fn system_state<P: SystemParam + 'static>(
		&self,
	) -> AsyncSystemState<P> {
		AsyncSystemState::new(self.clone())
	}
}
