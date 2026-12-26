use crate::prelude::*;
use alloc::sync::Arc;
use core::hash::Hash;
use std::sync::Mutex;
use std::sync::MutexGuard;

/// Keys each held by one task at a time, ie the partitions being woken.
///
/// ```
/// # use beet_core::prelude::*;
/// let keys = HeldKeys::default();
/// let ada = keys.hold("ada");
/// ada.is_some().xpect_true();
/// keys.hold("ada").is_none().xpect_true();
/// drop(ada);
/// keys.hold("ada").is_some().xpect_true();
/// ```
#[derive(Debug, Clone)]
pub struct HeldKeys<K>(Arc<Mutex<HashSet<K>>>);

impl<K> Default for HeldKeys<K> {
	fn default() -> Self { Self(default()) }
}

impl<K: Clone + Eq + Hash> HeldKeys<K> {
	/// Hold `key` until what this answers is dropped, `None` where another
	/// does.
	pub fn hold(&self, key: K) -> Option<HeldKey<K>> {
		self.lock().insert(key.clone()).then(|| HeldKey {
			keys: self.clone(),
			key,
		})
	}

	/// Every key held now.
	pub fn held(&self) -> HashSet<K> { self.lock().clone() }

	fn lock(&self) -> MutexGuard<'_, HashSet<K>> {
		self.0.lock().unwrap_or_else(|err| err.into_inner())
	}
}

/// One of [`HeldKeys`], let go of as this is dropped.
#[derive(Debug)]
pub struct HeldKey<K: Clone + Eq + Hash> {
	keys: HeldKeys<K>,
	key: K,
}

impl<K: Clone + Eq + Hash> Drop for HeldKey<K> {
	fn drop(&mut self) { self.keys.lock().remove(&self.key); }
}
