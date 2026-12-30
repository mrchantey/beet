use crate::prelude::*;
use alloc::sync::Arc;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::MutexGuard;
use bevy::platform::sync::PoisonError;
use core::hash::Hash;

/// A lock for each key, the tasks wanting one key taking turns while another's
/// go on, ie one reader fetching a file as the rest wait for what it finds. A
/// key nobody holds or waits for keeps nothing.
///
/// Where a second holder should be refused rather than wait, see
/// `ExclusiveKeys`.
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
#[derive(Debug, Clone)]
pub struct KeyedLocks<K>(Arc<Mutex<HashMap<K, Arc<async_lock::Mutex<()>>>>>);

impl<K> Default for KeyedLocks<K> {
	fn default() -> Self { Self(default()) }
}

impl<K: Clone + Eq + Hash> KeyedLocks<K> {
	/// Hold `key` until what this answers is dropped, waiting for whoever
	/// holds it, first come first served.
	pub async fn lock(&self, key: K) -> KeyedLock<K> {
		let lock = self.locks().entry(key.clone()).or_default().clone();
		// made before the wait, so a waiter dropped midway lets go too
		let mut held = KeyedLock {
			locks: self.clone(),
			key,
			guard: None,
			lock,
		};
		held.guard = Some(held.lock.lock_arc().await);
		held
	}

	fn locks(&self) -> MutexGuard<'_, HashMap<K, Arc<async_lock::Mutex<()>>>> {
		self.0.lock().unwrap_or_else(PoisonError::into_inner)
	}
}

/// One of [`KeyedLocks`], let go of as this is dropped.
#[derive(Debug)]
pub struct KeyedLock<K: Clone + Eq + Hash> {
	locks: KeyedLocks<K>,
	key: K,
	/// The hold, `None` while it is waited for.
	guard: Option<async_lock::MutexGuardArc<()>>,
	lock: Arc<async_lock::Mutex<()>>,
}

impl<K: Clone + Eq + Hash> Drop for KeyedLock<K> {
	fn drop(&mut self) {
		self.guard.take();
		let mut locks = self.locks.locks();
		// the map's and this one's alone: nobody else holds or waits
		if Arc::strong_count(&self.lock) == 2 {
			locks.remove(&self.key);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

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
}
