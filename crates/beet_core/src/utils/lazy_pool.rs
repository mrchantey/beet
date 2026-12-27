use crate::prelude::*;
use async_lock::OnceCell;
use bevy::platform::sync::atomic::AtomicU64;
use bevy::platform::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;

/// A simple pool that lazily initializes values on demand,
/// with support for both verbatim and [`Result`] constructors.
///
/// Concurrent callers of one key construct its value once, the others waiting
/// for it. A key's constructing holds up no other key: the caller doing it may
/// be polled late, ie a task of a world nobody is updating, or never again.
pub struct LazyPool<K, V, O> {
	/// Never held across an await.
	map: Mutex<HashMap<K, Arc<Pooled<V>>>>,
	/// Moved on by each use, so the longest unused is known.
	uses: AtomicU64,
	constructor: fn(&K) -> BoxedFuture<O>,
}

/// One value of a [`LazyPool`].
struct Pooled<V> {
	/// Empty until its constructor ends, and after one that failed or was
	/// dropped, which the next caller runs again.
	value: OnceCell<V>,
	/// The pool's count of uses as this was last used.
	used: AtomicU64,
}

impl<V> Pooled<V> {
	/// The value, taken from its place where this holds the last of it.
	fn into_value(self: Arc<Self>) -> Option<V>
	where
		V: Clone,
	{
		match Arc::try_unwrap(self) {
			Ok(pooled) => pooled.value.into_inner(),
			Err(pooled) => pooled.value.get().cloned(),
		}
	}
}

impl<K, V, O> LazyPool<K, V, O> {
	/// Creates a new `LazyPool` with the given constructor function.
	pub const fn new(constructor: fn(&K) -> BoxedFuture<O>) -> Self {
		Self {
			map: Mutex::new(HashMap::new()),
			uses: AtomicU64::new(0),
			constructor,
		}
	}

	/// The values, none left half changed by a panic.
	fn map(&self) -> MutexGuard<'_, HashMap<K, Arc<Pooled<V>>>> {
		self.map.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// The next count of uses.
	fn next_use(&self) -> u64 { self.uses.fetch_add(1, Ordering::Relaxed) }

	/// The place of `key`, used now and made empty where there is none.
	fn place(&self, key: &K) -> Arc<Pooled<V>>
	where
		K: core::hash::Hash + Eq + Clone,
	{
		let mut map = self.map();
		if let Some(pooled) = map.get(key) {
			pooled.used.store(self.next_use(), Ordering::Relaxed);
			return pooled.clone();
		}
		let pooled = Arc::new(Pooled {
			value: OnceCell::new(),
			used: AtomicU64::new(self.next_use()),
		});
		map.insert(key.clone(), pooled.clone());
		pooled
	}

	/// Whether `key` already has a value, without constructing one: what a
	/// store whose backend has no file to stat asks instead.
	pub fn contains(&self, key: &K) -> bool
	where
		K: core::hash::Hash + Eq,
	{
		self.map()
			.get(key)
			.is_some_and(|pooled| pooled.value.is_initialized())
	}

	/// Evict the value for `key`, so the next [`get`](Self::get) constructs a
	/// fresh one: what a store does before deleting the file its pooled
	/// connection is open on.
	pub fn remove(&self, key: &K) -> Option<V>
	where
		K: core::hash::Hash + Eq,
		V: Clone,
	{
		let pooled = self.map().remove(key);
		pooled.and_then(Pooled::into_value)
	}

	/// Pool `value` under `key`, replacing any there: a value constructed
	/// some other way than the pool's constructor, answered by every later
	/// [`get`](Self::get).
	pub fn insert(&self, key: K, value: V) -> Option<V>
	where
		K: core::hash::Hash + Eq,
		V: Clone,
	{
		let pooled = Arc::new(Pooled {
			value: value.into(),
			used: AtomicU64::new(self.next_use()),
		});
		let replaced = self.map().insert(key, pooled);
		replaced.and_then(Pooled::into_value)
	}

	/// Evict the longest unused values satisfying `is_idle` until at most
	/// `most` are left, answering them: what bounds a pool of something the
	/// process has few of, ie open files. More than `most` stay where fewer
	/// are idle.
	pub fn trim(&self, most: usize, is_idle: impl Fn(&K, &V) -> bool) -> Vec<V>
	where
		K: core::hash::Hash + Eq + Clone,
		V: Clone,
	{
		let mut map = self.map();
		if map.len() <= most {
			return Vec::new();
		}
		let mut idle = map
			.iter()
			.filter(|(key, pooled)| {
				pooled.value.get().is_some_and(|value| is_idle(key, value))
			})
			.map(|(key, pooled)| {
				(pooled.used.load(Ordering::Relaxed), key.clone())
			})
			.collect::<Vec<_>>();
		idle.sort_unstable_by_key(|(used, _)| *used);
		idle.truncate(map.len().saturating_sub(most));
		idle.iter()
			.filter_map(|(_, key)| map.remove(key))
			.filter_map(Pooled::into_value)
			.collect()
	}

	/// Evict every value whose key satisfies `predicate`, answering them:
	/// what a store does before deleting a directory of files its pooled
	/// connections are open on.
	pub fn remove_where(&self, predicate: impl Fn(&K) -> bool) -> Vec<V>
	where
		K: core::hash::Hash + Eq + Clone,
		V: Clone,
	{
		let mut map = self.map();
		let keys = map
			.keys()
			.filter(|key| predicate(key))
			.cloned()
			.collect::<Vec<_>>();
		keys.iter()
			.filter_map(|key| map.remove(key))
			.filter_map(Pooled::into_value)
			.collect()
	}
}

impl<K, V> LazyPool<K, V, V>
where
	K: std::hash::Hash + Eq + Clone,
	V: Clone,
{
	/// Gets the value for the given key, initializing it if it doesn't exist.
	pub async fn get(&self, key: &K) -> V {
		self.place(key)
			.value
			.get_or_init(|| (self.constructor)(key))
			.await
			.clone()
	}
}

impl<K, V> LazyPool<K, V, Result<V>>
where
	K: std::hash::Hash + Eq + Clone,
	V: Clone,
{
	/// Gets the value for the given key, initializing it if it doesn't exist.
	pub async fn try_get(&self, key: &K) -> Result<V> {
		self.place(key)
			.value
			.get_or_try_init(|| (self.constructor)(key))
			.await?
			.clone()
			.xok()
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
		POOL.remove(&1).xpect_some();
		POOL.remove(&1).xpect_none();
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
		POOL.trim(4, |_, _| true).xpect_empty();
		POOL.trim(2, |key, _| *key != 2).xpect_eq(vec![3, 4]);
		POOL.trim(0, |key, _| *key != 2).xpect_eq(vec![1]);
		POOL.contains(&2).xpect_true();
	}

	/// One whose constructing is never polled again holds up its own key alone.
	#[crate::test]
	async fn one_parked_holds_up_no_other() {
		static POOL: LazyPool<u32, u32, u32> = LazyPool::new(|key| {
			let key = *key;
			Box::pin(async move {
				match key {
					0 => core::future::pending().await,
					key => key,
				}
			})
		});
		let mut parked = core::pin::pin!(POOL.get(&0));
		futures_lite::future::poll_once(&mut parked)
			.await
			.xpect_none();
		async_ext::timeout(Duration::from_secs(5), POOL.get(&1))
			.await
			.unwrap()
			.xpect_eq(1);
		POOL.contains(&0).xpect_false();
	}

	/// A constructor that failed is run again by the next caller.
	#[crate::test]
	async fn a_failure_is_not_pooled() {
		use std::sync::atomic::AtomicU32;

		static CALL_COUNT: AtomicU32 = AtomicU32::new(0);
		static POOL: LazyPool<u32, u32, Result<u32>> = LazyPool::new(|key| {
			let key = *key;
			Box::pin(async move {
				match CALL_COUNT.fetch_add(1, Ordering::SeqCst) {
					0 => bevybail!("not yet"),
					_ => Ok(key),
				}
			})
		});
		POOL.try_get(&1).await.unwrap_err();
		POOL.contains(&1).xpect_false();
		POOL.try_get(&1).await.unwrap().xpect_eq(1);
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
