//! What brings a resting runner back: [`RequestFrame`] from a system,
//! [`FrameWaker`] from anywhere else.
use crate::prelude::*;
#[cfg(feature = "std")]
use bevy::platform::sync::Arc;
#[cfg(feature = "std")]
use core::pin::Pin;
#[cfg(feature = "std")]
use core::task::Context;
#[cfg(feature = "std")]
use core::task::Poll;
#[cfg(feature = "std")]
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
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, Message)]
pub struct RequestFrameAt {
	/// When the frame is wanted.
	pub at: Instant,
}

#[cfg(feature = "std")]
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
#[cfg(feature = "std")]
#[derive(Debug, Clone, Default, Resource)]
pub struct FrameWaker {
	frame: Signal,
	requests: Signal,
	relay: Relay,
}

/// What a [`FrameWaker`] calls on a wake.
#[cfg(feature = "std")]
#[derive(Clone, Default)]
struct Relay(Arc<std::sync::OnceLock<Box<dyn 'static + Send + Sync + Fn()>>>);

#[cfg(feature = "std")]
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

#[cfg(feature = "std")]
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
	#[cfg(not(target_arch = "wasm32"))]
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
	#[cfg(not(target_arch = "wasm32"))]
	pub fn clear(&self) { self.frame.clear(); }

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

/// One kind of wake, its pending wakes coalesced into one. The receiving
/// half serves the native runners alone.
#[cfg(feature = "std")]
#[derive(Debug, Clone)]
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Signal {
	sender: async_channel::Sender<()>,
	receiver: async_channel::Receiver<()>,
}

#[cfg(feature = "std")]
impl Default for Signal {
	fn default() -> Self {
		let (sender, receiver) = async_channel::bounded(1);
		Self { sender, receiver }
	}
}

#[cfg(feature = "std")]
impl Signal {
	/// Whether this wake is the one now pending, `false` where one already was.
	fn send(&self) -> bool { self.sender.try_send(()).is_ok() }

	#[cfg(not(target_arch = "wasm32"))]
	async fn recv(&self) { self.receiver.recv().await.ok(); }

	#[cfg(not(target_arch = "wasm32"))]
	fn clear(&self) { self.receiver.try_recv().ok(); }

	fn is_pending(&self) -> bool { !self.receiver.is_empty() }
}

/// A world task that wakes the [`FrameWaker`] along with its executor, so a
/// resting runner updates once the task can run.
#[cfg(feature = "std")]
pub(crate) struct WakesFrame<Fut> {
	fut: Fut,
	frame: FrameWaker,
	/// The executor's last waker and the one wrapping it, rebuilt only when
	/// the executor's changes.
	waker: Option<(Waker, Waker)>,
}

#[cfg(feature = "std")]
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
#[cfg(feature = "std")]
impl<Fut: Unpin> Unpin for WakesFrame<Fut> {}

#[cfg(feature = "std")]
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
#[cfg(feature = "std")]
struct FrameWake {
	inner: Waker,
	frame: FrameWaker,
}

#[cfg(feature = "std")]
impl std::task::Wake for FrameWake {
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
