use crate::prelude::*;
use alloc::sync::Arc;
use core::hash::Hash;
use std::sync::Mutex;
use std::sync::MutexGuard;

/// Keys each held by one task at a time, ie the partitions being woken.
///
/// ```
/// # use beet_core::prelude::*;
/// let keys = ExclusiveKeys::default();
/// let ada = keys.hold("ada");
/// ada.is_some().xpect_true();
/// keys.hold("ada").is_none().xpect_true();
/// drop(ada);
/// keys.hold("ada").is_some().xpect_true();
/// ```
#[derive(Debug, Clone)]
pub struct ExclusiveKeys<K>(Arc<Mutex<HashSet<K>>>);

impl<K> Default for ExclusiveKeys<K> {
	fn default() -> Self { Self(default()) }
}

impl<K: Clone + Eq + Hash> ExclusiveKeys<K> {
	/// Hold `key` until what this answers is dropped, `None` where another
	/// does.
	pub fn hold(&self, key: K) -> Option<ExclusiveKey<K>> {
		self.lock().insert(key.clone()).then(|| ExclusiveKey {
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

/// One of [`ExclusiveKeys`], let go of as this is dropped.
#[derive(Debug)]
pub struct ExclusiveKey<K: Clone + Eq + Hash> {
	keys: ExclusiveKeys<K>,
	key: K,
}

impl<K: Clone + Eq + Hash> Drop for ExclusiveKey<K> {
	fn drop(&mut self) { self.keys.lock().remove(&self.key); }
}
