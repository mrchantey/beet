use crate::prelude::*;
use beet_core::prelude::*;
use core::sync::atomic::AtomicI64;
use core::sync::atomic::Ordering;
use serde::Deserialize;
use serde::Serialize;
use std::sync::Arc;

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
/// [`handler_cell`](Self::handler_cell), natively the router crate's
/// beside a [`DurableObjectStore`], answers each `_action` under its
/// partition's lock, the action reading the partition's database directly
/// through its [`PartitionScope`], so a wire request arriving meanwhile waits
/// for it. A host with no handler answers an action `501` naming the seam.
///
/// Each partition's [wakes](Wake) run here too, once [`run_wakes`] is called:
/// the host keeps when each partition is next due in a database of its own,
/// noted before the partition's write lands, so it opens only the partitions
/// with something to do and loses none to a crash between the two. Where its
/// partitions are kept in a bucket so is that database, and another machine
/// wakes them as this one would.
///
/// Each collection a write to the declaration's own partition changes is
/// noted once it lands ([`changes`](Self::changes)), whatever made it, an
/// action or a wake among them.
///
/// [`run_wakes`]: Self::run_wakes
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
	/// One lock per activated partition, see [`lock`](Self::lock).
	locks: KeyedLocks,
	/// What runs a partition action, set once.
	handler: PartitionHandlerCell,
	/// When each partition is next due a [`Wake`].
	times: TableStore,
	/// The earliest of [`times`](Self::times), in milliseconds: read before
	/// the database is, and lower than it until the first look.
	next: Arc<AtomicI64>,
	/// The partitions being woken, each named as its [`WakeTime`] does.
	waking: ExclusiveKeys<SmolStr>,
	/// What keeps each partition in a bucket, over this host's own.
	rollup: Option<TableRollup>,
	/// The collections of the declaration's own partition that changed.
	changes: PartitionChanges,
}

/// When a partition is next due a [`Wake`], at the latest: the host's own
/// row, noted before the wake lands and corrected once it has run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct WakeTime {
	/// The partition, [`ROOT`](Self::ROOT) for the declaration's own.
	partition: SmolStr,
	/// When to look at it.
	due: Timestamp,
}

impl WakeTime {
	const DUE: &'static str = "due";
	/// The declaration's own partition, which no [`PartitionId`] spells.
	const ROOT: &'static str = "/";

	fn key_of(id: Option<&PartitionId>) -> SmolStr {
		id.map_or(Self::ROOT.into(), |id| id.as_str().into())
	}

	fn id(&self) -> Result<Option<PartitionId>> {
		match self.partition == Self::ROOT {
			true => None.xok(),
			false => PartitionId::parse(&self.partition)?.xsome().xok(),
		}
	}
}

impl TableStoreRow for WakeTime {
	fn table_name() -> SmolStr { "wake_times".into() }
	fn key(&self) -> TableKey { self.partition.as_str().into() }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::DUE, ["due"])]
	}
}

/// One partition of a [`PartitionHost`], telling it of each [`Wake`] before
/// the write asking for it lands, and of each collection it changed after.
#[derive(Clone)]
struct HostedPartition {
	host: PartitionHost,
	id: Option<PartitionId>,
	database: TableStore,
}

impl TableLayer for HostedPartition {
	fn inner(&self) -> &TableStore { &self.database }
	fn partition(&self, id: &PartitionId) -> Result<Self> {
		self.host
			.partition(
				match &self.id {
					Some(parent) => parent.join(id),
					None => id.clone(),
				}
				.xsome(),
			)
			.xok()
	}
	fn land(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			if let Some(due) = Wake::asked(&writes)? {
				this.host.note_wake(this.id.as_ref(), due).await?;
			}
			let mut changed = NotedChanges::of(&writes);
			if this.id.is_none() {
				for (table, key) in NotedChanges::removals(&writes) {
					let held =
						this.database.provider().get_row(table, key).await?;
					changed.remove(table, held.as_ref());
				}
			}
			this.database.provider().apply(writes).await?;
			if this.id.is_none() {
				this.host.changes.note(changed);
			}
			OK
		})
	}
	/// The declaration's own goes with every partition, and so with when each
	/// is due.
	fn remove(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			if this.id.is_none() && this.host.times.store_exists().await? {
				this.host.times.store_remove().await?;
			}
			this.database.store_remove().await
		})
	}
}

impl PartitionHost {
	/// Where the bucket keeps when each partition is due, which no
	/// [`PartitionId`] spells.
	const WAKES: &'static str = "+wakes";
	/// How many partitions are woken at once.
	const WOKEN_AT_ONCE: usize = 16;

	/// A host of SQLite files under `dir`.
	pub fn new(dir: impl Into<AbsPath>) -> Self {
		let dir = dir.into();
		Self::over(
			SqliteStore::new(dir.join("root.db")),
			SqliteStore::new(dir.join("wakes.db")),
		)
	}

	/// A host holding its partitions in memory under `name`.
	pub fn memory(name: impl AsRef<str>) -> Self {
		let memory = |file: &str| {
			SqliteStore::memory(format!("{}/{file}", name.as_ref()))
		};
		Self::over(memory("root.db"), memory("wakes.db"))
	}

	fn over(root: SqliteStore, times: SqliteStore) -> Self {
		Self {
			root,
			locks: default(),
			handler: default(),
			times: TableStore::new(times),
			next: default(),
			waking: default(),
			rollup: None,
			changes: default(),
		}
	}

	/// This host with every partition kept in `bucket`
	/// ([`TableRollup`]).
	pub fn with_rollup(mut self, bucket: BlobStore) -> Result<Self> {
		self.times = TableRollup::new(
			self.times,
			bucket.with_subfolder(FwdPath::new(Self::WAKES)?),
		)?
		.store();
		let own = Self {
			rollup: None,
			..self.clone()
		};
		let tables = TableStore::new(LayeredTables(own.partition(None)));
		Self {
			rollup: TableRollup::new(tables, bucket)?.xsome(),
			..self
		}
		.xok()
	}

	/// Where this host finds the handler running its partition actions,
	/// shared with every clone.
	pub fn handler_cell(&self) -> &PartitionHandlerCell { &self.handler }

	/// The collections of the declaration's own partition as each changes,
	/// shared with every clone.
	pub fn changes(&self) -> &PartitionChanges { &self.changes }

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
		let _held = self.lock(id.as_ref()).await;
		match self.tables(id.as_ref()) {
			Ok(tables) => {
				let scope = PartitionScope::over(tables, id);
				TableWire::host(scope, self.handler.get(), &path, request).await
			}
			Err(err) => TableWire::error_response(err),
		}
	}

	/// Hold the partition `id`, `None` the declaration's own, whose key is the
	/// empty text no [`PartitionId`] is.
	fn lock(&self, id: Option<&PartitionId>) -> KeyedLockWait {
		self.locks.lock(id.map_or("", PartitionId::as_str))
	}

	/// The partition `id` as its actions and its wire see it.
	fn tables(
		&self,
		id: Option<&PartitionId>,
	) -> Result<Arc<dyn TableProvider>> {
		let tables = match (&self.rollup, id) {
			(None, _) => {
				return Ok(Arc::new(LayeredTables(
					self.partition(id.cloned()),
				)));
			}
			(Some(rollup), None) => rollup.store(),
			(Some(rollup), Some(id)) => {
				rollup.store().partition(id.as_str())?
			}
		};
		Arc::<dyn TableProvider>::from(tables.provider().box_clone_table())
			.xok()
	}

	/// The partition `id`, whose wakes this host is told of.
	fn partition(&self, id: Option<PartitionId>) -> HostedPartition {
		HostedPartition {
			host: self.clone(),
			database: TableStore::new(self.database(id.as_ref())),
			id,
		}
	}

	/// Look at the partition `id` by `due` at the latest.
	async fn note_wake(
		&self,
		id: Option<&PartitionId>,
		due: Timestamp,
	) -> Result {
		let time = WakeTime {
			partition: WakeTime::key_of(id),
			due,
		};
		match self.note_time(&time).await {
			// another machine ran this host's partitions meanwhile, and with
			// this one back here so is when each is due
			Err(err) if err.downcast_ref::<RollupLost>().is_some() => {
				self.times.take().await?;
				self.next.store(0, Ordering::SeqCst);
				self.note_time(&time).await
			}
			noted => noted,
		}
	}

	/// Note `time` unless a sooner one is, kept wherever the write asking for
	/// it is before that lands.
	async fn note_time(&self, time: &WakeTime) -> Result {
		let times = self.times.table::<WakeTime>();
		let sooner = times
			.get(time.partition.as_str())
			.await?
			.is_none_or(|noted| time.due < noted.due);
		if sooner {
			times.put(time.clone()).await?;
			self.times.kept().await?;
		}
		self.next.fetch_min(time.due.millis(), Ordering::SeqCst);
		OK
	}

	/// Run every [`Wake`] of every partition whose time has come, each under
	/// its partition's lock, answering when the next is due. A partition
	/// failing holds up no other, and is looked at again.
	pub async fn run_wakes(&self) -> Result<Option<Timestamp>> {
		self.run_wakes_by(Timestamp::now()).await
	}

	/// [`run_wakes`](Self::run_wakes) as though it were `now`.
	async fn run_wakes_by(&self, now: Timestamp) -> Result<Option<Timestamp>> {
		async_ext::join_all(self.begin_wakes(now).await?).await;
		self.next_wake().xok()
	}

	/// Begin waking each partition due by `now` that is not being woken
	/// already, as many as may be at once: one waiting on somebody slow keeps
	/// no other from its time.
	async fn begin_wakes(
		&self,
		now: Timestamp,
	) -> Result<Vec<SendBoxedFuture<()>>> {
		let Some(handler) = self.handler.get() else {
			return Ok(Vec::new());
		};
		if self.next.load(Ordering::SeqCst) > now.millis() {
			return Ok(Vec::new());
		}
		// raised first, so a wake noted from here on lowers it again
		self.next.store(i64::MAX, Ordering::SeqCst);
		let due = match self.due_wakes(now).await {
			Ok(due) => due,
			Err(err) => {
				// when the next is due was not learned, so is asked again
				self.next.store(0, Ordering::SeqCst);
				return Err(err);
			}
		};
		due.into_iter()
			.filter_map(|time| {
				let waking = self.waking.hold(time.partition.clone())?;
				let (host, handler) = (self.clone(), handler.clone());
				let woken: SendBoxedFuture<()> = Box::pin(async move {
					if let Err(err) =
						host.wake_partition(&time, &handler, now).await
					{
						error!(
							"waking the partition `{}`: {err}",
							time.partition
						);
					}
					drop(waking);
					// read once it may be woken again, a look before that having
					// passed over whatever was noted
					let next = host
						.times
						.table::<WakeTime>()
						.get(time.partition.as_str())
						.await;
					let next = match next {
						Ok(next) => next.map(|time| time.due.millis()),
						Err(_) => Some(0),
					};
					if let Some(next) = next {
						host.next.fetch_min(next, Ordering::SeqCst);
					}
				});
				Some(woken)
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// The partitions due by `now` and not being woken, as many as may be
	/// woken, the earliest of the others noted.
	async fn due_wakes(&self, now: Timestamp) -> Result<Vec<WakeTime>> {
		let waking = self.waking.held();
		let most = Self::WOKEN_AT_ONCE.saturating_sub(waking.len());
		// those being woken are due still until they are done
		let mut times = self
			.times
			.table::<WakeTime>()
			.scan_index(
				WakeTime::DUE,
				IndexScan::default().limit(waking.len() + most + 1),
			)
			.await?
			.rows;
		times.retain(|time| !waking.contains(&time.partition));
		let begun = times
			.iter()
			.take(most)
			.take_while(|time| time.due <= now)
			.count();
		if let Some(next) = times.get(begun) {
			self.next.fetch_min(next.due.millis(), Ordering::SeqCst);
		}
		times.truncate(begun);
		times.xok()
	}

	/// The earliest wake this host knows of.
	fn next_wake(&self) -> Option<Timestamp> {
		match self.next.load(Ordering::SeqCst) {
			i64::MAX => None,
			next => Timestamp::from_millis(next).xsome(),
		}
	}

	/// Run the due wakes of the partition `time` names, then note when it is
	/// next due.
	async fn wake_partition(
		&self,
		time: &WakeTime,
		handler: &PartitionHandler,
		now: Timestamp,
	) -> Result {
		let id = time.id()?;
		let _held = self.lock(id.as_ref()).await;
		let next =
			Wake::run_due(self.tables(id.as_ref())?, id, handler, now, |_| {})
				.await?;
		let times = self.times.table::<WakeTime>();
		match next {
			Some(due) => {
				times
					.put(WakeTime {
						due,
						..time.clone()
					})
					.await?;
			}
			None => times.remove(time.partition.as_str()).await?,
		}
		OK
	}

	/// The clock running this host's wakes: a look at the next one each
	/// second, which opens no database until it is due.
	pub fn clock(&self) -> PartitionClock {
		let host = self.clone();
		PartitionClock::new(move || {
			let host = host.clone();
			async move {
				PartitionLook {
					begun: host.begin_wakes(Timestamp::now()).await?,
					again: Duration::from_secs(1),
				}
				.xok()
			}
		})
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
	use super::WakeTime;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bevy::tasks::futures_lite::future;
	use core::sync::atomic::AtomicUsize;
	use core::sync::atomic::Ordering;
	use std::sync::Arc;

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
			.xpect_contains("`RouterPlugin`");
	}

	/// A host whose actions are `ask`, which writes `count` and asks to be
	/// woken `wait` later, answering an error where told to, and `tick`,
	/// which counts, failing the first `failures` times.
	fn waking(name: &str, failures: usize) -> PartitionHost {
		let host = PartitionHost::memory(name);
		let ran = Arc::new(AtomicUsize::new(0));
		host.handler_cell()
			.set(PartitionHandler::new(move |request: Request| {
				let ran = ran.clone();
				async move {
					let scope = PartitionScope::of(&request)?;
					let rows = scope.store().table::<table_test::NamedRow>();
					let count =
						rows.get("count").await?.map_or(0, |row| row.value);
					rows.put(table_test::NamedRow::new("count", count + 1))
						.await?;
					match request.path_string().trim_matches('/') {
						"ask" => {
							let wait = request.get_param("wait").unwrap();
							scope.wake(Wake::new(
								"tick",
								Timestamp::now()
									+ Duration::from_millis(wait.parse()?),
							))?;
						}
						_ if ran.fetch_add(1, Ordering::SeqCst) < failures => {
							bevybail!("not yet")
						}
						_ => {}
					}
					if request.has_param("fail") {
						bevybail!("told to");
					}
					Response::ok().xok()
				}
			}))
			.unwrap();
		host
	}

	/// An action wakes another: not before its time, once, in the partition
	/// that asked, and never where the action asking failed.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn wakes_an_action() {
		let host = waking("waking-host", 0);
		let store = TableStore::new(host.client().await.unwrap());
		store.supports(Capability::Wakes).xpect_true();
		let ada = store.partition("ada").unwrap();
		let bob = store.partition("bob").unwrap();
		host.run_wakes().await.unwrap().xpect_none();
		ada.call(Request::post("/ask?wait=60000")).await.unwrap();
		let failed = bob
			.call(Request::post("/ask?wait=0&fail"))
			.await
			.unwrap()
			.status();
		failed.is_success().xpect_false();
		host.run_wakes().await.unwrap().is_some().xpect_true();
		count(&ada).await.xpect_eq(1);
		let later = Timestamp::now() + Duration::from_secs(61);
		host.run_wakes_by(later).await.unwrap().xpect_none();
		count(&ada).await.xpect_eq(2);
		host.run_wakes_by(later).await.unwrap().xpect_none();
		count(&ada).await.xpect_eq(2);
		bob.table::<table_test::NamedRow>()
			.get("count")
			.await
			.unwrap()
			.xpect_none();
	}

	/// A partition whose action waits on somebody who never answers keeps no
	/// other from its time, one due once it is waiting among them, and is not
	/// woken again beside itself.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn one_waiting_holds_no_other() {
		let host = PartitionHost::memory("one-waiting");
		let woken = Arc::new(AtomicUsize::new(0));
		let count_woken = woken.clone();
		host.handler_cell()
			.set(PartitionHandler::new(move |request: Request| {
				let woken = count_woken.clone();
				async move {
					let scope = PartitionScope::of(&request)?;
					let is_waiting =
						scope.id().is_some_and(|id| id.as_str() == "ada");
					let is_woken = request.extensions.get::<Wake>().is_some();
					if !is_woken {
						scope.wake(Wake::new("tick", Timestamp::now()))?;
					} else if is_waiting {
						woken.fetch_add(1, Ordering::SeqCst);
						core::future::pending::<()>().await;
					}
					scope
						.store()
						.table()
						.put(table_test::NamedRow::new(
							"count",
							is_woken as i64,
						))
						.await?;
					Response::ok().xok()
				}
			}))
			.unwrap();
		let store = TableStore::new(host.client().await.unwrap());
		let ask = async |id: &str| {
			let store = store.partition(id).unwrap();
			store.call(Request::post("/ask")).await.unwrap();
			store
		};
		ask("ada").await;
		let waiting = host.begin_wakes(Timestamp::now()).await.unwrap();
		waiting.len().xpect_eq(1);
		future::or(
			async {
				async_ext::join_all(waiting).await;
				unreachable!("ada's never answers");
			},
			async {
				while woken.load(Ordering::SeqCst) == 0 {
					async_ext::yield_now().await;
				}
				let ben = ask("ben").await;
				host.run_wakes().await.unwrap();
				count(&ben).await.xpect_eq(1);
				host.run_wakes().await.unwrap();
				woken.load(Ordering::SeqCst).xpect_eq(1);
			},
		)
		.await;
	}

	/// An action that never answers is given up, nothing it wrote kept and its
	/// partition answering whoever is next.
	#[beet_core::test]
	async fn one_never_answering_is_given_up() {
		let host = PartitionHost::memory("never-answering");
		host.handler_cell()
			.set(
				PartitionHandler::new(async |request: Request| {
					PartitionScope::of(&request)?
						.store()
						.table()
						.put(table_test::NamedRow::new("count", 1))
						.await?;
					core::future::pending::<Result<Response>>().await
				})
				.with_deadline(Duration::from_millis(20)),
			)
			.unwrap();
		let store = TableStore::new(host.client().await.unwrap())
			.partition("ada")
			.unwrap();
		store
			.call(Request::post("/ask"))
			.await
			.unwrap()
			.status()
			.xpect_eq(StatusCode::GATEWAY_TIMEOUT);
		store
			.table::<table_test::NamedRow>()
			.get("count")
			.await
			.unwrap()
			.xpect_none();
	}

	/// A wake that fails keeps none of its writes and is tried again, by
	/// another host over the same files as by this one.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn tries_a_wake_again() {
		let host = waking("failing-wakes", 1);
		let store = TableStore::new(host.client().await.unwrap());
		store.call(Request::post("/ask?wait=0")).await.unwrap();
		let now = Timestamp::now();
		let next = host.run_wakes_by(now).await.unwrap().unwrap();
		next.xpect_eq(now + Wake::RETRY);
		count(&store).await.xpect_eq(1);
		waking("failing-wakes", 0)
			.run_wakes_by(next)
			.await
			.unwrap()
			.xpect_none();
		count(&store).await.xpect_eq(2);
	}

	/// A wake asked for on a machine since lost runs on the next, which
	/// knows of it from the bucket alone.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn wakes_on_another_machine() {
		let bucket = BlobStore::temp();
		let kept =
			|name: &str| waking(name, 0).with_rollup(bucket.clone()).unwrap();
		let first = kept("lost-wakes");
		let ada = TableStore::new(first.client().await.unwrap())
			.partition("ada")
			.unwrap();
		ada.call(Request::post("/ask?wait=0")).await.unwrap();
		ada.kept().await.unwrap();
		let second = kept("found-wakes");
		// bringing the partition back notes its wake once more, so another
		// look finds nothing
		second.run_wakes().await.unwrap();
		second.run_wakes().await.unwrap().xpect_none();
		let found = TableStore::new(second.client().await.unwrap())
			.partition("ada")
			.unwrap();
		count(&found).await.xpect_eq(2);
		// brought back, the first keeps when it is due again too
		found.kept().await.unwrap();
		ada.take().await.unwrap();
		ada.call(Request::post("/ask?wait=0")).await.unwrap();
		first.run_wakes().await.unwrap();
		count(&ada).await.xpect_eq(4);
	}

	/// A wake noted and never landed, a host stopped between the two, costs
	/// one look at its partition.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn forgets_a_wake_that_never_landed() {
		let host = waking("noted-wakes", 0);
		host.note_wake(None, Timestamp::now()).await.unwrap();
		host.run_wakes().await.unwrap().xpect_none();
		host.times
			.table::<WakeTime>()
			.get_all()
			.await
			.unwrap()
			.is_empty()
			.xpect_true();
	}

	/// The suite through the protocol, the host answering in process.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn suite() {
		let host = PartitionHost::memory("suite-host");
		table_test::run(TableStore::new(host.client().await.unwrap())).await;
	}

	/// Documents over the wire, each folder of them a partition of the host:
	/// what a Durable Object holds.
	#[cfg(feature = "postcard")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn documents() {
		let host = PartitionHost::memory("documents-host");
		crate::store::document::doc_test::run_all(DocStore::new(
			TableDocStore::new(
				TableStore::new(host.client().await.unwrap()),
				DocBlobs::Store(BlobStore::temp()),
			)
			.with_partition(DocPartition::Child),
		))
		.await;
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
