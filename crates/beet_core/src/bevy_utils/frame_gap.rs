//! [`FrameGap`]: the wait between one update and the next when the JS event
//! loop is the host.
use crate::prelude::*;
use core::future::Future;
use core::future::poll_fn;
use core::pin::Pin;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use core::task::Context;
use core::task::Poll;
use core::task::Waker;
use core::time::Duration;
use std::sync::Arc;
use std::sync::Mutex;
use std::task::Wake;

/// The gap between the updates of a loop driving a world until a future
/// resolves: one turn of the event loop while anything is happening, and once
/// nothing is, parked until the future or one of the world's tasks is woken.
///
/// A turn of the event loop is around a millisecond, so a loop taking one per
/// update spends all of a wait on the host (a fetch, a bucket read) running a
/// schedule with nothing to do, and a serverless host bills that cpu.
///
/// Parked, the loop still updates every [`FRAME`](Self::FRAME), for a system
/// that advances by the frame. It never parks for a spawner whose tasks it
/// cannot watch, ie a custom runtime's.
///
/// The wasm twin of `WakeRunnerPlugin`, which parks a thread instead.
pub(crate) struct FrameGap {
	spawner: AsyncSpawner,
	/// The spawner's next task, held between updates as it is what registers
	/// for that task's wake.
	next_task: Option<LocalBoxedFuture<'static, ()>>,
	wakes: Arc<WakeFlag>,
	/// Consecutive updates with nothing woken.
	idle: usize,
	/// The longest wait between updates.
	frame: Duration,
}

impl FrameGap {
	/// The default longest wait between updates, around sixty a second.
	const FRAME: Duration = Duration::from_millis(16);

	pub(crate) fn new(spawner: AsyncSpawner) -> Self {
		Self {
			spawner,
			next_task: None,
			wakes: default(),
			idle: 0,
			frame: Self::FRAME,
		}
	}

	/// Polls `fut` once, then watches both it and the spawner's tasks for the
	/// next wake.
	pub(crate) async fn poll_once<Fut: Future>(
		&mut self,
		mut fut: Pin<&mut Fut>,
	) -> Option<Fut::Output> {
		poll_fn(|cx| {
			self.idle = if self.wakes.take() { 0 } else { self.idle + 1 };
			self.wakes.forward_to(cx.waker());
			let waker = Waker::from(self.wakes.clone());
			let mut cx = Context::from_waker(&waker);
			if let Poll::Ready(out) = fut.as_mut().poll(&mut cx) {
				return Poll::Ready(Some(out));
			}
			// a task that ran may have left more to do, and one that cannot be
			// watched always may have
			if self
				.spawner
				.poll_next_task(&mut self.next_task, &mut cx)
				.is_ready()
			{
				self.wakes.set();
			}
			Poll::Ready(None)
		})
		.await
	}

	/// Waits until the next update is due.
	pub(crate) async fn wait(&self) {
		if self.idle < AsyncRunner::STABLE_IDLE_FRAMES || self.wakes.is_set() {
			// hand control back to the event loop, or no timer or fetch fires
			time_ext::sleep_millis(0).await;
			return;
		}
		let woken = poll_fn(|cx| {
			self.wakes.forward_to(cx.waker());
			if self.wakes.is_set() {
				Poll::Ready(())
			} else {
				Poll::Pending
			}
		});
		futures_lite::future::or(woken, time_ext::sleep(self.frame)).await;
	}
}

/// Remembers that it was woken, and wakes the task driving the loop.
#[derive(Default)]
struct WakeFlag {
	woken: AtomicBool,
	driver: Mutex<Option<Waker>>,
}

impl WakeFlag {
	/// Wakes `waker` on the next wake.
	fn forward_to(&self, waker: &Waker) {
		*self.driver.lock().unwrap() = Some(waker.clone());
	}
	fn set(&self) { self.woken.store(true, Ordering::SeqCst); }
	fn is_set(&self) -> bool { self.woken.load(Ordering::SeqCst) }
	/// Whether it was woken since the last take.
	fn take(&self) -> bool { self.woken.swap(false, Ordering::SeqCst) }
}

impl Wake for WakeFlag {
	fn wake(self: Arc<Self>) {
		self.set();
		let driver = self.driver.lock().unwrap().take();
		if let Some(driver) = driver {
			driver.wake();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Updates `world` until `fut` resolves, with a gap that never reaches its
	/// frame, so a wake it misses hangs the case rather than slowing it.
	async fn drive(world: &mut World, fut: impl Future<Output = ()>) {
		let spawner = world.resource::<AsyncSpawner>().clone();
		let mut gap = FrameGap::new(spawner.clone());
		gap.frame = Duration::from_secs(60 * 60);
		let mut fut = Box::pin(fut);
		loop {
			world.update_local();
			spawner.tick();
			if gap.poll_once(fut.as_mut()).await.is_some() {
				return;
			}
			gap.wait().await;
			spawner.tick();
		}
	}

	fn app() -> App {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin));
		app
	}

	/// Long enough for the gap to park.
	async fn park() { time_ext::sleep_millis(60).await; }

	#[crate::test]
	async fn the_future_ends_the_wait() {
		drive(app().world_mut(), async {
			park().await;
			park().await;
		})
		.await;
	}

	/// Each world access needs an update to answer it.
	#[crate::test]
	async fn a_task_ends_the_wait() {
		let mut app = app();
		let (send, recv) = OnceValue::oneshot();
		app.world_mut().run_async_local(async move |world| {
			for _ in 0..3 {
				park().await;
				for _ in 0..20 {
					world
						.with(|world: &mut World| world.entities().len())
						.await;
				}
			}
			send.signal(());
		});
		drive(app.world_mut(), recv.wait()).await;
	}
}
