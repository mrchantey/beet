use crate::prelude::*;
use alloc::sync::Arc;
use alloc::sync::Weak;
use beet_core::prelude::bevy_ecs::error::ErrorContext;
use beet_core::prelude::*;
use core::marker::PhantomData;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use serde::Deserialize;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Type-erased handle to one partition's tables, the table twin of
/// [`BlobStore`]: wraps an [`Arc<dyn TableProvider>`] and is materialized onto
/// the entity of a table store component ([`SqliteStore`](crate::prelude::SqliteStore),
/// `DynamoStore`, [`DurableObjectStore`], a [`JsonTableStore`]) by that
/// component, so a consumer resolves `TableStore` from an entity and never
/// names a backend.
///
/// A table store is declared. No blob store is one, and a consumer finding
/// none is refused naming what asked and how to declare one
/// ([`missing`](Self::missing)), never given a fallback: resolve with
/// [`nearest`](Self::nearest), which follows an inherited [`StoreRef`], or
/// for an entity a field names, [`declared`](Self::declared).
///
/// Typed access goes through [`Self::table`]; the erased methods here take
/// [`StoredRow`]s. A table named by an NSID is a record table, and every
/// write to one is validated here as a record of that collection, so the
/// erased path cannot store an invalid record either (a snake case table name
/// never parses as an NSID, so the rule costs nothing elsewhere).
#[derive(Clone, Component)]
pub struct TableStore {
	provider: Arc<dyn TableProvider>,
	/// Every clone's own, and no other store's of this process.
	identity: usize,
}

impl core::fmt::Debug for TableStore {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("TableStore").finish_non_exhaustive()
	}
}

impl TableStore {
	/// Creates a new store wrapping the given provider.
	pub fn new(provider: impl TableProvider) -> Self {
		Self::from_arc(Arc::new(provider))
	}

	/// A store over an already erased provider.
	pub fn from_box(provider: Box<dyn TableProvider>) -> Self {
		Self::from_arc(Arc::from(provider))
	}

	/// A store of its own over `provider`, numbered as no other is.
	fn from_arc(provider: Arc<dyn TableProvider>) -> Self {
		static NEXT: AtomicUsize = AtomicUsize::new(0);
		Self {
			provider,
			identity: NEXT.fetch_add(1, Ordering::Relaxed),
		}
	}

	/// This very store ([`same`](Self::same)) through `provider`, which reads
	/// and writes its tables and more beside them.
	pub(crate) fn with_provider(self, provider: impl TableProvider) -> Self {
		Self {
			provider: Arc::new(provider),
			..self
		}
	}

	/// The table store a [`StoreUri`] names, for a caller with no entity to
	/// land the concrete component on, see [`TableStoreProvider::from_uri`].
	#[cfg(feature = "std")]
	pub fn from_uri(uri: &StoreUri) -> Result<Self> {
		TableStoreProvider::from_uri(uri)?.into_table_store().xok()
	}

	/// The table store `entity` reads ([`StoreRefQuery`]), its own or an
	/// ancestor's or the one an inherited [`StoreRef`] names, else the error
	/// naming `asker`, ie `` `{ServeTables}` ``. A partition action's entity
	/// ([`PartitionAction`]) is refused, since the store nearest it is the
	/// one whose host is running it.
	pub async fn nearest(
		entity: &AsyncEntity,
		asker: impl core::fmt::Display,
	) -> Result<Self> {
		let (source, in_action) = entity
			.with_state::<(
				StoreRefQuery<TableStore>,
				AncestorQuery<(), With<PartitionAction>>,
			), _>(|entity, (stores, actions)| {
				(stores.source(entity), actions.contains(entity))
			})
			.await?;
		match (source, in_action) {
			(_, true) => Err(PartitionAction::refusal(asker)),
			(Some(StoreSource::Held(holder)), false) => {
				entity
					.world()
					.entity(holder)
					.get::<TableStore, _>(Clone::clone)
					.await
			}
			(Some(StoreSource::Named(target)), false) => {
				Self::declared(&entity.world(), target, asker).await
			}
			(None, false) => Err(Self::missing(asker)),
		}
	}

	/// The table store `target` itself declares, the one a [`StoreRef`] names,
	/// waiting for a declaration still landing, else the error naming
	/// `asker`.
	pub async fn declared(
		world: &AsyncWorld,
		target: Entity,
		asker: impl core::fmt::Display,
	) -> Result<Self> {
		StoreRef::find::<Self>(world, target)
			.await
			.ok_or_else(|| Self::missing(asker))
	}

	/// The error of `asker` needing a table store where there is none.
	pub fn missing(asker: impl core::fmt::Display) -> BevyError {
		bevyhow!(
			"{asker} needs a table store and none is declared for it: a blob \
			 store is not one. Declare `<SqliteStore path=\"..\"/>` (the \
			 `sqlite` feature), a `<DynamoTableBlock/>` or a \
			 `<DurableObjectStore/>`, or to keep rows as json files in a blob \
			 store opt into `JsonTableStore`, ie \
			 `<FsStore path=\"..\" {{JsonTableStore}}/>`"
		)
	}

	/// Land this as the entity's table store. An entity has one, so another
	/// backend's already there is an error naming both, never replaced.
	pub fn land(self, entity: &mut EntityWorldMut) {
		if let Some(existing) = entity.get::<TableStore>()
			&& existing.provider.id() != self.provider.id()
		{
			let err = bevyhow!(
				"two table stores are declared on one entity, `{}` and `{}`: \
				 declare each on its own",
				existing.describe(),
				self.describe()
			);
			entity.world_scope(|world| {
				world.handle_command_error::<TableStore>(err)
			});
			return;
		}
		entity.insert(self);
	}

	/// The provider, for a caller serving it on (the wire server).
	pub fn provider(&self) -> &dyn TableProvider { self.provider.as_ref() }

	/// Whether `other` is a handle on this very store, one declaration's
	/// clone rather than another store over the same backend.
	pub fn same(&self, other: &Self) -> bool { self.identity == other.identity }

	/// Whether `other` keeps its rows where this does: a handle on this very
	/// store, or another declaration of the same file, database or repo.
	/// Tables in memory are where no other declaration can name.
	pub fn is_at(&self, other: &Self) -> bool {
		self.same(other)
			|| (self.provider.id() != InMemoryTableStore::ID
				&& self.describe() == other.describe())
	}

	/// A number two handles share exactly when they are one store
	/// ([`same`](Self::same)), never given to another once it is gone: a key
	/// for what is read from it.
	pub fn identity(&self) -> usize { self.identity }

	/// Watches whether any handle on this store is held.
	pub fn liveness(&self) -> TableStoreLiveness {
		TableStoreLiveness(Arc::downgrade(&self.provider))
	}

	/// A typed view over one table of this store.
	pub fn table<T: TableStoreRow>(&self) -> Table<T> {
		Table {
			store: self.clone(),
			spec: TableSpec::of::<T>(),
			_marker: PhantomData,
		}
	}

	/// The partition `id` of this declaration, its own database.
	pub fn partition(&self, id: impl AsRef<str>) -> Result<Self> {
		let id = PartitionId::parse(id.as_ref())?;
		Self::from_box(self.provider.partition(&id)?).xok()
	}

	/// Run the partition action at `request`'s path in this partition, where
	/// it is hosted, answering what the action answers: the declaration's
	/// own partition, or another through [`partition`](Self::partition).
	/// Refused with [`TableError::Unsupported`] by a store that hosts
	/// nothing ([`TableProvider::call`]).
	pub async fn call(&self, request: Request) -> Result<Response> {
		self.provider.call(request).await
	}

	/// Wait until every write landed so far outlives this store's machine
	/// ([`TableProvider::kept`]): what is told to anyone who could not be
	/// told otherwise waits for it.
	pub async fn kept(&self) -> Result { self.provider.kept().await }

	/// Fold what this store keeps besides its rows into as little as it can
	/// ([`TableProvider::compact`]).
	pub async fn compact(&self) -> Result { self.provider.compact().await }

	/// Take this partition for this machine whichever has it
	/// ([`TableProvider::take`]). Writes landed here and not
	/// [`kept`](Self::kept) are lost.
	pub async fn take(&self) -> Result { self.provider.take().await }

	/// See [`TableProvider::is_records_only`].
	pub fn is_records_only(&self) -> bool { self.provider.is_records_only() }

	/// See [`TableProvider::keeps_runtime_records`].
	pub fn keeps_runtime_records(&self) -> bool {
		self.provider.keeps_runtime_records()
	}

	/// See [`TableProvider::write_log`].
	pub fn write_log(&self) -> Option<Box<dyn TableWriteLog>> {
		self.provider.write_log()
	}

	/// Whether this backend supports `capability`.
	pub fn supports(&self, capability: Capability) -> bool {
		self.provider.supports(capability)
	}

	/// Whether `event` is of a blob these tables are kept in, see
	/// [`TableProvider::holds_blob`].
	pub fn holds_blob(&self, event: &BlobEvent) -> bool {
		self.provider.holds_blob(event)
	}

	/// See [`TableProvider::watch_paths`].
	pub fn watch_paths(&self) -> Vec<AbsPath> { self.provider.watch_paths() }

	/// Where this store lives, ie `dynamo:beetmania--prod--analytics
	/// (us-west-2)`, for any error naming it.
	pub fn describe(&self) -> String { self.provider.describe() }

	/// Whether the tables are on the machine this runs on.
	pub fn is_local(&self) -> bool { self.provider.is_local() }

	/// The row at `key` in `table`.
	pub async fn get(
		&self,
		table: impl Into<TableSpec>,
		key: impl Into<TableKey>,
	) -> Result<Option<StoredRow>> {
		self.provider.get_row(&table.into(), &key.into()).await
	}

	/// Write `row` under `precondition`, validated as a record when `table`
	/// is a record table.
	pub async fn put(
		&self,
		table: impl Into<TableSpec>,
		row: StoredRow,
		precondition: Precondition,
	) -> Result {
		let table = table.into();
		Self::validate(&table, &row)?;
		self.provider.put_row(&table, row, precondition).await
	}

	/// Remove the row at `key` under `precondition`.
	pub async fn remove(
		&self,
		table: impl Into<TableSpec>,
		key: impl Into<TableKey>,
		precondition: Precondition,
	) -> Result {
		self.provider
			.remove_row(&table.into(), &key.into(), precondition)
			.await
	}

	/// The tables of this partition holding at least one row, sorted.
	pub async fn tables(&self) -> Result<Vec<SmolStr>> {
		self.provider.tables().await
	}

	/// Every row of `table` within `scan`'s bounds, read a page at a time.
	pub async fn scan_all(
		&self,
		table: impl Into<TableSpec>,
		mut scan: Scan,
	) -> Result<Vec<StoredRow>> {
		let table = table.into();
		let mut rows = Vec::new();
		loop {
			let page = self.scan(table.clone(), scan.clone()).await?;
			rows.extend(page.rows);
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return rows.xok(),
			}
		}
	}

	/// One page of `table`.
	pub async fn scan(
		&self,
		table: impl Into<TableSpec>,
		scan: Scan,
	) -> Result<ScanPage> {
		self.provider.scan_rows(&table.into(), scan).await
	}

	/// Apply every write or none, each validated as [`put`](Self::put)
	/// validates. One alone is that write and no batch, so any store takes
	/// it.
	pub async fn apply(&self, writes: Vec<TableWrite>) -> Result {
		for write in &writes {
			if let TableWrite::Put { table, row, .. } = write {
				Self::validate(table, row)?;
			}
		}
		match <[TableWrite; 1]>::try_from(writes) {
			Ok(
				[
					TableWrite::Put {
						table,
						row,
						precondition,
					},
				],
			) => self.provider.put_row(&table, row, precondition).await,
			Ok(
				[
					TableWrite::Remove {
						table,
						key,
						precondition,
					},
				],
			) => self.provider.remove_row(&table, &key, precondition).await,
			Err(writes) => self.provider.apply(writes).await,
		}
	}

	/// Retire the rows at `keys` in `table`, see
	/// [`TableProvider::expire_rows`].
	pub async fn expire(
		&self,
		table: impl Into<TableSpec>,
		keys: Vec<TableKey>,
	) -> Result {
		self.provider.expire_rows(&table.into(), keys).await
	}

	/// One page of `table` in the order of its declared index `index`.
	pub async fn scan_index(
		&self,
		table: impl Into<TableSpec>,
		index: &str,
		scan: IndexScan,
	) -> Result<ScanPage> {
		let table = table.into();
		let index = table.index(index)?.clone();
		self.provider.scan_index(&table, &index, scan).await
	}

	/// Create the backing store (may take 10+ seconds for cloud providers).
	pub async fn store_create(&self) -> Result {
		self.provider.store_create().await
	}
	/// Ensure the backing store exists, creating it if needed.
	pub async fn store_try_create(&self) -> Result {
		self.provider.store_try_create().await
	}
	/// Whether the backing store exists.
	pub async fn store_exists(&self) -> Result<bool> {
		self.provider.store_exists().await
	}
	/// Remove the backing store, or for a [`partition`](Self::partition)'s
	/// store that partition and those beneath it.
	pub async fn store_remove(&self) -> Result {
		self.provider.store_remove().await
	}

	/// Refuse a write a backend must not store: a row whose key is
	/// invalid, and in a record table anything that is not a record of its
	/// collection at an rkey.
	fn validate(table: &TableSpec, row: &StoredRow) -> Result {
		row.key().validate()?;
		let Some(collection) = table.collection() else {
			return Ok(());
		};
		Rkey::parse(row.key()).map_err(|err| {
			bevyhow!("record `{collection}/{}`: {err}", row.key())
		})?;
		let record =
			AtprotoValue::from_wire(row.row().clone().into_json_form())
				.map_err(|err| {
					bevyhow!("record `{collection}/{}`: {err}", row.key())
				})?;
		match record.as_map().ok().and_then(|map| map.get("$type").ok()) {
			Some(Value::Str(r#type))
				if r#type.as_str() == collection.as_str() =>
			{
				Ok(())
			}
			Some(other) => bevybail!(
				"record `{collection}/{}` declares `$type: {other}`",
				row.key()
			),
			None => bevybail!(
				"record `{collection}/{}` carries no `$type`",
				row.key()
			),
		}
	}

	/// Component hook that reads a concrete table provider component from the
	/// entity and inserts a [`TableStore`] wrapping it.
	/// Use with `#[component(on_insert = TableStore::on_insert::<ExampleStore>)]`.
	pub fn on_insert<T: Component + Clone + TableProvider>(
		mut world: DeferredWorld,
		cx: HookContext,
	) {
		match world.entity(cx.entity).get_or_else::<T>().cloned() {
			Ok(_) => TableLanding(|entity| {
				let Some(provider) = entity.get::<T>().cloned() else {
					return;
				};
				RollupTo::resolve(entity, move |entity, bucket| {
					RollupTo::wrap(TableStore::new(provider), bucket)?
						.land(entity);
					OK
				})
			})
			.queue(&mut world, cx.entity),
			Err(err) => {
				world.fallback_error_handler()(err, ErrorContext::Command {
					name: core::any::type_name_of_val(
						&TableStore::on_insert::<T>,
					)
					.into(),
				});
			}
		}
	}
}

/// Typed view over one table of a [`TableStore`], rows converted through
/// [`TableStoreRow::into_row`] and [`TableStoreRow::from_row`] at this edge.
/// The table twin of [`Blob`].
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let table = Table::<TableItem<u32>>::new(InMemoryTableStore::new());
/// let item = TableItem::new(7);
/// let cid = table.push(item.clone()).await?;
/// // read, modify, write back only if nothing else wrote meanwhile
/// let (mut row, cid) = table.get_with_cid(item.key()).await?.unwrap();
/// row.data += 1;
/// table.put_if(row, Precondition::Matches(cid)).await?;
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
pub struct Table<T: TableStoreRow> {
	store: TableStore,
	spec: TableSpec,
	_marker: PhantomData<T>,
}

impl<T: TableStoreRow> Clone for Table<T> {
	fn clone(&self) -> Self {
		Self {
			store: self.store.clone(),
			spec: self.spec.clone(),
			_marker: PhantomData,
		}
	}
}

impl<T: TableStoreRow> Table<T> {
	/// The table over `provider`.
	pub fn new(provider: impl TableProvider) -> Self {
		TableStore::new(provider).table()
	}

	/// The table's name, [`TableStoreRow::table_name`].
	pub fn name(&self) -> &str { &self.spec.name }

	/// The table as a provider sees it.
	pub fn spec(&self) -> &TableSpec { &self.spec }

	/// The store this table lives in.
	pub fn store(&self) -> &TableStore { &self.store }

	/// Create the backing store (may take 10+ seconds for cloud providers).
	pub async fn store_create(&self) -> Result {
		self.store.store_create().await
	}
	/// Ensure the backing store exists, creating it if needed.
	pub async fn store_try_create(&self) -> Result {
		self.store.store_try_create().await
	}
	/// Whether the backing store exists.
	pub async fn store_exists(&self) -> Result<bool> {
		self.store.store_exists().await
	}
	/// Remove the backing store.
	pub async fn store_remove(&self) -> Result {
		self.store.store_remove().await
	}

	/// The stored row a typed row becomes.
	pub fn stored(&self, value: T) -> Result<StoredRow> {
		let key = value.key();
		StoredRow::new(key, value.into_row()?)
	}

	/// The row at `key`, `None` where there is none.
	pub async fn get(&self, key: impl Into<TableKey>) -> Result<Option<T>> {
		self.get_with_cid(key).await?.map(|(value, _)| value).xok()
	}

	/// The row at `key` with its cid, what a conditional write swaps on.
	pub async fn get_with_cid(
		&self,
		key: impl Into<TableKey>,
	) -> Result<Option<(T, Cid)>> {
		match self.store.get(&self.spec, key).await? {
			Some(row) => {
				let (key, cid, row) = row.into_parts();
				Some((T::from_row(&key, row)?, cid))
			}
			None => None,
		}
		.xok()
	}

	/// Whether a row exists at `key`.
	pub async fn exists(&self, key: impl Into<TableKey>) -> Result<bool> {
		self.store.get(&self.spec, key).await?.is_some().xok()
	}

	/// Write `value` at its key whatever is there, answering its cid.
	pub async fn put(&self, value: T) -> Result<Cid> {
		self.put_if(value, Precondition::Any).await
	}

	/// Write `value` at its key, failing with [`TableError::Conflict`] if a
	/// row is already there.
	pub async fn push(&self, value: T) -> Result<Cid> {
		self.put_if(value, Precondition::Absent).await
	}

	/// Write `value` at its key when `precondition` holds, answering its
	/// cid.
	pub async fn put_if(
		&self,
		value: T,
		precondition: Precondition,
	) -> Result<Cid> {
		let row = self.stored(value)?;
		let cid = row.cid().clone();
		self.store.put(&self.spec, row, precondition).await?;
		cid.xok()
	}

	/// Remove the row at `key`, if any.
	pub async fn remove(&self, key: impl Into<TableKey>) -> Result {
		self.remove_if(key, Precondition::Any).await
	}

	/// Remove the row at `key` when `precondition` holds.
	pub async fn remove_if(
		&self,
		key: impl Into<TableKey>,
		precondition: Precondition,
	) -> Result {
		self.store.remove(&self.spec, key, precondition).await
	}

	/// The write putting `value` under `precondition`, for
	/// [`TableStore::apply`].
	pub fn put_write(
		&self,
		value: T,
		precondition: Precondition,
	) -> Result<TableWrite> {
		TableWrite::Put {
			table: self.spec.clone(),
			row: self.stored(value)?,
			precondition,
		}
		.xok()
	}

	/// The write removing `key` under `precondition`, for
	/// [`TableStore::apply`].
	pub fn remove_write(
		&self,
		key: impl Into<TableKey>,
		precondition: Precondition,
	) -> TableWrite {
		TableWrite::Remove {
			table: self.spec.clone(),
			key: key.into(),
			precondition,
		}
	}

	/// One page of rows in key order.
	pub async fn scan(&self, scan: Scan) -> Result<TablePage<T>> {
		self.store
			.scan(&self.spec, scan)
			.await?
			.try_map(Self::decode)
	}

	/// One page of rows in the order of the declared index `index`.
	///
	/// As consistent as the backend's index: immediately on SQLite, a
	/// Durable Object and the in-process host, eventually on a Dynamo global
	/// secondary index, which may briefly answer a row's previous position.
	pub async fn scan_index(
		&self,
		index: &str,
		scan: IndexScan,
	) -> Result<TablePage<T>> {
		self.store
			.scan_index(&self.spec, index, scan)
			.await?
			.try_map(Self::decode)
	}

	/// Every row within `scan`'s bounds, paging until the last.
	pub async fn scan_all(&self, scan: Scan) -> Result<Vec<T>> {
		self.scan_stored(scan)
			.await?
			.into_iter()
			.map(Self::decode)
			.collect()
	}

	/// The first `count` rows within `scan`'s bounds in its order, paging
	/// only as far as they reach, so a read of the newest few never reads
	/// the whole table.
	pub async fn scan_first(
		&self,
		mut scan: Scan,
		count: usize,
	) -> Result<Vec<T>> {
		let mut rows = Vec::new();
		while rows.len() < count {
			scan.limit = Some(count - rows.len());
			let page = self.store.scan(&self.spec, scan.clone()).await?;
			for row in page.rows {
				rows.push(Self::decode(row)?);
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => break,
			}
		}
		rows.truncate(count);
		rows.xok()
	}

	/// Every stored row within `scan`'s bounds, paging until the last.
	pub async fn scan_stored(&self, mut scan: Scan) -> Result<Vec<StoredRow>> {
		let mut rows = Vec::new();
		loop {
			let page = self.store.scan(&self.spec, scan.clone()).await?;
			rows.extend(page.rows);
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => break,
			}
		}
		rows.xok()
	}

	/// Every key in the table, in order.
	pub async fn list(&self) -> Result<Vec<TableKey>> {
		self.scan_stored(Scan::default())
			.await?
			.into_iter()
			.map(|row| row.into_parts().0)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Every row in the table, in key order.
	pub async fn get_all(&self) -> Result<Vec<T>> {
		self.scan_all(Scan::default()).await
	}

	/// Like [`Self::get_all`], but a row that fails to decode (eg a legacy
	/// schema) is skipped with a warning instead of failing the whole read,
	/// so a caller reporting aggregates over it should not present the count
	/// as the table's true total.
	pub async fn get_all_lossy(&self) -> Result<Vec<T>> {
		self.scan_stored(Scan::default())
			.await?
			.into_iter()
			.filter_map(|row| {
				let key = row.key().clone();
				match Self::decode(row) {
					Ok(row) => Some(row),
					Err(err) => {
						warn!(
							"skipping unreadable row {}/{key}: {err}",
							self.spec.name
						);
						None
					}
				}
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Where this table lives, for any error naming it.
	pub fn describe(&self) -> String { self.store.describe() }

	fn decode(row: StoredRow) -> Result<T> {
		let (key, _, row) = row.into_parts();
		T::from_row(&key, row)
	}
}

/// Types stored as rows of a [`Table`]: the table they live in, the key each
/// row is addressed by, the indexes the table keeps, and the conversion to
/// and from a [`Row`], by default through serde.
pub trait TableStoreRow: TableContent + TypePath {
	/// The table this row type lives in: by default the row type's collection
	/// name, its [`DefId`] with the `#` written `.`, generic arguments
	/// included, so `TableItem<u32>` lives in `org.beet.net.tableItemU32`.
	fn table_name() -> SmolStr {
		DefId::of::<Self>().collection().as_str().into()
	}
	/// The row's primary key.
	fn key(&self) -> TableKey;
	/// The secondary indexes the table keeps, none by default.
	fn indexes() -> Vec<TableIndex> { Vec::new() }
	/// This value as a row: when the table is a collection, a record of it
	/// in the data model, carrying `$type`, its floats `org.beet.core#float`
	/// objects and its bytes `$bytes`, as [`Rkeyed`] writes one.
	fn into_row(self) -> Result<Row> {
		match Nsid::parse(&Self::table_name()) {
			Ok(collection) => AtprotoValue::from_serde(&self)?
				.into_record(&collection)?
				.into_wire()
				.xmap(Row::from_value),
			Err(_) => Row::from_serde(&self),
		}
	}
	/// The value a row at `key` holds, a record's floats and bytes decoded
	/// and its `$type` dropped.
	fn from_row(key: &TableKey, row: Row) -> Result<Self> {
		let _ = key;
		row.into_fields()?.into_serde()
	}
	/// The collection this table is: its owner, fields, grants and key
	/// ([`CollectionDecl::table`]), which each component keeping the table
	/// hoists into its package's [`Collections`]
	/// ([`declare_collection`](Self::declare_collection)), so the grant
	/// check, `beet check` and its lexicon see it as they see a
	/// `<Collection>`. `None` for a table kept apart from the package's
	/// collections, a store's own bookkeeping beneath them.
	fn collection() -> Option<CollectionDecl> { None }

	/// Hoist this table's [`collection`](Self::collection) onto the scene
	/// being compiled, from the [`SceneMeta`] of a component keeping it.
	///
	/// ## Errors
	/// Errors when another declaration holds its name.
	fn declare_collection(cx: &mut SceneMetaContext) -> Result {
		match Self::collection() {
			Some(decl) => Collections::hoist(cx, decl),
			None => OK,
		}
	}
}

/// Whether a [`TableStore`] is still held by anything, for what was read of
/// one to go with it ([`TableStore::liveness`]).
#[derive(Clone)]
pub struct TableStoreLiveness(Weak<dyn TableProvider>);

impl core::fmt::Debug for TableStoreLiveness {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("TableStoreLiveness")
			.field(&self.is_held())
			.finish()
	}
}

impl TableStoreLiveness {
	/// Whether any handle on the store is held.
	pub fn is_held(&self) -> bool { self.0.strong_count() > 0 }
}

/// Helper blanket trait constraining types which may be included in a table.
pub trait TableContent:
	'static + Send + Sync + Clone + Serialize + DeserializeOwned
{
}
impl<T> TableContent for T where
	T: 'static + Send + Sync + Clone + Serialize + DeserializeOwned
{
}

/// A record table: the table is the collection, the key the rkey, and the
/// row the record in the data model with its `$type` written, so a float is
/// the `org.beet.core#float` object it crosses into a record as and the row's
/// cid is the record's.
impl<T> TableStoreRow for Rkeyed<T>
where
	T: TableContent + TypePath + AtprotoRecord,
{
	fn table_name() -> SmolStr { T::COLLECTION.as_str().into() }
	fn key(&self) -> TableKey { self.rkey().into() }
	fn into_row(self) -> Result<Row> {
		let record =
			AtprotoValue::from_serde(&*self)?.into_record(&T::COLLECTION)?;
		Row::from_value((*record).clone())
	}
	fn from_row(key: &TableKey, row: Row) -> Result<Self> {
		let record = AtprotoValue::from_wire(row.into_json_form())?;
		Rkeyed::new(Rkey::parse(key)?, record.into_serde::<T>()?).xok()
	}
}

/// A row of data with a TID key minted when it is made, so its table scans
/// in creation order. Some services do not index nested values (DynamoDB),
/// so a row whose fields must be indexed implements [`TableStoreRow`] itself.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, TypePath)]
pub struct TableItem<T> {
	/// The primary key, minted from the clock.
	pub id: Tid,
	/// Wall-clock creation time.
	pub created: Timestamp,
	/// The user-provided data payload.
	pub data: T,
}

impl<T> TableItem<T> {
	/// A new item keyed by a fresh TID.
	pub fn new(data: T) -> Self {
		Self {
			id: Tid::now(),
			created: Timestamp::now(),
			data,
		}
	}
}

impl<T: TableContent + TypePath> TableStoreRow for TableItem<T> {
	fn key(&self) -> TableKey { self.id.into() }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// REGRESSION: a store was known by its address, which the next store
	/// made is often given once it is dropped, so what was read of one
	/// session's tables was answered for the next's.
	#[beet_core::test]
	fn an_identity_is_never_given_again() {
		(0..64)
			.map(|_| TableStore::new(InMemoryTableStore::new()).identity())
			.collect::<HashSet<_>>()
			.len()
			.xpect_eq(64);
	}

	/// Clones are one store, which is held as long as any of them is.
	#[beet_core::test]
	fn clones_share_an_identity() {
		let store = TableStore::new(InMemoryTableStore::new());
		let other = store.clone();
		let liveness = store.liveness();
		store.same(&other).xpect_true();
		store.identity().xpect_eq(other.identity());
		drop(store);
		liveness.is_held().xpect_true();
		drop(other);
		liveness.is_held().xpect_false();
	}
}
