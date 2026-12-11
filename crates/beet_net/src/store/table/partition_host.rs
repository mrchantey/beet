use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// Many partitions served by name in one process, each its own SQLite
/// database and each one's requests answered one at a time, the way a
/// Durable Object answers its own: the in-process host of the same
/// [`TableWire`] protocol an object speaks, so a runtime moves between a
/// native host and Cloudflare by declaration alone. The precedent is Orleans'
/// virtual actors, an activation per name wherever it is hosted.
///
/// The declaration's own partition is `root.db` in the host's directory, and
/// partition `id` is that database's partition file
/// ([`SqliteStore::partition_store`]), so every partition is one exportable
/// file. [`memory`](Self::memory) holds them in memory instead, for a test.
///
/// It hosts partition actions too: a [`PartitionHandler`] set once in its
/// [`handler_cell`](Self::handler_cell), natively by the `<PartitionRouter>`
/// beneath a [`DurableObjectStore`], answers each `_action` under its
/// partition's lock, the action reading the partition's database directly
/// through its [`PartitionScope`], so a wire request arriving meanwhile waits
/// for it. A host with no handler answers an action `501` naming the seam.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let host = PartitionHost::memory("my-host");
/// let store = TableStore::new(host.client().await?);
/// let lobby = store.partition("lobby-42")?;
/// lobby.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct PartitionHost {
	/// The declaration's own partition, whose partition files the others
	/// are.
	root: SqliteStore,
	/// One lock per activated partition, `None` the declaration's own.
	locks: Arc<Mutex<HashMap<Option<PartitionId>, Arc<async_lock::Mutex<()>>>>>,
	/// What runs a partition action, set once.
	handler: PartitionHandlerCell,
}

impl PartitionHost {
	/// A host of SQLite files under `dir`.
	pub fn new(dir: impl Into<AbsPath>) -> Self {
		Self::over(SqliteStore::new(dir.into().join("root.db")))
	}

	/// A host holding its partitions in memory under `name`.
	pub fn memory(name: impl AsRef<str>) -> Self {
		Self::over(SqliteStore::memory(format!("{}/root.db", name.as_ref())))
	}

	fn over(root: SqliteStore) -> Self {
		Self {
			root,
			locks: default(),
			handler: default(),
		}
	}

	/// Where this host finds the handler running its partition actions,
	/// shared with every clone.
	pub fn handler_cell(&self) -> &PartitionHandlerCell { &self.handler }

	/// The database of partition `id`, the declaration's own for `None`.
	pub fn database(&self, id: Option<&PartitionId>) -> SqliteStore {
		match id {
			Some(id) => self.root.partition_store(id),
			None => self.root.clone(),
		}
	}

	/// Answer `request` from the partition its path names, after every
	/// earlier request to that partition is answered, a partition action
	/// included.
	pub async fn serve(&self, request: Request) -> Response {
		let (id, path) =
			match TableWire::split_partition(request.request_parts().path()) {
				Ok(split) => split,
				Err(err) => {
					return Response::status_text(
						StatusCode::BAD_REQUEST,
						err.to_string(),
					);
				}
			};
		let lock = self
			.locks
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.entry(id.clone())
			.or_default()
			.clone();
		let _guard = lock.lock().await;
		let scope = PartitionScope::new(self.database(id.as_ref()), id);
		TableWire::host(scope, self.handler.get(), &path, request).await
	}

	/// The transport answering requests with this host in process.
	pub fn transport(&self) -> TableWireTransport {
		let host = self.clone();
		TableWireTransport::new(
			format!("partition-host:{}", self.root.path()),
			move |request| {
				let host = host.clone();
				Box::pin(async move { host.serve(request).await.xok() })
					as SendBoxedFuture<Result<Response>>
			},
		)
	}

	/// A client speaking to this host in process, its capabilities fetched.
	pub async fn client(&self) -> Result<TableWireClient> {
		TableWireClient::connect(self.transport()).await
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bevy::tasks::futures_lite::future;

	/// Give way to whatever else is running `count` times: a wait a handler
	/// may hold on every target, a browser's timer not being [`Send`].
	async fn turns(count: usize) {
		for _ in 0..count {
			async_ext::yield_now().await;
		}
	}

	/// A host whose one action reads `count` through its scope, waits `wait`
	/// [`turns`], then writes it plus one with no precondition, answering the
	/// count it wrote, and a store reaching the host through its wire.
	async fn counting(name: &str, wait: usize) -> TableStore {
		let host = PartitionHost::memory(name);
		host.handler_cell()
			.set(PartitionHandler::new(move |request: Request| async move {
				let rows = PartitionScope::of(&request)?
					.store()
					.table::<table_test::NamedRow>();
				let count = rows.get("count").await?.map_or(0, |row| row.value);
				turns(wait).await;
				rows.put(table_test::NamedRow::new("count", count + 1))
					.await?;
				Response::ok_text((count + 1).to_string()).xok()
			}))
			.unwrap();
		TableStore::new(host.client().await.unwrap())
	}

	/// The count `store` holds.
	async fn count(store: &TableStore) -> i64 {
		store
			.table::<table_test::NamedRow>()
			.get("count")
			.await
			.unwrap()
			.unwrap()
			.value
	}

	/// Two actions reading then writing one partition at once both land,
	/// with no precondition or retry in the body, on the declaration's own
	/// partition and on another.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn actions_lose_nothing() {
		let store = counting("actions-host", 20).await;
		store.supports(Capability::Actions).xpect_true();
		store.supports(Capability::Sql).xpect_false();
		for store in [store.clone(), store.partition("lobby").unwrap()] {
			let mut answers = Vec::new();
			for response in async_ext::try_join_all([
				store.call(Request::post("/count")),
				store.call(Request::post("/count")),
			])
			.await
			.unwrap()
			{
				answers.push(response.text().await.unwrap());
			}
			answers.sort();
			answers.xpect_eq(vec!["1".to_string(), "2".to_string()]);
			count(&store).await.xpect_eq(2);
		}
	}

	/// A wire write sent while an action holds its partition lands after the
	/// action's write rather than between its read and its write.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn wire_waits_for_an_action() {
		let store = counting("waiting-host", 200).await;
		let write = async {
			turns(50).await;
			store
				.table::<table_test::NamedRow>()
				.put(table_test::NamedRow::new("count", 100))
				.await
		};
		let (action, write) =
			future::zip(store.call(Request::post("/count")), write).await;
		action.unwrap();
		write.unwrap();
		count(&store).await.xpect_eq(100);
	}

	/// A host with no handler answers an action `501` naming the seam.
	#[beet_core::test]
	async fn refuses_without_a_handler() {
		let response = TableStore::new(
			PartitionHost::memory("bare-host").client().await.unwrap(),
		)
		.call(Request::post("/count"))
		.await
		.unwrap();
		response.status().xpect_eq(StatusCode::NOT_IMPLEMENTED);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("`PartitionHandler`")
			.xpect_contains("`<PartitionRouter>`");
	}

	/// The suite through the protocol, the host answering in process.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn suite() {
		let host = PartitionHost::memory("suite-host");
		table_test::run(TableStore::new(host.client().await.unwrap())).await;
	}

	/// Each partition is its own file beside the declaration's.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn partitions_are_files() {
		let dir = TempDir::new_ws().unwrap();
		let host = PartitionHost::new(dir.path().clone());
		let store = TableStore::new(host.client().await.unwrap());
		store
			.partition("lobby-42")
			.unwrap()
			.table::<table_test::NamedRow>()
			.put(table_test::NamedRow::new("x", 1))
			.await
			.unwrap();
		fs_ext::exists(dir.path().join("root/lobby-42.db"))
			.unwrap()
			.xpect_true();
	}

	/// A partition's requests are answered one at a time: concurrent
	/// unconditional increments read and write without interleaving only
	/// because each conditional write retries, and the host never answers
	/// two at once.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn serializes_a_partition() {
		let host = PartitionHost::memory("serial-host");
		let store = TableStore::new(host.client().await.unwrap());
		let rows = store
			.partition("p")
			.unwrap()
			.table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("n", 0)).await.unwrap();
		(0..4)
			.map(|_| {
				let rows = rows.clone();
				async move {
					loop {
						let (mut row, cid) =
							rows.get_with_cid("n").await?.unwrap();
						row.value += 1;
						match rows.put_if(row, Precondition::Matches(cid)).await
						{
							Ok(_) => return Ok::<_, BevyError>(()),
							Err(err) if TableError::is_conflict(&err) => {}
							Err(err) => return Err(err),
						}
					}
				}
			})
			.xmap(async_ext::try_join_all)
			.await
			.unwrap();
		rows.get("n").await.unwrap().unwrap().value.xpect_eq(4);
	}
}
