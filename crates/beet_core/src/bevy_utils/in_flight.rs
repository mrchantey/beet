//! An [`AsyncSpawner`]'s count of tasks in flight, and the idle wait that
//! releases the polling task's count while it waits on something outside it.
use crate::prelude::*;
use bevy::platform::sync::Arc;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use core::task::Context;
use core::task::Poll;

/// One task's share of its spawner's in-flight total: counted from spawn
/// until the last of the task and its idle waits drop, and released while the
/// task sits inside any [`AsyncSpawner::idle`].
pub(crate) struct TaskCount {
	/// The spawner's total.
	in_flight: Arc<AtomicUsize>,
	/// How many idle waits the task is inside, its count released while
	/// above zero, so nested waits release it once, shared with its
	/// [`AsyncTask`] so a holder can read it.
	idle_depth: Arc<AtomicUsize>,
}

impl TaskCount {
	/// Counts a new task in `in_flight`, its idle waits counted in
	/// `idle_depth`.
	pub(crate) fn acquire(
		in_flight: &Arc<AtomicUsize>,
		idle_depth: Arc<AtomicUsize>,
	) -> Arc<Self> {
		in_flight.fetch_add(1, Ordering::SeqCst);
		Arc::new(Self {
			in_flight: in_flight.clone(),
			idle_depth,
		})
	}

	// only an `Idle` that found its task enters, which needs the thread local
	#[cfg_attr(not(feature = "std"), allow(dead_code))]
	fn enter_idle(&self) {
		if self.idle_depth.fetch_add(1, Ordering::SeqCst) == 0 {
			self.in_flight.fetch_sub(1, Ordering::SeqCst);
		}
	}

	#[cfg_attr(not(feature = "std"), allow(dead_code))]
	fn exit_idle(&self) {
		if self.idle_depth.fetch_sub(1, Ordering::SeqCst) == 1 {
			self.in_flight.fetch_add(1, Ordering::SeqCst);
		}
	}
}

/// Released on drop: a task that panics or is dropped mid-flight still gives
/// back its count, or the world never reads as idle again and every
/// [`AsyncRunner::settle_async_tasks`] after it burns the whole frame cap.
impl Drop for TaskCount {
	fn drop(&mut self) {
		// every idle wait holds the count alive, so none is still open here
		self.in_flight.fetch_sub(1, Ordering::SeqCst);
	}
}

#[cfg(feature = "std")]
std::thread_local! {
	/// The task this thread is polling, set by [`Counted`] for the length of
	/// its poll so an [`Idle`] inside it finds the count it releases.
	static POLLING: core::cell::Cell<*const TaskCount> =
		const { core::cell::Cell::new(core::ptr::null()) };
}

/// A spawned task's future, holding its [`TaskCount`] and marking it as the
/// task being polled.
pub(crate) struct Counted<Fut> {
	fut: Fut,
	/// Held for its count, read to mark the poll where there is a thread local.
	#[cfg_attr(not(feature = "std"), allow(dead_code))]
	task: Arc<TaskCount>,
}

impl<Fut> Counted<Fut> {
	/// Counts `fut` in `in_flight` until it drops, its idle waits in
	/// `idle_depth`.
	pub(crate) fn new(
		fut: Fut,
		in_flight: &Arc<AtomicUsize>,
		idle_depth: Arc<AtomicUsize>,
	) -> Self {
		Self {
			fut,
			task: TaskCount::acquire(in_flight, idle_depth),
		}
	}
}

impl<Fut: Future> Future for Counted<Fut> {
	type Output = Fut::Output;

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		// SAFETY: `fut` is never moved out of the pinned `Counted`.
		let this = unsafe { self.get_unchecked_mut() };
		let fut = unsafe { Pin::new_unchecked(&mut this.fut) };
		cfg_if! {
			if #[cfg(feature = "std")] {
				let previous =
					POLLING.with(|polling| polling.replace(Arc::as_ptr(&this.task)));
				let poll = fut.poll(cx);
				POLLING.with(|polling| polling.set(previous));
				poll
			} else {
				fut.poll(cx)
			}
		}
	}
}

/// The future of [`AsyncSpawner::idle`].
struct Idle<Fut> {
	fut: Fut,
	/// The task released and the wake that ends its release, made on the
	/// first poll inside one.
	#[cfg(feature = "std")]
	wait: Option<std::sync::Arc<IdleWait>>,
}

/// An idle wait's release of its task, ended the moment the wait is woken
/// rather than when it is next polled, so a task whose wait has resolved
/// reads working before it resumes, on whatever thread polls it.
#[cfg(feature = "std")]
struct IdleWait {
	task: Arc<TaskCount>,
	/// Whether the task is released, false from a wake until the next poll.
	idle: core::sync::atomic::AtomicBool,
	/// The waker of the poll that released it, woken in turn.
	waker: std::sync::Mutex<Option<core::task::Waker>>,
}

#[cfg(feature = "std")]
impl IdleWait {
	/// Release the task, if it is not already.
	fn release(&self) {
		if !self.idle.swap(true, Ordering::SeqCst) {
			self.task.enter_idle();
		}
	}

	/// Count the task again, if it is released.
	fn resume(&self) {
		if self.idle.swap(false, Ordering::SeqCst) {
			self.task.exit_idle();
		}
	}
}

/// The waker an idle wait polls its future with, holding the wait weakly so
/// a waker the future leaves behind, ie in a channel, never keeps its task
/// counted.
#[cfg(feature = "std")]
struct IdleWaker(std::sync::Weak<IdleWait>);

#[cfg(feature = "std")]
impl std::task::Wake for IdleWaker {
	fn wake(self: std::sync::Arc<Self>) { self.wake_by_ref(); }

	fn wake_by_ref(self: &std::sync::Arc<Self>) {
		let Some(wait) = self.0.upgrade() else {
			return;
		};
		wait.resume();
		if let Some(waker) =
			wait.waker.lock().ok().and_then(|mut waker| waker.take())
		{
			waker.wake();
		}
	}
}

impl<Fut: Future> Future for Idle<Fut> {
	type Output = Fut::Output;

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		// SAFETY: `fut` is never moved out of the pinned `Idle`.
		let this = unsafe { self.get_unchecked_mut() };
		let fut = unsafe { Pin::new_unchecked(&mut this.fut) };
		cfg_if! {
			if #[cfg(feature = "std")] {
				if this.wait.is_none() {
					let polling = POLLING.with(|polling| polling.get());
					if !polling.is_null() {
						// SAFETY: `polling` is the `Arc` of the `Counted`
						// polling this future, alive for the length of this
						// poll, so taking a strong reference to it here is sound.
						let task = unsafe {
							Arc::increment_strong_count(polling);
							Arc::from_raw(polling)
						};
						this.wait = Some(std::sync::Arc::new(IdleWait {
							task,
							idle: core::sync::atomic::AtomicBool::new(false),
							waker: default(),
						}));
					}
				}
				match &this.wait {
					// released for the wait, until whatever it waits on wakes it
					Some(wait) => {
						wait.release();
						if let Ok(mut waker) = wait.waker.lock() {
							*waker = Some(cx.waker().clone());
						}
						let waker = core::task::Waker::from(std::sync::Arc::new(
							IdleWaker(std::sync::Arc::downgrade(wait)),
						));
						fut.poll(&mut Context::from_waker(&waker))
					}
					None => fut.poll(cx),
				}
			} else {
				fut.poll(cx)
			}
		}
	}
}

#[cfg(feature = "std")]
impl<Fut> Drop for Idle<Fut> {
	fn drop(&mut self) {
		if let Some(wait) = self.wait.take() {
			wait.resume();
		}
	}
}

impl AsyncSpawner {
	/// Await `fut` with the task polling it counted idle rather than in
	/// flight, for a wait on something outside the task that is not work: a
	/// file watcher's next event, a person's next post, a server coming up,
	/// another call's result. A settle then returns while it waits, and the
	/// task counts again from the moment `fut` resolves.
	///
	/// The task counts again the moment the wait is woken, before it is
	/// polled, so a settle never reads a task about to resume as idle.
	///
	/// The count released is the whole task's, so wrap only a wait the task
	/// has nothing else beside: inside an `or` or a join, a sibling's work
	/// would read idle with it, which is why a server racing its loop against
	/// its shutdown signal stays counted. Outside a spawned task, ie a test
	/// body awaiting directly, it is a plain await. Nested idle waits release
	/// the task once.
	pub fn idle<Fut: Future>(fut: Fut) -> impl Future<Output = Fut::Output> {
		Idle {
			fut,
			#[cfg(feature = "std")]
			wait: None,
		}
	}
}

#[cfg(all(test, feature = "std"))]
mod test {
	use crate::prelude::*;
	use bevy::app::TaskPoolOptions;

	fn test_app() -> App {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins.set(TaskPoolPlugin {
			task_pool_options: TaskPoolOptions::with_num_threads(2),
		}));
		app.add_plugins(AsyncPlugin);
		app
	}

	/// A task parked through [`AsyncSpawner::idle`], nested or not, reads
	/// idle while it waits and releases exactly its own count once it ends.
	#[crate::test]
	async fn idle_releases_the_count_while_parked() {
		let mut app = test_app();
		let spawner = app.world().resource::<AsyncSpawner>().clone();
		let (open, gate) = OnceValue::<()>::oneshot();
		spawner
			.spawn_local(async move {
				AsyncSpawner::idle(AsyncSpawner::idle(gate.wait())).await
			})
			.detach();
		AsyncRunner::tick(app.world()).await;
		spawner.in_flight().xpect_eq(0);
		open.signal(());
		AsyncRunner::flush_async_tasks(app.world_mut()).await;
		spawner.in_flight().xpect_eq(0);
	}

	/// A task reads idle while it waits, and working from the moment the
	/// wait is woken, before it is polled again.
	#[crate::test]
	async fn a_woken_wait_reads_working_before_it_resumes() {
		let app = test_app();
		let spawner = app.world().resource::<AsyncSpawner>().clone();
		let (open, gate) = OnceValue::<()>::oneshot();
		let (_busy_open, busy_gate) = OnceValue::<()>::oneshot();
		let task = spawner.spawn_local(async move {
			AsyncSpawner::idle(gate.wait()).await;
			busy_gate.wait().await;
		});
		AsyncRunner::tick(app.world()).await;
		task.is_idle().xpect_true();
		spawner.in_flight().xpect_eq(0);
		open.signal(());
		task.is_idle().xpect_false();
		spawner.in_flight().xpect_eq(1);
	}

	/// A task still working is counted while another waits idle beside it.
	#[crate::test]
	async fn idle_releases_only_its_own_task() {
		let app = test_app();
		let spawner = app.world().resource::<AsyncSpawner>().clone();
		let (_open, gate) = OnceValue::<()>::oneshot();
		let (_busy_open, busy_gate) = OnceValue::<()>::oneshot();
		spawner
			.spawn_local(async move { AsyncSpawner::idle(gate.wait()).await })
			.detach();
		spawner
			.spawn_local(async move { busy_gate.wait().await })
			.detach();
		AsyncRunner::tick(app.world()).await;
		spawner.in_flight().xpect_eq(1);
	}

	/// Outside a spawned task the wait releases nothing.
	#[crate::test]
	async fn idle_outside_a_task_is_a_plain_await() {
		let app = test_app();
		let spawner = app.world().resource::<AsyncSpawner>().clone();
		let (_open, gate) = OnceValue::<()>::oneshot();
		spawner
			.spawn_local(async move { gate.wait().await })
			.detach();
		AsyncRunner::tick(app.world()).await;
		AsyncSpawner::idle(async {}).await;
		spawner.in_flight().xpect_eq(1);
	}
}
