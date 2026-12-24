//! An [`AsyncSpawner`]'s count of tasks in flight, and the idle wait that
//! releases the polling task's count while it waits on something outside it.
use crate::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use core::future::Future;
use core::pin::Pin;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use core::task::Context;
use core::task::Poll;

/// One task's share of its spawner's in-flight total: counted from spawn
/// until the last of the task and its idle waits drop, and released while the
/// task is parked inside any [`AsyncSpawner::idle`].
pub(crate) struct TaskCount {
	/// The spawner's total.
	in_flight: Arc<AtomicUsize>,
	/// Whether the count is released, shared with the task's [`AsyncTask`] so
	/// a holder can read it and written only under `state`.
	idle: Arc<AtomicBool>,
	/// What decides `idle`.
	state: Mutex<TaskState>,
}

/// What a task is doing, idle only while parked in a wait nothing has woken.
#[derive(Default)]
struct TaskState {
	/// How many idle waits the task is inside.
	waits: usize,
	/// Whether the task is being polled.
	polling: bool,
	/// Whether the task was woken since its last poll began.
	woken: bool,
}

impl TaskState {
	fn is_idle(&self) -> bool { self.waits > 0 && !self.polling && !self.woken }
}

impl TaskCount {
	/// Counts a new task in `in_flight`, whether it is released kept in
	/// `idle`.
	pub(crate) fn acquire(
		in_flight: &Arc<AtomicUsize>,
		idle: Arc<AtomicBool>,
	) -> Arc<Self> {
		in_flight.fetch_add(1, Ordering::SeqCst);
		Arc::new(Self {
			in_flight: in_flight.clone(),
			idle,
			state: default(),
		})
	}

	/// Changes the task's state, releasing its count as it turns idle and
	/// taking it back as it turns to work.
	// only an `Idle` that found its task waits, which needs the thread local
	#[cfg_attr(not(feature = "std"), allow(dead_code))]
	fn update(&self, change: impl FnOnce(&mut TaskState)) {
		let mut state = self.state.lock().unwrap();
		change(&mut state);
		let idle = state.is_idle();
		if self.idle.swap(idle, Ordering::SeqCst) == idle {
			return;
		}
		if idle {
			self.in_flight.fetch_sub(1, Ordering::SeqCst);
		} else {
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
	/// its poll so an [`Idle`] inside it finds the task it waits in.
	static POLLING: core::cell::Cell<*const TaskCount> =
		const { core::cell::Cell::new(core::ptr::null()) };
}

/// A spawned task's future, holding its [`TaskCount`] and marking it as the
/// task being polled. A wake marks the task as working at once rather than
/// when it is next polled, on whatever thread that is, so a task about to
/// resume never reads idle, whichever of the waits it is inside was woken.
pub(crate) struct Counted<Fut> {
	fut: Fut,
	/// Held for its count, read to mark the poll where there is a thread local.
	#[cfg_attr(not(feature = "std"), allow(dead_code))]
	task: Arc<TaskCount>,
	/// The executor's waker last polled with and the [`TaskWaker`] over it,
	/// kept so what the task waits on sees one waker across polls.
	#[cfg(feature = "std")]
	waker: Option<(core::task::Waker, core::task::Waker)>,
}

impl<Fut> Counted<Fut> {
	/// Counts `fut` in `in_flight` until it drops, whether it is parked idle
	/// kept in `idle`.
	pub(crate) fn new(
		fut: Fut,
		in_flight: &Arc<AtomicUsize>,
		idle: Arc<AtomicBool>,
	) -> Self {
		Self {
			fut,
			task: TaskCount::acquire(in_flight, idle),
			#[cfg(feature = "std")]
			waker: None,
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
				// 1. a waker marking the task woken, remade only for a new executor waker
				let waker = match &this.waker {
					Some((outer, waker)) if outer.will_wake(cx.waker()) => {
						waker.clone()
					}
					_ => {
						let waker = core::task::Waker::from(std::sync::Arc::new(
							TaskWaker {
								task: Arc::downgrade(&this.task),
								waker: cx.waker().clone(),
							},
						));
						this.waker = Some((cx.waker().clone(), waker.clone()));
						waker
					}
				};
				// 2. working for the length of the poll, a wake during it kept
				// for the next
				this.task.update(|state| {
					state.polling = true;
					state.woken = false;
				});
				let _polled = Polled {
					task: &this.task,
					previous: POLLING.with(|polling| {
						polling.replace(Arc::as_ptr(&this.task))
					}),
				};
				fut.poll(&mut Context::from_waker(&waker))
			} else {
				fut.poll(cx)
			}
		}
	}
}

/// Ends a task's poll on drop, so one that panics ends too.
#[cfg(feature = "std")]
struct Polled<'a> {
	task: &'a TaskCount,
	/// The task this thread was polling before.
	previous: *const TaskCount,
}

#[cfg(feature = "std")]
impl Drop for Polled<'_> {
	fn drop(&mut self) {
		POLLING.with(|polling| polling.set(self.previous));
		self.task.update(|state| state.polling = false);
	}
}

/// The waker a task is polled with, marking it woken before waking it. It
/// holds the task weakly, so a waker left behind, ie in a channel, never keeps
/// the task counted.
#[cfg(feature = "std")]
struct TaskWaker {
	task: bevy::platform::sync::Weak<TaskCount>,
	/// The executor's own.
	waker: core::task::Waker,
}

#[cfg(feature = "std")]
impl std::task::Wake for TaskWaker {
	fn wake(self: std::sync::Arc<Self>) { self.wake_by_ref(); }

	fn wake_by_ref(self: &std::sync::Arc<Self>) {
		if let Some(task) = self.task.upgrade() {
			task.update(|state| state.woken = true);
		}
		self.waker.wake_by_ref();
	}
}

/// The future of [`AsyncSpawner::idle`].
struct Idle<Fut> {
	fut: Fut,
	/// The task waiting, found on the first poll inside one.
	#[cfg(feature = "std")]
	task: Option<Arc<TaskCount>>,
}

impl<Fut: Future> Future for Idle<Fut> {
	type Output = Fut::Output;

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
		// SAFETY: `fut` is never moved out of the pinned `Idle`.
		let this = unsafe { self.get_unchecked_mut() };
		let fut = unsafe { Pin::new_unchecked(&mut this.fut) };
		#[cfg(feature = "std")]
		if this.task.is_none() {
			let polling = POLLING.with(|polling| polling.get());
			if !polling.is_null() {
				// SAFETY: `polling` is the `Arc` of the `Counted` polling this
				// future, alive for the length of this poll, so taking a strong
				// reference to it here is sound.
				let task = unsafe {
					Arc::increment_strong_count(polling);
					Arc::from_raw(polling)
				};
				task.update(|state| state.waits += 1);
				this.task = Some(task);
			}
		}
		fut.poll(cx)
	}
}

#[cfg(feature = "std")]
impl<Fut> Drop for Idle<Fut> {
	fn drop(&mut self) {
		if let Some(task) = self.task.take() {
			task.update(|state| state.waits -= 1);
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
	/// The task counts again the moment it is woken, before it is polled, so a
	/// settle never reads a task about to resume as idle, whichever of several
	/// waits it races was the one woken.
	///
	/// The count released is the whole task's, so wrap only a wait the task
	/// has nothing else beside: inside an `or` or a join, a sibling's wait on
	/// its own work would read idle with it, which is why a server racing its
	/// loop against its shutdown signal stays counted. Outside a spawned task, ie a test
	/// body awaiting directly, it is a plain await. Nested idle waits release
	/// the task once.
	pub fn idle<Fut: Future>(fut: Fut) -> impl Future<Output = Fut::Output> {
		Idle {
			fut,
			#[cfg(feature = "std")]
			task: None,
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

	/// A task racing several idle waits reads working from the moment one of
	/// them is woken, whatever the rest still wait on.
	#[crate::test]
	async fn a_race_reads_working_once_one_wait_is_woken() {
		let app = test_app();
		let spawner = app.world().resource::<AsyncSpawner>().clone();
		let (open, gate) = OnceValue::<()>::oneshot();
		let (_other_open, other_gate) = OnceValue::<()>::oneshot();
		let task = spawner.spawn_local(async move {
			async_ext::race_all([gate, other_gate].map(|gate| {
				AsyncSpawner::idle(async move { gate.wait().await })
			}))
			.await;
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
