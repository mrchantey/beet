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

/// Wakes a resting runner, from any thread: for an update, ie a producer
/// sending into a channel a system drains (a directory watcher), or to serve
/// the world requests a task queued from a worker thread. A world task wakes
/// it for an update whenever its own waker is woken, and a [`RequestFrame`]
/// at the end of the update it was written in.
///
/// Wakes coalesce: any number of each kind before the runner next rests are
/// one.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Default, Resource)]
pub struct FrameWaker {
	frame: Signal,
	requests: Signal,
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
	pub fn wake(&self) { self.frame.send(); }

	/// Wake the runner to serve the world requests a task queued.
	pub(crate) fn wake_for_requests(&self) { self.requests.send(); }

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

	/// Drops the wakes an update about to run answers.
	#[cfg(not(target_arch = "wasm32"))]
	pub(crate) fn clear(&self) {
		self.frame.clear();
		self.requests.clear();
	}

	/// Calls `func` from a thread of its own once per wake, until it returns
	/// false, ie forwarding wakes into an event loop that owns the main
	/// thread. A wake for an update is followed by at most one more a `frame`
	/// later, a wake for requests by the next at once.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn forward(
		&self,
		frame: Duration,
		mut func: impl 'static + Send + FnMut() -> bool,
	) {
		let waker = self.clone();
		std::thread::spawn(move || {
			loop {
				let wake = futures_lite::future::block_on(waker.woken());
				if !func() {
					break;
				}
				if wake == Wake::Frame {
					std::thread::sleep(frame);
				}
			}
		});
	}

	/// Wakes the runner for the frames requested this update.
	pub(crate) fn wake_on_request(
		mut requests: MessageReader<RequestFrame>,
		waker: Res<Self>,
	) {
		if !requests.is_empty() {
			requests.clear();
			waker.wake();
		}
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
	/// A no-op when a wake is already pending.
	fn send(&self) { self.sender.try_send(()).ok(); }

	#[cfg(not(target_arch = "wasm32"))]
	async fn recv(&self) { self.receiver.recv().await.ok(); }

	#[cfg(not(target_arch = "wasm32"))]
	fn clear(&self) { self.receiver.try_recv().ok(); }

	#[cfg(test)]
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
}
