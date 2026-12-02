//! [`PackageKvStore`]: small namespaced, type-tagged values in a table store.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// A typed key-value view over one table of a [`TableStore`], `package_kv`:
/// each entry a row keyed by its [`Nsid`], ie `org.beet.home#visitCount`,
/// holding the full [`TypeName`] of the value written and the value itself
/// as a [`Value`]. A thin view rather than a backend, so every table store is
/// one, and a package's own is resolved by [`resolve`](Self::resolve).
///
/// The type tag is an identity guard: a typed read refuses an entry written
/// as another type, however alike their serialized shapes, so two numeric
/// types or two equally shaped structs never stand in for each other. It is
/// not a schema, a version or a security boundary. [`get_entry`](Self::get_entry)
/// reads an entry raw, and decoding it as another type is the caller's
/// explicit choice.
///
/// Every write takes a [`Precondition`], and [`update`](Self::update) and
/// [`increment`](Self::increment) are read-modify-writes swapping on the
/// row's cid, retried on a definite conflict ([`ConflictRetry`]), so two
/// writers never lose each other's change.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async fn run() -> Result<()> {
/// let kv = PackageKvStore::new(TableStore::new(InMemoryTableStore::new()));
/// let key = Nsid::parse("org.beet.home#visitCount")?;
/// kv.increment(&key, 1).await?.xpect_eq(1);
/// kv.get::<u64>(&key).await?.xpect_eq(Some(1));
/// // a value written as one type is never read as another
/// kv.get::<u32>(&key).await.unwrap_err();
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, SetWith)]
pub struct PackageKvStore {
	/// The tables the entries live in.
	#[set_with(skip)]
	store: TableStore,
	/// How [`update`](Self::update) and [`increment`](Self::increment)
	/// retry a conflict.
	retry: ConflictRetry,
}

impl PackageKvStore {
	/// The table every entry is a row of.
	pub const TABLE: &str = "package_kv";

	/// The entries in `store`.
	pub fn new(store: TableStore) -> Self {
		Self {
			store,
			retry: default(),
		}
	}

	/// The entries of the package `entity` belongs to, in the tables it
	/// designates, see [`PackageTableStore::resolve`].
	///
	/// ## Errors
	/// Errors as [`PackageTableStore::resolve`] refuses.
	pub async fn resolve(entity: &AsyncEntity) -> Result<Self> {
		PackageTableStore::resolve(entity)
			.await?
			.xmap(Self::new)
			.xok()
	}

	/// The tables the entries live in.
	pub fn store(&self) -> &TableStore { &self.store }

	/// The table as a provider sees it.
	pub fn spec() -> TableSpec { TableSpec::new(Self::TABLE) }

	/// The value at `key`, `None` where there is none.
	///
	/// ## Errors
	/// Errors when the entry was written as another type than `T`, or does
	/// not read as one.
	pub async fn get<T: DeserializeOwned>(
		&self,
		key: &Nsid,
	) -> Result<Option<T>> {
		self.get_with_cid(key).await?.map(|(value, _)| value).xok()
	}

	/// The value at `key` with its cid, what a conditional write swaps on.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) does.
	pub async fn get_with_cid<T: DeserializeOwned>(
		&self,
		key: &Nsid,
	) -> Result<Option<(T, Cid)>> {
		match self.get_entry(key).await? {
			Some(entry) => {
				let cid = entry.cid.clone();
				Some((entry.decode()?, cid))
			}
			None => None,
		}
		.xok()
	}

	/// The entry at `key` as stored, its type tag, value and cid.
	///
	/// ## Errors
	/// Errors when the row is not an entry, ie lacks its type tag.
	pub async fn get_entry(&self, key: &Nsid) -> Result<Option<KvEntry>> {
		self.store
			.get(Self::spec(), key.as_str())
			.await?
			.map(|row| KvEntry::from_stored(key, row))
			.transpose()
	}

	/// Write `value` at `key` whatever is there, its type included.
	pub async fn put<T: Serialize>(
		&self,
		key: &Nsid,
		value: &T,
	) -> Result<Cid> {
		self.put_if(key, value, Precondition::Any).await
	}

	/// Write `value` at `key` when `precondition` holds, answering its cid.
	///
	/// ## Errors
	/// Errors with [`TableError::Conflict`] when it does not.
	pub async fn put_if<T: Serialize>(
		&self,
		key: &Nsid,
		value: &T,
		precondition: Precondition,
	) -> Result<Cid> {
		let row = KvEntry::stored(key, value)?;
		let cid = row.cid().clone();
		self.store.put(Self::spec(), row, precondition).await?;
		cid.xok()
	}

	/// Remove the entry at `key`, if any.
	pub async fn remove(&self, key: &Nsid) -> Result {
		self.remove_if(key, Precondition::Any).await
	}

	/// Remove the entry at `key` when `precondition` holds.
	pub async fn remove_if(
		&self,
		key: &Nsid,
		precondition: Precondition,
	) -> Result {
		self.store
			.remove(Self::spec(), key.as_str(), precondition)
			.await
	}

	/// The write putting `value` at `key` under `precondition`, for a
	/// [`TableStore::apply`] composing it with other rows of the partition.
	pub fn put_write<T: Serialize>(
		key: &Nsid,
		value: &T,
		precondition: Precondition,
	) -> Result<TableWrite> {
		TableWrite::Put {
			table: Self::spec(),
			row: KvEntry::stored(key, value)?,
			precondition,
		}
		.xok()
	}

	/// The write removing `key` under `precondition`, for a
	/// [`TableStore::apply`].
	pub fn remove_write(key: &Nsid, precondition: Precondition) -> TableWrite {
		TableWrite::Remove {
			table: Self::spec(),
			key: key.as_str().into(),
			precondition,
		}
	}

	/// Replace the value at `key` with what `func` makes of it, `None` where
	/// there is none, swapping on the cid it read, answering the value
	/// committed and its cid.
	///
	/// `func` reruns on every conflicting attempt, so it must be free of
	/// side effects; an error from it aborts the update, nothing written.
	///
	/// ## Errors
	/// Errors when the entry is of another type, `func` errors, the store
	/// fails, or every attempt conflicts.
	pub async fn update<T: Serialize + DeserializeOwned>(
		&self,
		key: &Nsid,
		mut func: impl FnMut(Option<T>) -> Result<T>,
	) -> Result<KvCommit<T>> {
		self.retry
			.run(async || {
				let (current, precondition) =
					match self.get_with_cid::<T>(key).await? {
						Some((value, cid)) => {
							(Some(value), Precondition::Matches(cid))
						}
						None => (None, Precondition::Absent),
					};
				let value = func(current)?;
				let cid = self.put_if(key, &value, precondition).await?;
				KvCommit { value, cid }.xok()
			})
			.await
	}

	/// Add `by` to the `u64` counter at `key`, a missing one starting at
	/// zero, answering the committed total.
	///
	/// ## Errors
	/// Errors when the entry is not a `u64`, the total would overflow, or as
	/// [`update`](Self::update) does, nothing written.
	pub async fn increment(&self, key: &Nsid, by: u64) -> Result<u64> {
		self.update::<u64>(key, |count| {
			let count = count.unwrap_or_default();
			count.checked_add(by).ok_or_else(|| {
				bevyhow!("kv `{key}`: {count} + {by} overflows a u64")
			})
		})
		.await?
		.value
		.xok()
	}
}

/// One entry of a [`PackageKvStore`] as stored: its key, the [`TypeName`] it
/// was written as and its value, with the row's cid.
#[derive(Debug, Clone, PartialEq, Get)]
pub struct KvEntry {
	/// The entry's key, the row's primary key.
	key: Nsid,
	/// The full type name the value was written as.
	r#type: TypeName,
	/// The value as written.
	value: Value,
	/// The row's cid, what a conditional write swaps on.
	cid: Cid,
}

impl KvEntry {
	/// The row field holding the type tag.
	const TYPE: &str = "type";
	/// The row field holding the value.
	const VALUE: &str = "value";

	/// The type tag of a `T`, the logical payload type: a reference a
	/// borrowing call wrote through is not part of it.
	pub fn type_of<T: ?Sized>() -> TypeName {
		let name = TypeName::of::<T>();
		let mut logical = name.as_str();
		while let Some(rest) = logical
			.strip_prefix("&mut ")
			.or_else(|| logical.strip_prefix('&'))
		{
			logical = rest;
		}
		TypeName::new(logical)
	}

	/// The value as a `T`, refused when it was written as another type.
	///
	/// ## Errors
	/// Errors naming the key and both types on a mismatch, or when the value
	/// does not read as a `T`.
	pub fn decode<T: DeserializeOwned>(self) -> Result<T> {
		let expected = Self::type_of::<T>();
		if self.r#type != expected {
			bevybail!(
				"kv `{}` holds a `{}`, not the `{expected}` asked for",
				self.key,
				self.r#type
			);
		}
		self.value.into_serde().map_err(|err| {
			bevyhow!("kv `{}` does not read as a `{expected}`: {err}", self.key)
		})
	}

	/// The value whatever its type, for an explicit decode as another.
	pub fn into_value(self) -> Value { self.value }

	/// The row `value` is at `key`, tagged with its type.
	fn stored<T: Serialize>(key: &Nsid, value: &T) -> Result<StoredRow> {
		StoredRow::new(
			key.as_str(),
			Row::new(Map::new([
				(Self::TYPE, Value::str(Self::type_of::<T>().as_str())),
				(Self::VALUE, Value::from_serde(value)?),
			])),
		)
	}

	/// The entry a stored row at `key` is.
	fn from_stored(key: &Nsid, row: StoredRow) -> Result<Self> {
		let (_, cid, row) = row.into_parts();
		let mut map = row.into_map();
		let r#type = match map.remove(Self::TYPE) {
			Some(Value::Str(name)) => TypeName::new(name),
			Some(other) => bevybail!(
				"kv `{key}` is malformed: its `{}` is a {}, not a type name",
				Self::TYPE,
				other.kind()
			),
			None => bevybail!(
				"kv `{key}` is malformed: it carries no `{}`",
				Self::TYPE
			),
		};
		let Some(value) = map.remove(Self::VALUE) else {
			bevybail!(
				"kv `{key}` is malformed: it carries no `{}`",
				Self::VALUE
			);
		};
		Self {
			key: key.clone(),
			r#type,
			value,
			cid,
		}
		.xok()
	}
}

/// What a [`PackageKvStore::update`] committed: the value written and its
/// cid, for a later write's [`Precondition::Matches`].
#[derive(Debug, Clone, PartialEq, Get)]
pub struct KvCommit<T> {
	/// The value written.
	value: T,
	/// The row's cid.
	cid: Cid,
}

impl<T> KvCommit<T> {
	/// The value written.
	pub fn into_value(self) -> T { self.value }
}

#[cfg(test)]
mod test {
	use super::*;
	use alloc::sync::Arc;
	use core::sync::atomic::AtomicUsize;
	use core::sync::atomic::Ordering;

	fn visits() -> Nsid { Nsid::parse("org.beet.home#visitCount").unwrap() }

	/// `writers` handles each incrementing `visits` `each` times at once,
	/// answering every committed total, sorted.
	async fn increment_all(
		handles: Vec<PackageKvStore>,
		each: usize,
	) -> Vec<u64> {
		let mut totals = handles
			.into_iter()
			.map(|kv| async move {
				let mut totals = Vec::new();
				for _ in 0..each {
					totals.push(kv.increment(&visits(), 1).await?);
				}
				Ok::<_, BevyError>(totals)
			})
			.xmap(async_ext::try_join_all)
			.await
			.unwrap()
			.into_iter()
			.flatten()
			.collect::<Vec<_>>();
		totals.sort();
		totals
	}

	/// Handles built apart over one blob store share its rows through its
	/// conditional writes, never a lock in this process: concurrent
	/// increments, the first of which creates the counter, lose nothing and
	/// each commit a distinct total.
	#[beet_core::test]
	async fn json_handles_share_increments() {
		let blobs = BlobStore::temp();
		let handles = (0..4)
			.map(|_| {
				PackageKvStore::new(
					JsonTableStore::over(blobs.clone()).unwrap(),
				)
			})
			.collect::<Vec<_>>();
		let reader = handles[0].clone();
		increment_all(handles, 5)
			.await
			.xpect_eq((1..=20).collect::<Vec<u64>>());
		reader
			.get::<u64>(&visits())
			.await
			.unwrap()
			.xpect_eq(Some(20));
	}

	/// Handles on one SQLite file, each its own connection.
	#[cfg(all(feature = "sqlite", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn sqlite_handles_share_increments() {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.join("kv.db");
		let handles = (0..4)
			.map(|_| {
				PackageKvStore::new(TableStore::new(SqliteStore::new(
					path.clone(),
				)))
			})
			.collect::<Vec<_>>();
		let reader = handles[0].clone();
		increment_all(handles, 5)
			.await
			.xpect_eq((1..=20).collect::<Vec<u64>>());
		reader
			.get::<u64>(&visits())
			.await
			.unwrap()
			.xpect_eq(Some(20));
	}

	/// An increment past `u64::MAX` fails, the counter as it was.
	#[beet_core::test]
	async fn overflow_changes_nothing() {
		let kv =
			PackageKvStore::new(TableStore::new(InMemoryTableStore::new()));
		kv.put(&visits(), &(u64::MAX - 1)).await.unwrap();
		kv.increment(&visits(), 1).await.unwrap().xpect_eq(u64::MAX);
		kv.increment(&visits(), 1)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("overflows");
		kv.get_with_cid::<u64>(&visits())
			.await
			.unwrap()
			.unwrap()
			.0
			.xpect_eq(u64::MAX);
	}

	/// An update whose function fails writes nothing.
	#[beet_core::test]
	async fn failed_update_writes_nothing() {
		let kv =
			PackageKvStore::new(TableStore::new(InMemoryTableStore::new()));
		kv.update::<u64>(&visits(), |_| bevybail!("refused"))
			.await
			.unwrap_err();
		kv.get_entry(&visits()).await.unwrap().xpect_none();
		let commit = kv
			.update::<u64>(&visits(), |count| Ok(count.unwrap_or(41) + 1))
			.await
			.unwrap();
		(*commit.value()).xpect_eq(42);
		kv.get_entry(&visits())
			.await
			.unwrap()
			.unwrap()
			.cid()
			.clone()
			.xpect_eq(commit.cid().clone());
	}

	/// Every attempt conflicting is an error naming the attempts, after
	/// exactly that many writes.
	#[beet_core::test]
	async fn conflicts_exhaust_their_attempts() {
		let (kv, puts) = Refusing::store(Refusal::Conflict);
		kv.with_retry(ConflictRetry::new(
			Backoff::default()
				.with_max_attempts(3)
				.with_min(Duration::from_millis(1))
				.with_max(Duration::from_millis(2)),
		))
		.increment(&visits(), 1)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("still conflicting after 3 attempts")
		.xpect_contains("conflict at `package_kv/org.beet.home#visitCount`");
		puts.load(Ordering::SeqCst).xpect_eq(3);
	}

	/// A failure that is not a conflict proves nothing about the write, so it
	/// is answered at once, never replayed.
	#[beet_core::test]
	async fn failures_are_never_retried() {
		let (kv, puts) = Refusing::store(Refusal::Unavailable);
		kv.increment(&visits(), 1)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("unavailable");
		puts.load(Ordering::SeqCst).xpect_eq(1);
	}

	/// Typed writes through a reference tag the type referred to.
	#[beet_core::test]
	fn tags_the_logical_type() {
		KvEntry::type_of::<&&u64>().xpect_eq(TypeName::of::<u64>());
		KvEntry::type_of::<&mut Vec<u8>>().xpect_eq(TypeName::of::<Vec<u8>>());
	}

	/// How [`Refusing`] refuses every write.
	#[derive(Clone, Copy)]
	enum Refusal {
		Conflict,
		Unavailable,
	}

	/// Memory tables refusing every write, counting them.
	#[derive(Clone)]
	struct Refusing {
		inner: InMemoryTableStore,
		refusal: Refusal,
		puts: Arc<AtomicUsize>,
	}

	impl Refusing {
		fn store(refusal: Refusal) -> (PackageKvStore, Arc<AtomicUsize>) {
			let puts = Arc::new(AtomicUsize::new(0));
			let store = TableStore::new(Self {
				inner: InMemoryTableStore::new(),
				refusal,
				puts: puts.clone(),
			});
			(PackageKvStore::new(store), puts)
		}
	}

	impl StoreBackend for Refusing {
		fn id(&self) -> &'static str { "refusing" }
		fn describe(&self) -> String { "refusing tables".into() }
		fn region(&self) -> Option<String> { None }
		fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
			self.inner.store_exists()
		}
		fn store_create(&self) -> SendBoxedFuture<Result> {
			self.inner.store_create()
		}
		fn store_remove(&self) -> SendBoxedFuture<Result> {
			self.inner.store_remove()
		}
	}

	impl TableProvider for Refusing {
		fn box_clone_table(&self) -> Box<dyn TableProvider> {
			Box::new(self.clone())
		}
		fn partition(&self, id: &PartitionId) -> Box<dyn TableProvider> {
			self.inner.partition(id)
		}
		fn supports(&self, capability: Capability) -> bool {
			self.inner.supports(capability)
		}
		fn get_row(
			&self,
			table: &TableSpec,
			key: &TableKey,
		) -> SendBoxedFuture<Result<Option<StoredRow>>> {
			self.inner.get_row(table, key)
		}
		fn put_row(
			&self,
			table: &TableSpec,
			row: StoredRow,
			precondition: Precondition,
		) -> SendBoxedFuture<Result> {
			self.puts.fetch_add(1, Ordering::SeqCst);
			let err: BevyError = match self.refusal {
				Refusal::Conflict => TableError::Conflict {
					table: table.name.clone(),
					key: row.key().clone(),
					expected: precondition,
					found: Some(Cid::raw(b"elsewhere")),
				}
				.into(),
				Refusal::Unavailable => bevyhow!("tables unavailable"),
			};
			Box::pin(async move { Err(err) })
		}
		fn remove_row(
			&self,
			table: &TableSpec,
			key: &TableKey,
			precondition: Precondition,
		) -> SendBoxedFuture<Result> {
			self.inner.remove_row(table, key, precondition)
		}
		fn scan_rows(
			&self,
			table: &TableSpec,
			scan: Scan,
		) -> SendBoxedFuture<Result<ScanPage>> {
			self.inner.scan_rows(table, scan)
		}
	}
}
