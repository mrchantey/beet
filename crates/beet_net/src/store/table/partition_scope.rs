//! What a partition action is handed: its own partition, and the seam a host
//! runs its actions through.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::PoisonError;

/// The partition a partition action runs in, carried in its request's
/// [`extensions`](Request::extensions) by the host answering it: the
/// partition's own provider and its id. It is the action's one way to its
/// rows, reaching the partition directly rather than through the host's
/// transport, which would wait on the action itself.
///
/// Its [`store`](Self::store) is that partition alone: it has no
/// partitions of its own and calls no action, either of which could wait on
/// the action holding it. An action takes the scope as an extractor, or
/// reads it off its request with [`of`](Self::of). The net crate's README,
/// "Tables", has the rules an action keeps.
///
/// An action's writes are one transaction: held in memory as it makes them,
/// seen by its own reads and scans, and landing as one
/// [`apply`](TableProvider::apply) once it answers with success
/// ([`commit`](Self::commit)), or dropped when it fails, so an action failing
/// halfway leaves nothing to undo. What it does outside its partition (an
/// http call, a bucket) is never rolled back. An action already safe to run
/// again, whose writes would cost memory to hold, writes through
/// [`direct`](Self::direct) instead, each write landing as it is made.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let mut request = Request::post("/count");
/// request
/// 	.extensions
/// 	.insert(PartitionScope::new(InMemoryTableStore::new(), None));
/// let scope = PartitionScope::of(&request)?;
/// scope.store().partition("other").unwrap_err();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct PartitionScope {
	/// The partition's rows, its writes held until the action answers.
	store: TableStore,
	/// The partition's rows, each write landing as it is made.
	direct: TableStore,
	/// The writes [`store`](Self::store) holds.
	transaction: Arc<Mutex<Transaction>>,
	/// The partition's own provider.
	inner: Arc<dyn TableProvider>,
	/// The partition, `None` for the declaration's own.
	id: Option<PartitionId>,
}

impl PartitionScope {
	/// The scope of partition `id` over `provider`, that partition's own
	/// database.
	pub fn new(provider: impl TableProvider, id: Option<PartitionId>) -> Self {
		let inner: Arc<dyn TableProvider> = Arc::new(provider);
		let transaction = Arc::new(Mutex::new(Transaction::default()));
		let scoped = |transaction: Option<Arc<Mutex<Transaction>>>| {
			TableStore::new(ScopedPartition {
				inner: inner.clone(),
				id: id.clone(),
				transaction,
			})
		};
		Self {
			store: scoped(Some(transaction.clone())),
			direct: scoped(None),
			transaction,
			inner: inner.clone(),
			id,
		}
	}

	/// The partition's rows, every write held until the action answers.
	pub fn store(&self) -> &TableStore { &self.store }

	/// The partition's rows, each write landing as it is made and never
	/// rolled back, for an action already safe to run again whose writes
	/// would cost memory to hold.
	pub fn direct(&self) -> &TableStore { &self.direct }

	/// The partition, `None` for the declaration's own.
	pub fn id(&self) -> Option<&PartitionId> { self.id.as_ref() }

	/// Land every write [`store`](Self::store) holds as one apply, the
	/// action having answered with success.
	///
	/// ## Errors
	/// Errors as the partition's apply does, nothing landed.
	pub async fn commit(&self) -> Result {
		let writes = self
			.transaction
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.take();
		match writes.is_empty() {
			true => OK,
			false => self.inner.apply(writes).await,
		}
	}

	/// Drop every write [`store`](Self::store) holds, the action having
	/// failed.
	pub fn discard(&self) {
		self.transaction
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.take();
	}

	/// The scope `request` carries, else the refusal naming how an action
	/// gets one.
	pub fn of(request: &Request) -> Result<Self> {
		request.extensions.get::<Self>().cloned().ok_or_else(|| {
			bevyhow!(
				"`{}` reads its partition through a `PartitionScope`, which \
				 only a partition action is handed, so it runs where its \
				 package's tables host it (`TableStore::call`)",
				request.path_string()
			)
		})
	}
}

impl core::fmt::Debug for PartitionScope {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("PartitionScope")
			.field("store", &self.store)
			.field("id", &self.id)
			.finish_non_exhaustive()
	}
}

impl FromRequest<Self> for PartitionScope {
	fn from_request(
		request: Request,
	) -> MaybeSendBoxedFuture<'static, Result<Self>> {
		let scope = Self::of(&request);
		Box::pin(async move { scope })
	}
}

/// The seam a host hands its partition actions to: an exchange of a request
/// carrying its [`PartitionScope`] for the action's response. A
/// [`PartitionHost`] holds one natively, set in its
/// [`PartitionHandlerCell`], and a Worker's objects the one its entry
/// registers; a host with none answers an action `501` naming it.
#[derive(Clone)]
pub struct PartitionHandler(
	Arc<dyn Fn(Request) -> SendBoxedFuture<Result<Response>> + Send + Sync>,
);

impl PartitionHandler {
	/// The handler answering each action request with `func`.
	pub fn new<Fut>(
		func: impl 'static + Send + Sync + Fn(Request) -> Fut,
	) -> Self
	where
		Fut: 'static + Send + Future<Output = Result<Response>>,
	{
		Self(Arc::new(move |request| Box::pin(func(request))))
	}

	/// Answer `request`, which carries its scope.
	pub async fn call(&self, request: Request) -> Result<Response> {
		(self.0)(request).await
	}
}

/// Where a host in this process finds the [`PartitionHandler`] running its
/// partition actions, set once: landed beside the [`TableStore`] of a
/// declaration hosting its partitions here (a [`DurableObjectStore`]
/// natively, its [`PartitionHost`]'s cell), and filled as it lands with an
/// exchange into the package's routes, which runs the [`PartitionAction`]
/// at the request's path. A clone shares the one cell.
#[derive(Default, Clone, Component)]
pub struct PartitionHandlerCell(
	Arc<bevy::platform::sync::OnceLock<PartitionHandler>>,
);

impl PartitionHandlerCell {
	/// The handler, `None` until one is set.
	pub fn get(&self) -> Option<&PartitionHandler> { self.0.get() }

	/// Run this host's partition actions with `handler`.
	///
	/// ## Errors
	/// Errors when a handler is already set: a host runs one package's
	/// actions.
	pub fn set(&self, handler: PartitionHandler) -> Result {
		self.0.set(handler).map_err(|_| {
			bevyhow!("a table store's partitions already run their actions")
		})
	}
}

/// Marks a route as an action run inside its package's tables: called
/// from anywhere, its request is sent through those tables
/// ([`TableStore::call`]) to where they host their partition, and answered
/// there one request at a time with the partition's wire, the action
/// reading and writing its partition through its [`PartitionScope`], its
/// writes one transaction. An action type requires it, so no author names
/// it, ie the analytics rollup ([`AnalyticsRollupJob`]).
///
/// At or beneath it the package tables refuse, since the store whose host
/// is running the action would wait on it ([`PackageTableStoreQuery`],
/// [`TableStore::nearest`]).
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PartitionAction;

impl PartitionAction {
	/// The refusal of `asker`, an action run inside its package's tables,
	/// reaching a store by ancestry.
	pub fn refusal(asker: impl core::fmt::Display) -> BevyError {
		bevyhow!(
			"{asker} runs inside its package's tables, so it reads them \
			 through its `PartitionScope` (`PartitionScope::of`, or the \
			 extractor) and never through its table store, whose host is \
			 running it and would wait on it"
		)
	}
}

/// The writes a [`PartitionScope`] holds for its action, by table and key,
/// `None` a removal.
#[derive(Debug, Default)]
struct Transaction {
	tables: BTreeMap<SmolStr, HeldTable>,
}

/// One table's held writes.
#[derive(Debug, Clone)]
struct HeldTable {
	spec: TableSpec,
	rows: BTreeMap<TableKey, Option<StoredRow>>,
}

impl Transaction {
	/// The held write at `key`, `Some(None)` a removal and `None` nothing
	/// held.
	fn get(&self, table: &str, key: &TableKey) -> Option<Option<StoredRow>> {
		self.tables.get(table)?.rows.get(key).cloned()
	}

	/// Whether `table` holds any write.
	fn holds(&self, table: &str) -> bool {
		self.tables
			.get(table)
			.is_some_and(|held| !held.rows.is_empty())
	}

	/// Hold `row` at `key`, `None` removing it.
	fn hold(
		&mut self,
		table: &TableSpec,
		key: TableKey,
		row: Option<StoredRow>,
	) {
		self.tables
			.entry(table.name.clone())
			.or_insert_with(|| HeldTable {
				spec: table.clone(),
				rows: default(),
			})
			.rows
			.insert(key, row);
	}

	/// Every held write, as the one batch landing them, emptying this.
	fn take(&mut self) -> Vec<TableWrite> {
		core::mem::take(&mut self.tables)
			.into_values()
			.flat_map(|held| {
				let spec = held.spec;
				held.rows.into_iter().map(move |(key, row)| match row {
					Some(row) => TableWrite::Put {
						table: spec.clone(),
						row,
						precondition: Precondition::Any,
					},
					None => TableWrite::Remove {
						table: spec.clone(),
						key,
						precondition: Precondition::Any,
					},
				})
			})
			.collect()
	}
}

/// A [`PartitionScope`]'s provider: the partition's own, its writes held in
/// the scope's [`Transaction`] where one is given, every operation forwarded
/// but a partition or a call, which it refuses.
#[derive(Clone)]
struct ScopedPartition {
	inner: Arc<dyn TableProvider>,
	id: Option<PartitionId>,
	/// The writes held, `None` for a scope's direct store.
	transaction: Option<Arc<Mutex<Transaction>>>,
}

impl ScopedPartition {
	/// The partition named in a refusal.
	fn name(&self) -> String {
		self.id.as_ref().map_or_else(
			|| "the declaration's own".into(),
			|id| format!("`{id}`"),
		)
	}

	/// The held write at `key` of `table`, `None` where none is held.
	fn held(&self, table: &str, key: &TableKey) -> Option<Option<StoredRow>> {
		self.transaction
			.as_ref()?
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.get(table, key)
	}

	/// Whether `table` holds any write.
	fn holds(&self, table: &str) -> bool {
		self.transaction.as_ref().is_some_and(|transaction| {
			transaction
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.holds(table)
		})
	}

	/// The row at `key` as the action sees it, its held writes over the
	/// partition's.
	async fn read(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> Result<Option<StoredRow>> {
		match self.held(&table.name, key) {
			Some(row) => row.xok(),
			None => self.inner.get_row(table, key).await,
		}
	}

	/// Hold every write of `writes` or none, each precondition checked
	/// against what the action sees, a later write seeing an earlier one.
	async fn hold(
		&self,
		transaction: &Arc<Mutex<Transaction>>,
		writes: Vec<TableWrite>,
	) -> Result {
		let mut staged = Transaction::default();
		for write in writes {
			let (table, key) = (write.table().clone(), write.key().clone());
			let found = match staged.get(&table.name, &key) {
				Some(row) => row,
				None => self.read(&table, &key).await?,
			};
			TableError::check(
				write.precondition(),
				&table.name,
				&key,
				found.as_ref().map(StoredRow::cid),
			)?;
			let row = match write {
				TableWrite::Put { row, .. } => Some(row),
				TableWrite::Remove { .. } => None,
			};
			staged.hold(&table, key, row);
		}
		let mut transaction =
			transaction.lock().unwrap_or_else(PoisonError::into_inner);
		for held in staged.tables.into_values() {
			for (key, row) in held.rows {
				transaction.hold(&held.spec, key, row);
			}
		}
		OK
	}

	/// A provider holding `table` as the action sees it within the bounds
	/// `read` answers from the partition, so a scan of a table the action
	/// wrote is the partition's, its held writes laid over: it reads the
	/// partition's whole range.
	async fn seen<F, Fut>(
		&self,
		table: &TableSpec,
		read: F,
	) -> Result<InMemoryTableStore>
	where
		F: Fn(Option<ScanCursor>) -> Fut,
		Fut: Future<Output = Result<ScanPage>>,
	{
		let seen = InMemoryTableStore::new();
		let mut cursor = None;
		loop {
			let page = read(cursor).await?;
			for row in page.rows {
				seen.put_row(table, row, Precondition::Any).await?;
			}
			match page.cursor {
				Some(next) => cursor = Some(next),
				None => break,
			}
		}
		let held = self
			.transaction
			.as_ref()
			.and_then(|transaction| {
				transaction
					.lock()
					.unwrap_or_else(PoisonError::into_inner)
					.tables
					.get(&table.name)
					.cloned()
			})
			.map(|held| held.rows)
			.unwrap_or_default();
		for (key, row) in held {
			match row {
				Some(row) => {
					seen.put_row(table, row, Precondition::Any).await?
				}
				None => seen.remove_row(table, &key, Precondition::Any).await?,
			}
		}
		seen.xok()
	}
}

impl StoreBackend for ScopedPartition {
	fn id(&self) -> &'static str { self.inner.id() }
	fn describe(&self) -> String { self.inner.describe() }
	fn region(&self) -> Option<String> { self.inner.region() }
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

impl TableProvider for ScopedPartition {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	/// Refused: an action reads its own partition, and waiting on another
	/// could wait on itself.
	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		bevybail!(
			"a partition action reads only its own partition, {}, and never \
			 partition `{id}`, which may be waiting on it",
			self.name()
		)
	}

	fn supports(&self, capability: Capability) -> bool {
		capability != Capability::Actions && self.inner.supports(capability)
	}

	/// Refused: the action holding this partition would wait on itself.
	fn call(&self, request: Request) -> SendBoxedFuture<Result<Response>> {
		let refusal = bevyhow!(
			"a partition action cannot call `{}` in its own partition, {}, \
			 which runs one request at a time and is running it: run the \
			 work in this action instead",
			request.path_string(),
			self.name()
		);
		Box::pin(async move { Err(refusal) })
	}

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let (this, table, key) = (self.clone(), table.clone(), key.clone());
		Box::pin(async move { this.read(&table, &key).await })
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.apply(vec![TableWrite::Put {
			table: table.clone(),
			row,
			precondition,
		}])
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.apply(vec![TableWrite::Remove {
			table: table.clone(),
			key: key.clone(),
			precondition,
		}])
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let this = self.clone();
		Box::pin(async move {
			let mut tables = this.inner.tables().await?;
			let held = this
				.transaction
				.as_ref()
				.map(|transaction| {
					transaction
						.lock()
						.unwrap_or_else(PoisonError::into_inner)
						.tables
						.values()
						.map(|held| held.spec.clone())
						.collect::<Vec<_>>()
				})
				.unwrap_or_default();
			// a table the action wrote holds a row as it sees it
			for spec in held {
				let holds_row = !this
					.scan_rows(&spec, Scan::default().limit(1))
					.await?
					.rows
					.is_empty();
				tables.retain(|table| *table != spec.name);
				if holds_row {
					tables.push(spec.name);
				}
			}
			tables.sort();
			tables.xok()
		})
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let (this, table) = (self.clone(), table.clone());
		Box::pin(async move {
			if !this.holds(&table.name) {
				return this.inner.scan_rows(&table, scan).await;
			}
			let bounds = Scan {
				start: scan.start.clone(),
				end: scan.end.clone(),
				..default()
			};
			this.seen(&table, |cursor| {
				this.inner
					.scan_rows(&table, bounds.clone().with_cursor(cursor))
			})
			.await?
			.scan_rows(&table, scan)
			.await
		})
	}

	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			match &this.transaction {
				Some(transaction) => this.hold(transaction, writes).await,
				None => this.inner.apply(writes).await,
			}
		})
	}

	fn expire_rows(
		&self,
		table: &TableSpec,
		keys: Vec<TableKey>,
	) -> SendBoxedFuture<Result> {
		match &self.transaction {
			Some(_) => self.apply(
				keys.into_iter()
					.map(|key| TableWrite::Remove {
						table: table.clone(),
						key,
						precondition: Precondition::Any,
					})
					.collect(),
			),
			None => self.inner.expire_rows(table, keys),
		}
	}

	fn holds_blob(&self, event: &BlobEvent) -> bool {
		self.inner.holds_blob(event)
	}

	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let (this, table, index) = (self.clone(), table.clone(), index.clone());
		Box::pin(async move {
			if !this.holds(&table.name) {
				return this.inner.scan_index(&table, &index, scan).await;
			}
			let bounds = IndexScan {
				start: scan.start.clone(),
				end: scan.end.clone(),
				..default()
			};
			this.seen(&table, |cursor| {
				let mut bounds = bounds.clone();
				bounds.cursor = cursor;
				this.inner.scan_index(&table, &index, bounds)
			})
			.await?
			.scan_index(&table, &index, scan)
			.await
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A request carrying no scope is refused naming how an action gets one.
	#[beet_core::test]
	fn refuses_without_a_scope() {
		PartitionScope::of(&Request::post("/count"))
			.unwrap_err()
			.to_string()
			.xpect_contains("`PartitionScope`")
			.xpect_contains("`TableStore::call`");
	}

	/// A scope's store reaches its own rows and refuses another partition
	/// or an action, either of which could wait on the action holding it.
	#[beet_core::test]
	async fn reaches_only_its_partition() {
		let scope = PartitionScope::new(
			InMemoryTableStore::new(),
			Some(PartitionId::parse("lobby").unwrap()),
		);
		let rows = scope.store().table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("k", 1)).await.unwrap();
		rows.get("k").await.unwrap().unwrap().value.xpect_eq(1);
		scope
			.store()
			.partition("other")
			.unwrap_err()
			.to_string()
			.xpect_contains("only its own partition, `lobby`");
		scope
			.store()
			.call(Request::post("/count"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot call `/count`");
	}
	/// A scope over `inner`'s declaration partition, and `inner` itself.
	fn scoped() -> (PartitionScope, TableStore) {
		let inner = InMemoryTableStore::new();
		(
			PartitionScope::new(inner.clone(), None),
			TableStore::new(inner),
		)
	}

	/// An action's writes are held until it answers: its own reads, scans
	/// and listings see them and its removals, the partition none of them.
	#[beet_core::test]
	async fn holds_its_writes_until_it_commits() {
		let (scope, inner) = scoped();
		let planted = inner.table::<table_test::NamedRow>();
		planted
			.put(table_test::NamedRow::new("a", 1))
			.await
			.unwrap();
		planted
			.put(table_test::NamedRow::new("c", 3))
			.await
			.unwrap();
		let rows = scope.store().table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("b", 2)).await.unwrap();
		rows.remove("a").await.unwrap();
		// the action sees its own writes
		rows.get("a").await.unwrap().xpect_none();
		rows.get("b").await.unwrap().unwrap().value.xpect_eq(2);
		rows.scan_all(Scan::default())
			.await
			.unwrap()
			.into_iter()
			.map(|row| row.key)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["b".to_string(), "c".to_string()]);
		// paged, one row a page
		let first = rows.scan(Scan::default().limit(1)).await.unwrap();
		first.rows[0].key.as_str().xpect_eq("b");
		rows.scan(Scan::default().limit(1).with_cursor(first.cursor))
			.await
			.unwrap()
			.rows[0]
			.key
			.as_str()
			.xpect_eq("c");
		// the partition none
		planted.get("a").await.unwrap().xpect_some();
		planted.get("b").await.unwrap().xpect_none();
		scope.commit().await.unwrap();
		planted.get("a").await.unwrap().xpect_none();
		planted.get("b").await.unwrap().unwrap().value.xpect_eq(2);
	}

	/// An action that fails leaves none of its writes, and a precondition
	/// is checked against what the action sees.
	#[beet_core::test]
	async fn a_failed_action_leaves_nothing() {
		let (scope, inner) = scoped();
		let rows = scope.store().table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("a", 1)).await.unwrap();
		// absent in the partition, held by the action
		rows.push(table_test::NamedRow::new("a", 2))
			.await
			.unwrap_err()
			.xmap(|err| TableError::is_conflict(&err))
			.xpect_true();
		rows.put(table_test::NamedRow::new("b", 2)).await.unwrap();
		scope.discard();
		scope.commit().await.unwrap();
		inner
			.table::<table_test::NamedRow>()
			.list()
			.await
			.unwrap()
			.xpect_empty();
		inner.tables().await.unwrap().xpect_empty();
	}

	/// An index scan sees a row the action moved, and a table it emptied
	/// is no longer listed.
	#[beet_core::test]
	async fn scans_an_index_over_its_writes() {
		let (scope, inner) = scoped();
		let row = |key: &str, rank: i64| table_test::IndexedRow {
			key: key.into(),
			group: Value::Str("g".into()),
			rank,
		};
		inner
			.table::<table_test::IndexedRow>()
			.put(row("a", 1))
			.await
			.unwrap();
		inner
			.table::<table_test::NamedRow>()
			.put(table_test::NamedRow::new("n", 1))
			.await
			.unwrap();
		let rows = scope.store().table::<table_test::IndexedRow>();
		rows.put(row("b", 0)).await.unwrap();
		rows.put(row("a", 5)).await.unwrap();
		rows.scan_index("by_rank", IndexScan::default())
			.await
			.unwrap()
			.rows
			.into_iter()
			.map(|row| (row.key, row.rank))
			.collect::<Vec<_>>()
			.xpect_eq(vec![("b".to_string(), 0), ("a".to_string(), 5)]);
		scope
			.store()
			.table::<table_test::NamedRow>()
			.remove("n")
			.await
			.unwrap();
		scope
			.store()
			.tables()
			.await
			.unwrap()
			.xpect_eq(vec![SmolStr::from("indexed_rows")]);
	}

	/// A direct write lands as it is made.
	#[beet_core::test]
	async fn a_direct_write_lands_at_once() {
		let (scope, inner) = scoped();
		scope
			.direct()
			.table::<table_test::NamedRow>()
			.put(table_test::NamedRow::new("a", 1))
			.await
			.unwrap();
		scope.discard();
		inner
			.table::<table_test::NamedRow>()
			.get("a")
			.await
			.unwrap()
			.xpect_some();
	}
}
