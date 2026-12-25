//! [`RelayedWakes`]: a task on a pool thread's local executor that yields to
//! the pool's shared queue.
use crate::prelude::*;
#[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))]
use bevy::tasks::IoTaskPool;
use core::future::Future;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;
use core::task::Waker;
use std::sync::Arc;
use std::task::Wake;

/// A task for an io thread's own local executor, each of its wakes relayed
/// through the queue every io thread shares.
///
/// An io thread ticks its local executor for as long as a task there is
/// ready, and only then takes from the shared queue, so a task waking itself
/// as it polls, ie one yielding in a loop until another is done, would hold
/// the thread for good. With one io thread the task it waits on may be in
/// that queue, never to run. Relayed, its next poll queues behind everything
/// already waiting there.
///
/// A single threaded pool has no shared queue, each thread's executor its
/// own, so there a wake goes straight to it. Its `spawn` also runs whatever
/// is ready before returning, which a waker must never do: a lock wakes its
/// waiters while holding its own list of them, and a waiter polled then waits
/// on that list for good.
pub(crate) struct RelayedWakes<Fut> {
	fut: Fut,
	/// The executor's last waker and the one relaying to it, rebuilt only
	/// when the executor's changes.
	waker: Option<(Waker, Waker)>,
}

impl<Fut> RelayedWakes<Fut> {
	pub(crate) fn new(fut: Fut) -> Self { Self { fut, waker: None } }
}

// no field is ever pinned, `fut` being `Unpin` itself
impl<Fut: Unpin> Unpin for RelayedWakes<Fut> {}

impl<Fut: Future + Unpin> Future for RelayedWakes<Fut> {
	type Output = Fut::Output;

	fn poll(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<Self::Output> {
		let this = &mut *self;
		let waker = match &this.waker {
			Some((inner, waker)) if inner.will_wake(cx.waker()) => waker,
			_ => {
				let waker =
					Waker::from(Arc::new(RelayWake(cx.waker().clone())));
				&this.waker.insert((cx.waker().clone(), waker)).1
			}
		};
		Pin::new(&mut this.fut).poll(&mut Context::from_waker(waker))
	}
}

/// The waker of a [`RelayedWakes`] task.
struct RelayWake(Waker);

impl Wake for RelayWake {
	fn wake(self: Arc<Self>) { self.wake_by_ref(); }

	fn wake_by_ref(self: &Arc<Self>) {
		cfg_if! {
			if #[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))] {
				let inner = self.0.clone();
				IoTaskPool::get()
					.spawn(async move { inner.wake() })
					.detach();
			} else {
				self.0.wake_by_ref();
			}
		}
	}
}

#[cfg(all(test, feature = "bevy_multithreaded", not(target_arch = "wasm32")))]
mod test {
	use super::RelayedWakes;
	use crate::prelude::*;
	use bevy::tasks::IoTaskPool;
	use bevy::tasks::TaskPool;
	use bevy::tasks::TaskPoolBuilder;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::Ordering;
	use std::sync::Arc;

	/// A local task yielding on its pool's one thread until a task of the
	/// shared queue is done lets that task run.
	#[crate::test]
	async fn a_yielding_task_lets_the_shared_queue_run() {
		IoTaskPool::get_or_init(TaskPool::default);
		let pool = Arc::new(TaskPoolBuilder::new().num_threads(1).build());
		let (send, recv) = async_channel::bounded::<()>(1);
		let shared = pool.clone();
		pool.spawn(async move {
			let yields = async move {
				let done = Arc::new(AtomicBool::new(false));
				let finished = done.clone();
				shared
					.spawn(
						async move { finished.store(true, Ordering::SeqCst) },
					)
					.detach();
				// a pool dropped on its own thread would join itself
				drop(shared);
				while !done.load(Ordering::SeqCst) {
					async_ext::yield_now().await;
				}
				send.send(()).await.ok();
			};
			// a pool's `spawn_local` is the current thread's executor
			IoTaskPool::get()
				.spawn_local(RelayedWakes::new(Box::pin(yields)))
				.detach();
		})
		.detach();
		recv.recv().await.unwrap();
	}
}
