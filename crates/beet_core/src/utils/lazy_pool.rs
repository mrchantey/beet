use crate::prelude::*;
use async_lock::RwLock;
use bevy::platform::sync::atomic::AtomicU64;
use bevy::platform::sync::atomic::Ordering;

/// A simple pool that lazily initializes values on demand,
/// with support for both verbatim and [`Result`] constructors.
///
/// Uses double-checked locking to avoid TOCTOU races where
/// concurrent callers both miss the read cache and both construct.
pub struct LazyPool<K, V, O> {
	map: RwLock<HashMap<K, Pooled<V>>>,
	/// Moved on by each use, so the longest unused is known.
	uses: AtomicU64,
	constructor: fn(&K) -> BoxedFuture<O>,
}

/// One value of a [`LazyPool`].
struct Pooled<V> {
	value: V,
	/// The pool's count of uses as this was last used.
	used: AtomicU64,
}

impl<K, V, O> LazyPool<K, V, O> {
	/// Creates a new `LazyPool` with the given constructor function.
	pub const fn new(constructor: fn(&K) -> BoxedFuture<O>) -> Self {
		Self {
			map: RwLock::new(HashMap::new()),
			uses: AtomicU64::new(0),
			constructor,
		}
	}

	/// `value`, used now.
	fn pooled(&self, value: V) -> Pooled<V> {
		Pooled {
			value,
			used: AtomicU64::new(self.uses.fetch_add(1, Ordering::Relaxed)),
		}
	}

	/// The value `pooled` holds, used now.
	fn touch(&self, pooled: &Pooled<V>) -> V
	where
		V: Clone,
	{
		pooled.used.store(
			self.uses.fetch_add(1, Ordering::Relaxed),
			Ordering::Relaxed,
		);
		pooled.value.clone()
	}

	/// Whether `key` already has a value, without constructing one: what a
	/// store whose backend has no file to stat asks instead.
	pub async fn contains(&self, key: &K) -> bool
	where
		K: core::hash::Hash + Eq,
	{
		self.map.read().await.contains_key(key)
	}

	/// Evict the value for `key`, so the next [`get`](Self::get) constructs a
	/// fresh one: what a store does before deleting the file its pooled
	/// connection is open on.
	pub async fn remove(&self, key: &K) -> Option<V>
	where
		K: core::hash::Hash + Eq,
	{
		self.map
			.write()
			.await
			.remove(key)
			.map(|pooled| pooled.value)
	}

	/// Pool `value` under `key`, replacing any there: a value constructed
	/// some other way than the pool's constructor, answered by every later
	/// [`get`](Self::get).
	pub async fn insert(&self, key: K, value: V) -> Option<V>
	where
		K: core::hash::Hash + Eq,
	{
		let pooled = self.pooled(value);
		self.map
			.write()
			.await
			.insert(key, pooled)
			.map(|pooled| pooled.value)
	}

	/// Evict the longest unused values satisfying `is_idle` until at most
	/// `most` are left, answering them: what bounds a pool of something the
	/// process has few of, ie open files. More than `most` stay where fewer
	/// are idle.
	pub async fn trim(
		&self,
		most: usize,
		is_idle: impl Fn(&K, &V) -> bool,
	) -> Vec<V>
	where
		K: core::hash::Hash + Eq + Clone,
	{
		if self.map.read().await.len() <= most {
			return Vec::new();
		}
		let mut map = self.map.write().await;
		let mut idle = map
			.iter()
			.filter(|(key, pooled)| is_idle(key, &pooled.value))
			.map(|(key, pooled)| {
				(pooled.used.load(Ordering::Relaxed), key.clone())
			})
			.collect::<Vec<_>>();
		idle.sort_unstable_by_key(|(used, _)| *used);
		idle.truncate(map.len().saturating_sub(most));
		idle.iter()
			.filter_map(|(_, key)| map.remove(key))
			.map(|pooled| pooled.value)
			.collect()
	}

	/// Evict every value whose key satisfies `predicate`, answering them:
	/// what a store does before deleting a directory of files its pooled
	/// connections are open on.
	pub async fn remove_where(&self, predicate: impl Fn(&K) -> bool) -> Vec<V>
	where
		K: core::hash::Hash + Eq + Clone,
	{
		let mut map = self.map.write().await;
		let keys = map
			.keys()
			.filter(|key| predicate(key))
			.cloned()
			.collect::<Vec<_>>();
		keys.iter()
			.filter_map(|key| map.remove(key))
			.map(|pooled| pooled.value)
			.collect()
	}
}

impl<K, V> LazyPool<K, V, V>
where
	K: std::hash::Hash + Eq + Clone,
	V: Clone,
{
	/// Gets the value for the given key, initializing it if it doesn't exist.
	///
	/// Uses double-checked locking: first checks under a read lock, then
	/// re-checks under a write lock before constructing to prevent duplicate
	/// initialization from concurrent callers.
	pub async fn get(&self, key: &K) -> V {
		if let Some(pooled) = self.map.read().await.get(key) {
			return self.touch(pooled);
		}
		let mut map = self.map.write().await;
		if let Some(pooled) = map.get(key) {
			return self.touch(pooled);
		}
		let value = (self.constructor)(key).await;
		map.insert(key.clone(), self.pooled(value.clone()));
		value
	}
}

impl<K, V> LazyPool<K, V, Result<V>>
where
	K: std::hash::Hash + Eq + Clone,
	V: Clone,
{
	/// Gets the value for the given key, initializing it if it doesn't exist.
	///
	/// Uses double-checked locking: first checks under a read lock, then
	/// re-checks under a write lock before constructing to prevent duplicate
	/// initialization from concurrent callers.
	pub async fn try_get(&self, key: &K) -> Result<V> {
		if let Some(pooled) = self.map.read().await.get(key) {
			return self.touch(pooled).xok();
		}
		let mut map = self.map.write().await;
		if let Some(pooled) = map.get(key) {
			return self.touch(pooled).xok();
		}
		let value = (self.constructor)(key).await?;
		map.insert(key.clone(), self.pooled(value.clone()));
		value.xok()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[crate::test]
	async fn works() {
		static POOL: LazyPool<u32, String, String> = LazyPool::new(|key| {
			Box::pin(async move { format!("Value for key {}", key) })
		});
		let value = POOL.get(&42).await;
		assert_eq!(value, "Value for key 42");
	}

	#[crate::test]
	async fn deduplicates() {
		use std::sync::atomic::AtomicU32;
		use std::sync::atomic::Ordering;

		static CALL_COUNT: AtomicU32 = AtomicU32::new(0);
		static POOL: LazyPool<u32, String, String> = LazyPool::new(|key| {
			Box::pin(async move {
				CALL_COUNT.fetch_add(1, Ordering::SeqCst);
				format!("Value for key {}", key)
			})
		});
		// Sequential calls to the same key should only construct once
		POOL.get(&1).await;
		POOL.get(&1).await;
		POOL.get(&1).await;
		CALL_COUNT.load(Ordering::SeqCst).xpect_eq(1);
	}

	#[crate::test]
	async fn remove_evicts() {
		use std::sync::atomic::AtomicU32;
		use std::sync::atomic::Ordering;

		static CALL_COUNT: AtomicU32 = AtomicU32::new(0);
		static POOL: LazyPool<u32, String, String> = LazyPool::new(|key| {
			Box::pin(async move {
				CALL_COUNT.fetch_add(1, Ordering::SeqCst);
				format!("Value for key {}", key)
			})
		});
		POOL.get(&1).await;
		POOL.remove(&1).await.xpect_some();
		POOL.remove(&1).await.xpect_none();
		POOL.get(&1).await;
		CALL_COUNT.load(Ordering::SeqCst).xpect_eq(2);
	}

	/// The longest unused go first, and one in use never does.
	#[crate::test]
	async fn trims_the_longest_unused() {
		static POOL: LazyPool<u32, u32, u32> =
			LazyPool::new(|key| Box::pin(core::future::ready(*key)));
		for key in [1, 2, 3, 4, 1] {
			POOL.get(&key).await;
		}
		POOL.trim(4, |_, _| true).await.xpect_empty();
		POOL.trim(2, |key, _| *key != 2).await.xpect_eq(vec![3, 4]);
		POOL.trim(0, |key, _| *key != 2).await.xpect_eq(vec![1]);
		POOL.contains(&2).await.xpect_true();
	}

	#[crate::test]
	async fn try_get_works() {
		static POOL: LazyPool<u32, String, Result<String>> =
			LazyPool::new(|key| {
				Box::pin(async move { format!("Value for key {}", key).xok() })
			});
		let value = POOL.try_get(&42).await.unwrap();
		assert_eq!(value, "Value for key 42");
	}
}
