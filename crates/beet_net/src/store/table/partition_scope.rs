//! What a partition action is handed: its own partition, and the seam a host
//! runs its actions through.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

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
#[derive(Debug, Clone, Get)]
pub struct PartitionScope {
	/// The partition's rows, refusing a partition or a call.
	store: TableStore,
	/// The partition, `None` for the declaration's own.
	id: Option<PartitionId>,
}

impl PartitionScope {
	/// The scope of partition `id` over `provider`, that partition's own
	/// database.
	pub fn new(provider: impl TableProvider, id: Option<PartitionId>) -> Self {
		Self {
			store: TableStore::new(ScopedPartition {
				inner: Arc::new(provider),
				id: id.clone(),
			}),
			id,
		}
	}

	/// The scope `request` carries, else the refusal naming how an action
	/// gets one.
	pub fn of(request: &Request) -> Result<Self> {
		request.extensions.get::<Self>().cloned().ok_or_else(|| {
			bevyhow!(
				"`{}` reads its partition through a `PartitionScope`, \
					 which only a partition action is handed: author it in \
					 the `<PartitionRouter>` beneath its table store's \
					 declaration and call it through the store \
					 (`TableStore::call`)",
				request.path_string()
			)
		})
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
/// natively, its [`PartitionHost`]'s cell), and filled by the
/// `<PartitionRouter>` beneath it. A clone shares the one cell.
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
	/// Errors when a handler is already set: a host runs the actions of one
	/// `<PartitionRouter>`.
	pub fn set(&self, handler: PartitionHandler) -> Result {
		self.0.set(handler).map_err(|_| {
			bevyhow!(
				"a table store's partitions already run the actions of a \
				 `<PartitionRouter>`: declare one beneath its declaration"
			)
		})
	}
}

/// Marks the root of a table store's partition actions, ie the
/// `<PartitionRouter>` beneath its declaration. An entity at or beneath it
/// belongs to an action, which reads its partition through its
/// [`PartitionScope`], so its package tables refuse rather than answer the
/// store whose host is running the action and would wait on it
/// ([`PackageTableStoreQuery`], [`TableStore::nearest`]).
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PartitionActions;

impl PartitionActions {
	/// The refusal of `asker`, beneath a partition router, reaching a store
	/// by ancestry.
	pub fn refusal(asker: impl core::fmt::Display) -> BevyError {
		bevyhow!(
			"{asker} runs beneath a `<PartitionRouter>`, so it reads its \
			 partition through its `PartitionScope` (`PartitionScope::of`, or \
			 the extractor) and never through its table store, whose host is \
			 running it and would wait on it"
		)
	}
}

/// A [`PartitionScope`]'s provider: the partition's own, every operation
/// forwarded but a partition or a call, which it refuses.
#[derive(Clone)]
struct ScopedPartition {
	inner: Arc<dyn TableProvider>,
	id: Option<PartitionId>,
}

impl ScopedPartition {
	/// The partition named in a refusal.
	fn name(&self) -> String {
		self.id.as_ref().map_or_else(
			|| "the declaration's own".into(),
			|id| format!("`{id}`"),
		)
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
		self.inner.get_row(table, key)
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.inner.put_row(table, row, precondition)
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.inner.remove_row(table, key, precondition)
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		self.inner.tables()
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		self.inner.scan_rows(table, scan)
	}

	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		self.inner.apply(writes)
	}

	fn expire_rows(
		&self,
		table: &TableSpec,
		keys: Vec<TableKey>,
	) -> SendBoxedFuture<Result> {
		self.inner.expire_rows(table, keys)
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
		self.inner.scan_index(table, index, scan)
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
			.xpect_contains("`<PartitionRouter>`")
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
}
