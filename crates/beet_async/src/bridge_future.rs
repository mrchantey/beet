use crate::bridge_request;
use crate::bridge_work;
use crate::bridge_work::BridgeWork;
use crate::bridge_work::DriverWork;
use crate::plugin::AsyncWorld;
use crate::system_state::ErasedSystemStateCell;
use crate::system_state::SystemStateCell;
use crate::wake_signal::WakeSignaler;
use bevy::ecs::schedule::InternedSystemSet;
use bevy::ecs::schedule::IntoSystemSet;
use bevy::ecs::schedule::SystemSet;
use bevy::ecs::system::SystemParam;
use bevy::ecs::world::World;
use bevy::platform::sync::Arc;
use core::marker::PhantomData;

/// Handle that lets an async task request temporary access to an ECS
/// `SystemParam` or a tuple of them.
///
/// `P` is the typed system parameter the caller eventually wants, such as:
/// - [`bevy::ecs::prelude::Commands`]
/// - [`bevy::ecs::prelude::Res`]
/// - [`bevy::ecs::prelude::Query`]
/// - tuples of params
///
/// It is cheap to clone and intended to be passed into async tasks.
/// You can pass it into *multiple* tasks on separate threads and have them work concurrently
/// off of the same state, sharing `Locals`.
pub struct AsyncSystemState<P: SystemParam + 'static> {
	// `fn() -> P` so the handle's `Send`/`Sync` does not depend on `P`
	// (the real state lives in `system_state`, which is `Send + Sync`).
	pub(crate) _p: PhantomData<fn() -> P>,

	/// A `Weak` is used so tasks do not stay alive if the world is dropped.
	/// If the world goes away, upgrading this weak pointer fails and access
	/// returns [`BridgeError::WorldDropped`].
	pub(crate) world: AsyncWorld,

	/// Type-erased storage for the underlying `SystemState<P>`.
	///
	/// Each `AsyncSystemState<P>` keeps reusing the same typed system state across
	/// accesses so repeated operations do not rebuild it from scratch.
	///
	/// This is also important not only to persist params like `Local` but *also* so `Changed` and
	/// `Added` and other filters can work.
	pub(crate) system_state: Arc<dyn ErasedSystemStateCell>,
}

impl<P: SystemParam + 'static> Clone for AsyncSystemState<P> {
	fn clone(&self) -> Self {
		Self {
			_p: PhantomData,
			world: self.world.clone(),
			system_state: self.system_state.clone(),
		}
	}
}

impl<P: SystemParam + 'static> AsyncSystemState<P> {
	/// Create a new `AsyncSystemState` from an `AsyncWorld` matching the Api surface of
	/// `SystemState` with `World`.
	pub fn new(world: AsyncWorld) -> Self {
		Self {
			_p: PhantomData,
			world,
			#[cfg(feature = "std")]
			system_state: Arc::new(SystemStateCell::<P>::default()),
			#[cfg(not(feature = "std"))]
			system_state: Arc::from(bevy::platform::prelude::Box::new(
				SystemStateCell::<P>::default(),
			)
				as bevy::platform::prelude::Box<dyn ErasedSystemStateCell>),
		}
	}

	/// This function allows us to create a bridge between the async task we are in and the ecs
	/// world we want access to, effectively running a system from an async task.
	///
	/// We bridge *at* the `_sync_point` `SyncPoint` with our `bridge_fn`.
	pub fn bridge<BridgeFn, Out, SyncPoint: 'static>(
		&self,
		_sync_point: SyncPoint,
		bridge_fn: BridgeFn,
	) -> impl Future<Output = Result<Out, BridgeError>>
	+ use<P, BridgeFn, Out, SyncPoint>
	where
		for<'w, 's> BridgeFn: 'static + Send + FnOnce(P::Item<'w, 's>) -> Out,
		Out: 'static + Send,
	{
		let system_state = self.system_state.clone();
		let mut bridge_fn = Some(bridge_fn);
		BridgeFuture::new::<SyncPoint>(
			self.world.clone(),
			Some(self.system_state.clone()),
			move |world| {
				// We deliberately use `try_lock` rather than blocking. If
				// another bridge request is currently using the same system
				// state, we simply yield and try again once it has released it.
				let mut system_state = system_state.try_lock::<P>(world)?;

				if !system_state.meta().is_send() {
					return Some(Err(BridgeError::SystemParamValidation(
						bevy::ecs::system::SystemParamValidationError::invalid::<
							bevy::ecs::prelude::NonSend<()>,
						>(
							"Cannot have your system be non-send / exclusive"
						),
					)));
				}
				match system_state.get_mut(world) {
					Ok(param) => Some(Ok(bridge_fn.take()?(param))),
					Err(err) => {
						Some(Err(BridgeError::SystemParamValidation(err)))
					}
				}
			},
		)
	}
}

impl AsyncWorld {
	/// Bridge directly to the raw `&mut World` at `_sync_point`, bypassing
	/// `SystemState` entirely (beet patch, a divergence from upstream `bevy_async`).
	///
	/// Because [`scoped_static_storage::ScopedStatic::try_with`] hands the closure
	/// a real `&mut World` (mutex-serialized to one future at a time), this lets us
	/// run arbitrary exclusive world mutations and return their output directly,
	/// without the `SystemState`/deferred-apply layer.
	pub fn exclusive<Func, Out, SyncPoint: 'static>(
		&self,
		_sync_point: SyncPoint,
		func: Func,
	) -> impl Future<Output = Result<Out, BridgeError>> + use<Func, Out, SyncPoint>
	where
		for<'w> Func: 'static + Send + FnOnce(&'w mut World) -> Out,
		Out: 'static + Send,
	{
		let mut func = Some(func);
		BridgeFuture::new::<SyncPoint>(self.clone(), None, move |world| {
			Some(Ok(func.take()?(world)))
		})
	}
}

/// If the bridge cannot run, either because the system params were invalid, or because the world it
/// was referencing no longer exists, we return this error.
#[derive(thiserror::Error, Debug)]
pub enum BridgeError {
	/// The requested `SystemParam` was invalid in the current world context.
	/// for example trying to access a param that fails Bevy's usual validation like a missing
	/// Resource or using `Single` on something that has 0 or multiple instances.
	#[error(transparent)]
	SystemParamValidation(bevy::ecs::system::SystemParamValidationError),
	/// The world has been dropped, so we should just return.
	#[error("World no longer exists")]
	WorldDropped,
}

/// Future representing a single in-flight bridging request between our async task and our `World`.
struct BridgeFuture<Out> {
	/// What to run once there is a `World`, by this future or by the driver.
	work: Arc<BridgeWork<Result<Out, BridgeError>>>,
	request: BridgePoll,
}

/// The half of a [`BridgeFuture`] that is the same whatever it answers,
/// compiled once.
struct BridgePoll {
	/// Interned system-set key identifying which sync-point queue this future
	/// should be sent to.
	system_set: InternedSystemSet,
	/// The future's work as each queued request carries it.
	driver_work: Arc<dyn DriverWork>,
	/// Wake signal for the currently queued wake cycle, if any.
	///
	/// The future drops this at the end of `poll` which acts as acknowledgement that the wake
	/// has been handled.
	wake_signal: Option<WakeSignaler>,
	/// Holds what the work deferred, `None` for exclusive access.
	system_state: Option<Arc<dyn ErasedSystemStateCell>>,
	/// Weak bridge pointer so the loss of the world becomes a clean runtime error.
	world: AsyncWorld,
}

impl<Out: 'static + Send> BridgeFuture<Out> {
	fn new<SyncPoint: 'static>(
		world: AsyncWorld,
		system_state: Option<Arc<dyn ErasedSystemStateCell>>,
		attempt: impl 'static
		+ Send
		+ FnMut(&mut World) -> Option<Result<Out, BridgeError>>,
	) -> Self {
		let work = Arc::new(BridgeWork::new(attempt));
		Self {
			request: BridgePoll {
				system_set: bridge_request::async_world_sync_point::<SyncPoint>
					.into_system_set()
					.intern(),
				driver_work: bridge_work::erase(&work),
				wake_signal: None,
				system_state,
				world,
			},
			work,
		}
	}
}

impl<Out> Unpin for BridgeFuture<Out> {}

impl<Out> Future for BridgeFuture<Out> {
	type Output = Result<Out, BridgeError>;

	fn poll(
		mut self: core::pin::Pin<&mut Self>,
		cx: &mut core::task::Context<'_>,
	) -> core::task::Poll<Self::Output> {
		use core::task::Poll;

		// If we were previously woken by the sync-point driver, we will have a
		// `WakeSignaler` stored here.
		//
		// Dropping that signal at the end of this poll acts as the
		// acknowledgement that yes, this wake was observed and this task has
		// attempted its run, you may release the waiting on the other side.
		let _drop_at_end_of_scope = self.request.wake_signal.take();

		// The driver could not reach this future, so ran its work for it.
		if let Some(out) = self.work.take() {
			return Poll::Ready(out);
		}
		let Self { work, request } = &mut *self;
		let mut out = None;
		let polled = request.poll(cx, &mut |world| {
			out = work.run(world);
			out.is_some()
		});
		match (out, polled) {
			(Some(out), _) => Poll::Ready(out),
			(None, Err(err)) => Poll::Ready(Err(err)),
			(None, Ok(())) => Poll::Pending,
		}
	}
}

impl BridgePoll {
	/// Run `work`, answering whether it is done, where the world is in reach,
	/// else arrange for the next poll.
	fn poll(
		&mut self,
		cx: &mut core::task::Context<'_>,
		work: &mut dyn FnMut(&mut World) -> bool,
	) -> Result<(), BridgeError> {
		// Try to gain a strong reference to the bridge. If this fails, the world is gone,
		// so further access is impossible.
		let strong_world =
			self.world.0.upgrade().ok_or(BridgeError::WorldDropped)?;
		let is_spent = strong_world.is_spent();
		let ran = match is_spent {
			true => None,
			false => strong_world.try_with(|world| work(world)),
		};
		match ran {
			Some(true) => strong_world.count_answer(),
			// the typed state is held by a sibling request: re-poll rather than
			// wait on a driver wake that never comes for an unqueued future
			Some(false) => cx.waker().wake_by_ref(),
			// no world in reach, or none for a task that has had its share of
			// this sync point: queue for the next tick, or re-poll while the
			// world is published and its lock merely contended. The signal is
			// held so dropping it at the end of the next poll acknowledges the
			// driver's wake.
			None => {
				self.wake_signal = strong_world.park(
					self.system_set,
					self.driver_work.clone(),
					self.system_state.clone(),
					is_spent,
					cx,
				);
			}
		}
		Ok(())
	}
}
