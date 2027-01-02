//! A one-shot value channel, usable on `no_std`.
//!
//! A single value is published once via [`OnceValue::signal`] and the awaiting
//! task ([`OnceValueRx::wait`]) is woken. Every primitive is no_std-capable
//! through [`bevy::platform::sync`] + `core::*`, so this is the channel of
//! choice for async result hand-offs that must run on bare-metal targets.
//!
//! [`EventReply`] carries the sending half inside an event, so whoever
//! answers the event claims it and the one who triggered it awaits the answer.
use crate::prelude::*;

use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use core::future::Future;
use core::task::Poll;
use core::task::Waker;

/// The sending half of a [`OnceValue::oneshot`] channel.
pub struct OnceValue<T>(Arc<Mutex<OnceState<T>>>);
/// The receiving half of a [`OnceValue::oneshot`] channel.
pub struct OnceValueRx<T>(Arc<Mutex<OnceState<T>>>);

impl<T> core::fmt::Debug for OnceValue<T> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("OnceValue").finish_non_exhaustive()
	}
}

/// The value and the waker share one lock, so a [`OnceValue::signal`] racing a
/// poll on another thread either lands before the poll reads the value or
/// after it stores its waker, never between the two.
struct OnceState<T> {
	value: Option<T>,
	waker: Option<Waker>,
	/// The sender is gone, so no value comes that is not here already.
	closed: bool,
}

impl<T> OnceValue<T> {
	/// Creates a one-shot value channel, returning the [`OnceValue`] sender and
	/// [`OnceValueRx`] receiver halves.
	pub fn oneshot() -> (OnceValue<T>, OnceValueRx<T>) {
		let state = Arc::new(Mutex::new(OnceState {
			value: None,
			waker: None,
			closed: false,
		}));
		(OnceValue(state.clone()), OnceValueRx(state))
	}

	/// Publishes the value and wakes the awaiting task.
	pub fn signal(self, value: T) {
		let waker = {
			let mut state = self.0.lock().unwrap();
			state.value = Some(value);
			state.waker.take()
		};
		// wake after releasing the lock: a single-threaded executor (wasm) polls
		// the woken task inline, and that poll re-enters `wait`, which takes it.
		if let Some(waker) = waker {
			waker.wake();
		}
	}
}

impl<T> Drop for OnceValue<T> {
	fn drop(&mut self) {
		// a poisoned lock's receiver panics on its own
		let Ok(mut state) = self.0.lock() else {
			return;
		};
		state.closed = true;
		let waker = state.waker.take();
		drop(state);
		if let Some(waker) = waker {
			waker.wake();
		}
	}
}

impl<T> OnceValueRx<T> {
	/// Resolves with the published value, or `None` once the sender is
	/// dropped without one, ie by a panic in the task holding it.
	pub fn answer(self) -> impl Future<Output = Option<T>> {
		core::future::poll_fn(move |cx| {
			let mut state = self.0.lock().unwrap();
			match state.value.take() {
				Some(value) => Poll::Ready(Some(value)),
				None if state.closed => Poll::Ready(None),
				None => {
					state.waker = Some(cx.waker().clone());
					Poll::Pending
				}
			}
		})
	}

	/// Resolves once [`OnceValue::signal`] has published a value, never where
	/// the sender is dropped without one ([`answer`](Self::answer)).
	pub fn wait(self) -> impl Future<Output = T> {
		core::future::poll_fn(move |cx| {
			let mut state = self.0.lock().unwrap();
			match state.value.take() {
				Some(value) => Poll::Ready(value),
				None => {
					state.waker = Some(cx.waker().clone());
					Poll::Pending
				}
			}
		})
	}
}

/// The sending half of a [`OnceValue::oneshot`] carried by an event, which
/// every observer sees by reference: the one answering it [`claims`] the
/// sender, so the one that triggered the event can tell, once the trigger
/// returns, whether anything will answer at all.
///
/// [`claims`]: Self::claim
pub struct EventReply<T>(Arc<Mutex<Option<OnceValue<T>>>>);

impl<T> EventReply<T> {
	/// A reply to carry in an event, and the receiver awaiting its answer.
	pub fn new() -> (Self, OnceValueRx<T>) {
		let (sender, receiver) = OnceValue::oneshot();
		(Self(Arc::new(Mutex::new(Some(sender)))), receiver)
	}

	/// Take the sender to answer with, `None` once another has taken it.
	pub fn claim(&self) -> Option<OnceValue<T>> {
		self.0.lock().unwrap().take()
	}

	/// Whether an observer has claimed the sender.
	pub fn is_claimed(&self) -> bool { self.0.lock().unwrap().is_none() }
}

impl<T> EventReply<Result<T>> {
	/// Answer that nothing in the runtime could, saying `why`, where nothing
	/// claimed it.
	pub fn refuse_unclaimed(&self, why: &str) {
		if let Some(reply) = self.claim() {
			reply.signal(Err(bevyhow!("{why}")));
		}
	}
}

impl<T> Clone for EventReply<T> {
	fn clone(&self) -> Self { Self(self.0.clone()) }
}

impl<T> core::fmt::Debug for EventReply<T> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("EventReply")
			.field("claimed", &self.is_claimed())
			.finish()
	}
}

#[cfg(all(test, feature = "std", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::Ordering;
	use core::task::Context;
	use core::task::Waker;
	use std::sync::Arc;
	use std::sync::Barrier;
	use std::task::Wake;

	/// Records whether it was woken.
	struct FlagWaker(AtomicBool);

	impl Wake for FlagWaker {
		fn wake(self: Arc<Self>) { self.0.store(true, Ordering::SeqCst); }
	}

	/// A signal racing the receiver's poll from another thread must either be
	/// seen by that poll or wake the waker it stored, never neither.
	#[crate::test]
	fn cross_thread_signal_never_lost() {
		let barrier = Arc::new(Barrier::new(2));
		let (senders, to_signal) = std::sync::mpsc::channel::<OnceValue<()>>();
		// one thread for every round, a race costing less than a thread
		let signaler = {
			let barrier = barrier.clone();
			std::thread::spawn(move || {
				for send in to_signal {
					barrier.wait();
					send.signal(());
					barrier.wait();
				}
			})
		};
		for _ in 0..20_000 {
			let (send, recv) = OnceValue::oneshot();
			senders.send(send).unwrap();
			let flag = Arc::new(FlagWaker(AtomicBool::new(false)));
			let waker = Waker::from(flag.clone());
			let mut fut = core::pin::pin!(recv.wait());
			barrier.wait();
			let ready = fut
				.as_mut()
				.poll(&mut Context::from_waker(&waker))
				.is_ready();
			// signaled
			barrier.wait();
			(ready || flag.0.load(Ordering::SeqCst)).xpect_true();
		}
		drop(senders);
		signaler.join().unwrap();
	}
}
