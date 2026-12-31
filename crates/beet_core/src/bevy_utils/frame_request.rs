//! What brings a resting runner back: [`RequestFrame`] from a system,
//! [`FrameWaker`] from anywhere else.
use crate::prelude::*;
#[cfg(feature = "bevy_async")]
use atomic_waker::AtomicWaker;
#[cfg(feature = "bevy_async")]
use bevy::platform::sync::Arc;
#[cfg(feature = "bevy_async")]
use bevy::platform::sync::OnceLock;
#[cfg(feature = "bevy_async")]
use core::pin::Pin;
#[cfg(feature = "bevy_async")]
use core::sync::atomic::AtomicBool;
#[cfg(feature = "bevy_async")]
use core::sync::atomic::Ordering;
#[cfg(feature = "bevy_async")]
use core::task::Context;
#[cfg(feature = "bevy_async")]
use core::task::Poll;
#[cfg(feature = "bevy_async")]
use core::task::Waker;

/// Asks the runner for the next frame, written by a system with work left
/// that advances by [`Time`], ie a running animation or a pending timer.
///
/// A runner given no request rests until a task, a [`FrameWaker`] or its
/// heartbeat wakes it (see [`WakeRunnerPlugin`]), so every such system
/// writes one each update it has work left, as a windowed bevy app's reactive
/// mode asks with `RequestRedraw`. One that does not advances once a
/// heartbeat.
#[derive(Debug, Default, Clone, Copy, Message)]
pub struct RequestFrame;

/// Asks the runner for a frame once [`at`](Self::at) comes, written by a
/// system whose work is due by the wall clock, ie one polling files, so a
/// resting runner keeps its pace.
///
/// As a [`RequestFrame`] it is written each update the system has work left.
/// Only the earliest is kept, its frame being an update that asks again.
///
/// A board's runner has its own least pace, so none is asked of it.
#[cfg(all(feature = "bevy_async", feature = "std"))]
#[derive(Debug, Clone, Copy, Message)]
pub struct RequestFrameAt {
	/// When the frame is wanted.
	pub at: Instant,
}

#[cfg(all(feature = "bevy_async", feature = "std"))]
impl RequestFrameAt {
	/// A frame once `wait` has passed.
	pub fn after(wait: Duration) -> Self {
		Self {
			at: Instant::now() + wait,
		}
	}
}

/// Wakes a resting runner, from any thread: for an update, ie a producer
/// sending into a channel a system drains (a directory watcher), or to serve
/// the world requests a task queued from a worker thread. A world task wakes
/// it for an update whenever its own waker is woken, and a [`RequestFrame`]
/// at the end of the update it was written in.
///
/// Wakes coalesce: any number of each kind before the runner next rests are
/// one.
///
/// A runner parked in a loop of the operating system's, which waits on neither,
/// has each wake [relayed](Self::relay) to it.
#[cfg(feature = "bevy_async")]
#[derive(Debug, Clone, Default, Resource)]
pub struct FrameWaker {
	frame: Signal,
	requests: Signal,
	relay: Relay,
}

/// What a [`FrameWaker`] calls on a wake.
#[cfg(feature = "bevy_async")]
#[derive(Clone, Default)]
struct Relay(Arc<OnceLock<Box<dyn 'static + Send + Sync + Fn()>>>);

#[cfg(feature = "bevy_async")]
impl core::fmt::Debug for Relay {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("Relay")
			.field(&self.0.get().is_some())
			.finish()
	}
}

/// What woke a resting runner.
#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wake {
	/// An update is wanted.
	Frame,
	/// A task queued requests for the world.
	Requests,
}

#[cfg(feature = "bevy_async")]
impl FrameWaker {
	/// Wake the runner for an update.
	pub fn wake(&self) { self.send(&self.frame); }

	/// Calls `func` on each wake that is not one already pending, from
	/// whichever thread woke, ie sending an event loop the event that ends its
	/// wait. The first given is kept.
	pub fn relay(&self, func: impl 'static + Send + Sync + Fn()) {
		self.relay.0.set(Box::new(func)).ok();
	}

	/// Whether a wake has come that no update has answered.
	pub fn is_pending(&self) -> bool {
		self.frame.is_pending() || self.requests.is_pending()
	}

	fn send(&self, signal: &Signal) {
		if signal.send()
			&& let Some(relay) = self.relay.0.get()
		{
			relay();
		}
	}

	/// Wake the runner to serve the world requests a task queued.
	pub(crate) fn wake_for_requests(&self) { self.send(&self.requests); }

	/// Ready once woken, consuming the wake.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	pub(crate) async fn woken(&self) -> Wake {
		futures_lite::future::or(
			async {
				self.requests.recv().await;
				Wake::Requests
			},
			async {
				self.frame.recv().await;
				Wake::Frame
			},
		)
		.await
	}

	/// Drops the wakes an update about to run answers, called by a runner
	/// before each update.
	///
	/// One for requests stays: the update serves them past the systems ahead
	/// of its sync point, so what they change is wanted in another.
	pub fn clear(&self) { self.frame.take(); }

	/// Whether a wake of either kind has come that no update has answered,
	/// consuming it: what a runner waiting by a [relay](Self::relay) asks as an
	/// update ends, another being due where one has.
	pub fn take(&self) -> bool { self.frame.take() | self.requests.take() }

	/// System: wakes the runner for the frames requested this update. It runs
	/// in [`Last`], so a system requesting one there is ordered before it.
	pub fn wake_on_request(
		mut requests: MessageReader<RequestFrame>,
		waker: Res<Self>,
	) {
		if !requests.is_empty() {
			requests.clear();
			waker.wake();
		}
	}

	/// System: sleeps until the earliest [`RequestFrameAt`] in a task of the
	/// world's, whose waking brings the frame.
	#[cfg(feature = "std")]
	pub fn wake_at_request(
		mut commands: Commands,
		mut requests: MessageReader<RequestFrameAt>,
		mut next: Local<Option<Instant>>,
	) {
		let now = Instant::now();
		next.take_if(|next| *next <= now);
		let Some(at) = requests.read().map(|request| request.at).min() else {
			return;
		};
		if next.is_some_and(|next| next <= at) {
			return;
		}
		*next = Some(at);
		commands.queue(move |world: &mut World| {
			world.run_async(async move |_| {
				// no work of its own, so nothing settling waits it out
				AsyncSpawner::idle(time_ext::sleep(
					at.saturating_duration_since(now),
				))
				.await;
			});
		});
	}
}

/// One kind of wake, its pending wakes coalesced into one. The runner is the
/// one task ever waiting on it.
#[cfg(feature = "bevy_async")]
#[derive(Debug, Clone, Default)]
struct Signal(Arc<SignalInner>);

#[cfg(feature = "bevy_async")]
#[derive(Debug, Default)]
struct SignalInner {
	pending: AtomicBool,
	runner: AtomicWaker,
}

#[cfg(feature = "bevy_async")]
impl Signal {
	/// Whether this wake is the one now pending, `false` where one already was.
	fn send(&self) -> bool {
		let is_first = !self.0.pending.swap(true, Ordering::AcqRel);
		if is_first {
			self.0.runner.wake();
		}
		is_first
	}

	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	async fn recv(&self) {
		core::future::poll_fn(|cx| {
			// registered first, so a wake sent between the two is seen by one
			self.0.runner.register(cx.waker());
			match self.take() {
				true => Poll::Ready(()),
				false => Poll::Pending,
			}
		})
		.await
	}

	/// Whether a wake was pending, consuming it.
	fn take(&self) -> bool { self.0.pending.swap(false, Ordering::AcqRel) }

	fn is_pending(&self) -> bool { self.0.pending.load(Ordering::Acquire) }
}

/// A world task that wakes the [`FrameWaker`] along with its executor, so a
/// resting runner updates once the task can run.
#[cfg(feature = "bevy_async")]
pub(crate) struct WakesFrame<Fut> {
	fut: Fut,
	frame: FrameWaker,
	/// The executor's last waker and the one wrapping it, rebuilt only when
	/// the executor's changes.
	waker: Option<(Waker, Waker)>,
}

#[cfg(feature = "bevy_async")]
impl<Fut> WakesFrame<Fut> {
	pub(crate) fn new(fut: Fut, frame: FrameWaker) -> Self {
		Self {
			fut,
			frame,
			waker: None,
		}
	}
}

// no field is ever pinned, `fut` being `Unpin` itself
#[cfg(feature = "bevy_async")]
impl<Fut: Unpin> Unpin for WakesFrame<Fut> {}

#[cfg(feature = "bevy_async")]
impl<Fut: Future + Unpin> Future for WakesFrame<Fut> {
	type Output = Fut::Output;

	fn poll(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<Self::Output> {
		let this = &mut *self;
		let waker = match &this.waker {
			Some((inner, waker)) if inner.will_wake(cx.waker()) => waker,
			_ => {
				let waker = Waker::from(Arc::new(FrameWake {
					inner: cx.waker().clone(),
					frame: this.frame.clone(),
				}));
				&this.waker.insert((cx.waker().clone(), waker)).1
			}
		};
		Pin::new(&mut this.fut).poll(&mut Context::from_waker(waker))
	}
}

/// The waker of a [`WakesFrame`] task.
#[cfg(feature = "bevy_async")]
struct FrameWake {
	inner: Waker,
	frame: FrameWaker,
}

#[cfg(feature = "bevy_async")]
impl alloc::task::Wake for FrameWake {
	fn wake(self: Arc<Self>) { self.wake_by_ref(); }

	fn wake_by_ref(self: &Arc<Self>) {
		// scheduled first, so the update it brings finds it runnable
		self.inner.wake_by_ref();
		self.frame.wake();
	}
}

#[cfg(all(test, feature = "std", not(target_arch = "wasm32")))]
mod test {
	use super::Wake;
	use super::WakesFrame;
	use crate::prelude::*;

	#[crate::test]
	async fn wakes_coalesce() {
		let waker = FrameWaker::default();
		waker.wake();
		waker.wake();
		waker.woken().await.xpect_eq(Wake::Frame);
		waker.frame.is_pending().xpect_false();
	}

	/// An event loop hears of a wake once, however many come before the update
	/// answering them.
	#[crate::test]
	#[cfg(not(target_arch = "wasm32"))]
	fn relays_each_pending_wake_once() {
		let waker = FrameWaker::default();
		let relayed = Store::<u32>::default();
		waker.relay(move || relayed.set(relayed.get() + 1));
		waker.wake();
		waker.wake();
		relayed.get().xpect_eq(1);
		waker.is_pending().xpect_true();
		waker.clear();
		waker.is_pending().xpect_false();
		waker.wake();
		relayed.get().xpect_eq(2);
	}

	#[crate::test]
	async fn a_task_wake_wakes_the_frame() {
		let waker = FrameWaker::default();
		WakesFrame::new(
			Box::pin(time_ext::sleep(Duration::from_millis(1))),
			waker.clone(),
		)
		.await;
		waker.frame.is_pending().xpect_true();
	}

	/// A frame asked for later is no work in flight, so what settles the
	/// world, ie a request answered, never waits for it.
	#[crate::test]
	async fn a_later_frame_holds_no_settle() {
		const LATER: Duration = Duration::from_secs(60);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin));
		app.world_mut()
			.write_message(RequestFrameAt::after(LATER))
			.unwrap();
		app.update();
		let clock = OwnClock::start();
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		clock.elapsed().xpect_less_than(LATER / 60);
	}
}
