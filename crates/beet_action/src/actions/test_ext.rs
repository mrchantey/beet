//! Shared fixtures for the tests of stopping work.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use core::task::Poll;
use core::task::Waker;

/// How long a wait on the world lasts before giving up, within a test's own
/// timeout so a broken one says what it waited for. A time and no count of
/// ticks, since work on a worker thread waits its turn on a busy machine
/// however fast this thread ticks.
pub(crate) const MAX_WAIT: Duration = Duration::from_secs(4);

/// Work held until the test opens it, so a stopped call is one that never
/// lands with no timer for it to race: a test stops the work, then
/// [`release`](Self::release)s the gate, and only work still running passes.
#[derive(Debug, Default, Clone)]
pub(crate) struct Gate(Arc<GateState>);

#[derive(Debug, Default)]
struct GateState {
	open: AtomicBool,
	/// The work waiting at the gate, counted while its wait lives.
	parked: AtomicUsize,
	wakers: Mutex<Vec<Waker>>,
}

impl Gate {
	/// An async action that passes the gate, then sets `store` and passes.
	pub(crate) fn action(&self, store: Store<bool>) -> Action<(), Outcome> {
		let gate = self.clone();
		Action::new_async(move |_: ActionContext| async move {
			gate.pass().await;
			store.set(true);
			Outcome::PASS.xok::<BevyError>()
		})
	}

	/// An async action resolving to `outcome` once `count` are parked at the
	/// gate, so what it decides finds that work held rather than on its way.
	pub(crate) fn once_parked(
		&self,
		count: usize,
		outcome: Outcome,
	) -> Action<(), Outcome> {
		let gate = self.clone();
		Action::new_async(move |_: ActionContext| {
			let gate = gate.clone();
			let outcome = outcome.clone();
			async move {
				gate.await_parked(count).await;
				outcome.xok::<BevyError>()
			}
		})
	}

	/// Resolves once the gate is open, counted as parked while it waits.
	pub(crate) async fn pass(&self) {
		let _parked = Parked::new(&self.0);
		core::future::poll_fn(|cx| {
			// the waker lands before the flag is read, so an open between the
			// two still wakes this wait
			let mut wakers = self.0.wakers.lock().unwrap();
			if !wakers.iter().any(|waker| waker.will_wake(cx.waker())) {
				wakers.push(cx.waker().clone());
			}
			drop(wakers);
			match self.0.open.load(Ordering::SeqCst) {
				true => Poll::Ready(()),
				false => Poll::Pending,
			}
		})
		.await;
	}

	/// Resolves once exactly `count` are parked at the gate.
	pub(crate) async fn await_parked(&self, count: usize) {
		let started = Instant::now();
		while started.elapsed() < MAX_WAIT {
			if self.0.parked.load(Ordering::SeqCst) == count {
				return;
			}
			async_ext::yield_now().await;
		}
		panic!(
			"{} parked at the gate, never {count}",
			self.0.parked.load(Ordering::SeqCst)
		);
	}

	/// Drive `world` until only the `survivors` of a stop are parked, then
	/// open the gate and drive until they have passed it. The work to stop is
	/// parked before its stop ([`await_parked`](Self::await_parked)): one a
	/// worker is still polling towards the gate is not counted here, and would
	/// pass once it opens.
	pub(crate) async fn release(&self, world: &mut World, survivors: usize) {
		let gate = self.clone();
		world
			.run_async_then(move |_| async move {
				gate.await_parked(survivors).await;
				gate.0.open.store(true, Ordering::SeqCst);
				for waker in gate.0.wakers.lock().unwrap().drain(..) {
					waker.wake();
				}
				gate.await_parked(0).await;
			})
			.await;
	}
}

/// One wait at a [`Gate`], counted until it passes or is dropped.
struct Parked(Arc<GateState>);

impl Parked {
	fn new(state: &Arc<GateState>) -> Self {
		state.parked.fetch_add(1, Ordering::SeqCst);
		Self(state.clone())
	}
}

impl Drop for Parked {
	fn drop(&mut self) { self.0.parked.fetch_sub(1, Ordering::SeqCst); }
}

/// Drive `world` until `cond` holds, returning whether it did.
pub(crate) async fn drive_until(
	world: &mut World,
	cond: impl 'static + Send + Sync + Clone + Fn(&mut World) -> bool,
) -> bool {
	world
		.run_async_then(move |world| async move {
			let started = Instant::now();
			while started.elapsed() < MAX_WAIT {
				if world.with(cond.clone()).await {
					return true;
				}
				async_ext::yield_now().await;
			}
			false
		})
		.await
}
