use crate::prelude::*;
use alloc::sync::Arc;
use alloc::vec::Vec;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::MutexGuard;
use bevy::platform::sync::PoisonError;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;
use core::task::Waker;

/// A lock for each key, the tasks wanting one key taking turns while another's
/// go on, ie one reader fetching a file as the rest wait for what it finds. A
/// key nobody holds or waits for keeps nothing.
///
/// A key is its text, ie a [`Cid`]'s or a path's, so a board compiles this once
/// whatever it locks by. Where a second holder should be refused rather than
/// wait, see `ExclusiveKeys`.
///
/// ```
/// # use beet_core::prelude::*;
/// # async_ext::block_on(async {
/// let locks = KeyedLocks::default();
/// let ada = locks.lock("ada").await;
/// // another key is another lock
/// locks.lock("bob").await;
/// drop(ada);
/// locks.lock("ada").await;
/// # });
/// ```
#[derive(Debug, Default, Clone)]
pub struct KeyedLocks(Arc<Mutex<Vec<Place>>>);

/// One task's place in the line of a [`KeyedLocks`], every key's in the one
/// line in the order they came: the first of its key holds it.
#[derive(Debug)]
struct Place {
	key: SmolStr,
	/// This place's own, counting up the line.
	id: u64,
	/// Woken as the place comes to hold its key.
	waker: Option<Waker>,
}

impl KeyedLocks {
	/// Hold `key` until what this answers is dropped, waiting for whoever
	/// holds it, first come first served from this call on.
	pub fn lock(&self, key: &str) -> KeyedLockWait {
		let mut line = self.locks();
		let id = line.last().map_or(0, |last| last.id + 1);
		line.push(Place {
			key: key.into(),
			id,
			waker: None,
		});
		drop(line);
		KeyedLockWait(Some(KeyedLock {
			locks: self.clone(),
			id,
		}))
	}

	fn locks(&self) -> MutexGuard<'_, Vec<Place>> {
		self.0.lock().unwrap_or_else(PoisonError::into_inner)
	}
}

/// A key of a [`KeyedLocks`] waited for, its place in the line given up if
/// this is dropped.
#[derive(Debug)]
#[must_use = "a key is held once this is awaited"]
pub struct KeyedLockWait(Option<KeyedLock>);

impl Future for KeyedLockWait {
	type Output = KeyedLock;

	fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<KeyedLock> {
		match self.0.take_if(|lock| lock.is_held(cx.waker())) {
			Some(lock) => Poll::Ready(lock),
			None => Poll::Pending,
		}
	}
}

/// One of [`KeyedLocks`], let go of as this is dropped.
#[derive(Debug)]
pub struct KeyedLock {
	locks: KeyedLocks,
	/// Its place's.
	id: u64,
}

impl KeyedLock {
	/// Whether this is the first of its key, `waker` woken once it is.
	fn is_held(&self, waker: &Waker) -> bool {
		let mut line = self.locks.locks();
		let Some(index) = line.iter().position(|place| place.id == self.id)
		else {
			return false;
		};
		let (earlier, own) = line.split_at_mut(index);
		let own = &mut own[0];
		let held = !earlier.iter().any(|place| place.key == own.key);
		own.waker = (!held).then(|| waker.clone());
		held
	}
}

impl Drop for KeyedLock {
	fn drop(&mut self) {
		let mut line = self.locks.locks();
		let Some(index) = line.iter().position(|place| place.id == self.id)
		else {
			return;
		};
		let left = line.remove(index);
		let next = line
			.iter_mut()
			.find(|place| place.key == left.key)
			.and_then(|place| place.waker.take());
		drop(line);
		// woken once the line is let go, since it may run at once
		if let Some(next) = next {
			next.wake();
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use alloc::task::Wake;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::Ordering;

	/// A key is one task's at a time, handed on as its holder drops, and a
	/// key nobody wants any more is forgotten, one whose waiter gave up too.
	#[crate::test]
	async fn takes_turns_and_forgets() {
		let locks = KeyedLocks::default();
		let held = locks.lock("ada").await;
		let mut waiting = Box::pin(locks.lock("ada"));
		let mut leaving = Box::pin(locks.lock("ada"));
		for waiter in [&mut waiting, &mut leaving] {
			futures_lite::future::poll_once(waiter)
				.await
				.is_none()
				.xpect_true();
		}
		drop(locks.lock("bob").await);
		drop(held);
		let held = waiting.await;
		drop(held);
		locks.locks().len().xpect_eq(1);
		drop(leaving);
		locks.locks().len().xpect_eq(0);
	}

	/// One waiter, and whether it was woken since it was last polled.
	struct Waiter {
		wait: KeyedLockWait,
		woken: Arc<Woken>,
	}

	#[derive(Default)]
	struct Woken(AtomicBool);

	impl Wake for Woken {
		fn wake(self: Arc<Self>) { self.0.store(true, Ordering::Relaxed); }
	}

	impl Waiter {
		fn new(locks: &KeyedLocks, key: &str) -> Self {
			Self {
				wait: locks.lock(key),
				woken: default(),
			}
		}

		fn poll(&mut self) -> Option<KeyedLock> {
			let waker = Waker::from(self.woken.clone());
			match Pin::new(&mut self.wait)
				.poll(&mut Context::from_waker(&waker))
			{
				Poll::Ready(held) => Some(held),
				Poll::Pending => None,
			}
		}

		fn take_woken(&self) -> bool {
			self.woken.0.swap(false, Ordering::Relaxed)
		}
	}

	/// A key goes to its waiters in the order they asked, each woken as its
	/// turn comes and no sooner, and one leaving once woken wakes the next.
	#[crate::test]
	fn hands_on_in_turn() {
		let locks = KeyedLocks::default();
		let mut waiters =
			["ada", "ada", "bob", "ada"].map(|key| Waiter::new(&locks, key));
		let [first, leaving, other, last] = &mut waiters;
		// polled out of turn, which gains nothing
		last.poll().is_none().xpect_true();
		leaving.poll().is_none().xpect_true();
		let held = first.poll().unwrap();
		other.poll().is_some().xpect_true();
		[leaving.take_woken(), last.take_woken()].xpect_eq([false, false]);
		drop(held);
		[leaving.take_woken(), last.take_woken()].xpect_eq([true, false]);
		last.poll().is_none().xpect_true();
		leaving.wait = locks.lock("cat");
		last.take_woken().xpect_true();
		last.poll().is_some().xpect_true();
	}
}
