//! [`FaultyTableStore`]: tables failing the operations a test names.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::AtomicU8;
use core::sync::atomic::AtomicUsize;
use core::sync::atomic::Ordering;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::PoisonError;

/// Tables failing the operations they are told to and serving the rest from
/// the provider they wrap, counting every call: for a test proving a caller
/// reports a failing backend, survives one, or never replays a write.
///
/// Its faults are shared by every clone, so a test can break a store a
/// runtime already holds and mend it again.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let faulty = FaultyTableStore::new(InMemoryTableStore::new())
/// 	.with_fault(TableOp::Put, TableFault::Unavailable);
/// let items = TableStore::new(faulty.clone()).table::<TableItem<u32>>();
/// items.put(TableItem::new(1)).await.unwrap_err();
/// faulty.calls(TableOp::Put).xpect_eq(1);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct FaultyTableStore {
	/// The provider every operation without a fault reaches.
	inner: TableStore,
	/// Each operation's fault, `0` for none, else a [`TableFault`] plus one.
	faults: Arc<[AtomicU8; TableOp::COUNT]>,
	/// How many times each operation was called, failed or not.
	calls: Arc<[AtomicUsize; TableOp::COUNT]>,
	/// How many calls of each operation its fault spares, counted from its
	/// first call.
	spared: Arc<[AtomicUsize; TableOp::COUNT]>,
	/// What a read or a batch passes through, see
	/// [`hold`](FaultyTableStore::hold).
	gate: Arc<async_lock::RwLock<()>>,
	/// The writes left before the machine stops, see
	/// [`stop_after`](FaultyTableStore::stop_after).
	writes_left: Arc<AtomicUsize>,
	/// Whether a read lets others go first, see
	/// [`yielding`](FaultyTableStore::yielding).
	yields: Arc<AtomicBool>,
	/// What comes between the checks and the landing of each coming write,
	/// see [`race`](FaultyTableStore::race).
	races: Arc<Mutex<VecDeque<SendBoxedFuture<()>>>>,
	/// Whether the next write lands and answers that it failed, see
	/// [`lose_answer`](FaultyTableStore::lose_answer).
	unheard: Arc<AtomicBool>,
	/// What the next [`TableOp::Get`], [`TableOp::Scan`] or
	/// [`TableOp::Apply`] waits on with its answer in hand, see
	/// [`answer_late`](FaultyTableStore::answer_late).
	late: Arc<Mutex<Option<(TableOp, Arc<async_lock::RwLock<()>>)>>>,
}

/// An operation of a [`TableProvider`] a [`FaultyTableStore`] can fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableOp {
	/// [`TableProvider::get_row`].
	Get,
	/// [`TableProvider::put_row`].
	Put,
	/// [`TableProvider::remove_row`].
	Remove,
	/// [`TableProvider::scan_rows`].
	Scan,
	/// [`TableProvider::apply`].
	Apply,
	/// [`TableProvider::expire_rows`].
	Expire,
}

/// How a [`FaultyTableStore`] fails an operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableFault {
	/// The backend cannot be reached, which proves nothing about a write.
	Unavailable,
	/// A [`TableError::Conflict`], which proves a write did not land.
	Conflict,
	/// A [`TableError::Limit`], the write refused as it is however often it
	/// is tried.
	Limit,
}

impl TableOp {
	const COUNT: usize = 6;
}

impl TableFault {
	fn from_code(code: u8) -> Option<Self> {
		match code {
			1 => Some(Self::Unavailable),
			2 => Some(Self::Conflict),
			3 => Some(Self::Limit),
			_ => None,
		}
	}

	fn code(fault: Option<Self>) -> u8 {
		match fault {
			None => 0,
			Some(Self::Unavailable) => 1,
			Some(Self::Conflict) => 2,
			Some(Self::Limit) => 3,
		}
	}
}

impl FaultyTableStore {
	/// The tables of `inner`, failing nothing yet.
	pub fn new(inner: impl TableProvider) -> Self {
		Self::over(TableStore::new(inner))
	}

	/// The tables of a store a test already holds, failing nothing yet.
	pub fn over(inner: TableStore) -> Self {
		Self {
			inner,
			faults: default(),
			calls: default(),
			spared: default(),
			gate: default(),
			writes_left: Arc::new(AtomicUsize::new(usize::MAX)),
			yields: default(),
			races: default(),
			unheard: default(),
			late: default(),
		}
	}

	/// Run `race` between the next write's preconditions being checked and
	/// its landing, which then lands whatever `race` left there, a removal of
	/// what is gone alone refused: a space at a host that ignores
	/// `swapRecord`, for a test of two devices racing there. Each call is of
	/// one write more.
	pub fn race(&self, race: impl 'static + MaybeSend + Future<Output = ()>) {
		self.races
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.push_back(async_ext::assume_send(Box::pin(race)));
	}

	/// Land the next write and fail it, as a backend whose answer never came:
	/// for a test of a caller that may not take a failure for a write that did
	/// not land.
	pub fn lose_answer(&self) { self.unheard.store(true, Ordering::SeqCst); }

	/// Whether a [`race`](Self::race) waits on the next write, or its answer is
	/// to be [lost](Self::lose_answer).
	fn is_racing(&self) -> bool {
		self.unheard.load(Ordering::SeqCst)
			|| !self
				.races
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.is_empty()
	}

	/// `write` landed by itself, a race between.
	fn landing(&self, write: TableWrite) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.land(vec![write]).await })
	}

	/// Land `writes` on the tables beneath, a race between if one waits, and
	/// answer as they did unless that is [lost](Self::lose_answer).
	async fn land(&self, writes: Vec<TableWrite>) -> Result {
		self.land_raced(writes).await?;
		match self.unheard.swap(false, Ordering::SeqCst) {
			true => bevybail!("faulty tables: the answer was lost"),
			false => OK,
		}
	}

	async fn land_raced(&self, writes: Vec<TableWrite>) -> Result {
		let race = self
			.races
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.pop_front();
		let Some(race) = race else {
			return self.inner.apply(writes).await;
		};
		let found = async |write: &TableWrite| {
			self.inner
				.provider()
				.get_row(write.table(), write.key())
				.await?
				.map(|row| row.cid().clone())
				.xok::<BevyError>()
		};
		for write in &writes {
			TableError::check(
				write.precondition(),
				&write.table().name,
				write.key(),
				found(write).await?.as_ref(),
			)?;
		}
		race.await;
		let mut landing = Vec::new();
		for mut write in writes {
			let now = found(&write).await?;
			match &mut write {
				// a create is one step anywhere
				TableWrite::Put {
					precondition: Precondition::Absent,
					..
				} => {}
				TableWrite::Put { precondition, .. } => {
					*precondition = Precondition::Any
				}
				TableWrite::Remove { precondition, .. } => {
					if let Some(now) = now {
						*precondition = Precondition::Matches(now);
					}
				}
			}
			landing.push(write);
		}
		self.inner.apply(landing).await
	}

	/// Let whatever else runs take a step before each read is served and
	/// after: for a test landing one caller's write between another's reads,
	/// or between its read and the write it makes from it.
	pub fn yielding(self) -> Self {
		self.yields.store(true, Ordering::SeqCst);
		self
	}

	/// Land `writes` more puts, removals and batches, then fail every
	/// operation, reads among them, as a machine stopped there would: for a
	/// test stopping a caller at each step it takes.
	pub fn stop_after(self, writes: usize) -> Self {
		self.writes_left.store(writes, Ordering::SeqCst);
		self
	}

	/// Whether [`stop_after`](Self::stop_after)'s writes are spent.
	pub fn is_stopped(&self) -> bool {
		self.writes_left.load(Ordering::SeqCst) == 0
	}

	/// Fail `op` with `fault` from now on.
	pub fn with_fault(self, op: TableOp, fault: TableFault) -> Self {
		self.set_fault(op, Some(fault));
		self
	}

	/// Serve the first `calls` calls of `op`, then fail it with `fault`: for
	/// a test interrupting a caller part way.
	pub fn with_fault_after(
		self,
		op: TableOp,
		calls: usize,
		fault: TableFault,
	) -> Self {
		self.set_fault(op, Some(fault));
		self.spared[op as usize].store(calls, Ordering::SeqCst);
		self
	}

	/// Fail `op` with `fault` from now on, `None` to serve it again, in
	/// every clone.
	pub fn set_fault(&self, op: TableOp, fault: Option<TableFault>) {
		self.faults[op as usize]
			.store(TableFault::code(fault), Ordering::SeqCst);
		self.spared[op as usize].store(0, Ordering::SeqCst);
	}

	/// Keep every [`TableOp::Get`], [`TableOp::Scan`] of a table's rows and
	/// [`TableOp::Apply`] waiting until the guard drops, in every clone: for a test acting while a read or a write
	/// is in flight.
	///
	/// # Panics
	/// Panics while one is already in flight.
	pub fn hold(&self) -> async_lock::RwLockWriteGuardArc<()> {
		self.gate.try_write_arc().expect("the store is in use")
	}

	/// Serve the next `op` at once, a [`TableOp::Get`], [`TableOp::Scan`] or
	/// [`TableOp::Apply`], past any [`hold`](Self::hold), and keep its answer
	/// until the guard drops: for a test of a read a write landed after, or of
	/// a write read before its writer hears it landed.
	///
	/// # Panics
	/// Panics on any other `op`, which is never answered late.
	pub fn answer_late(
		&self,
		op: TableOp,
	) -> async_lock::RwLockWriteGuardArc<()> {
		assert!(
			matches!(op, TableOp::Get | TableOp::Scan | TableOp::Apply),
			"{op:?} is never answered late"
		);
		let gate = Arc::new(async_lock::RwLock::new(()));
		let held = gate.try_write_arc().expect("the gate is new");
		self.late
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.replace((op, gate));
		held
	}

	/// What a call of `op` keeps its answer until, where it is the one
	/// [`answer_late`](Self::answer_late) named.
	fn take_late(&self, op: TableOp) -> Option<Arc<async_lock::RwLock<()>>> {
		self.late
			.lock()
			.unwrap_or_else(PoisonError::into_inner)
			.take_if(|(late, _)| *late == op)
			.map(|(_, gate)| gate)
	}

	/// Answer `read` once the [`gate`](Self::hold) is open, giving way on each
	/// side of it where this is [`yielding`](Self::yielding).
	async fn serve_read<O>(&self, read: impl Future<Output = O>) -> O {
		let give_way = async || {
			if self.yields.load(Ordering::SeqCst) {
				futures_lite::future::yield_now().await;
			}
		};
		give_way().await;
		self.gate.read().await;
		let answer = read.await;
		give_way().await;
		answer
	}

	/// How many times `op` was called, failed or not.
	pub fn calls(&self, op: TableOp) -> usize {
		self.calls[op as usize].load(Ordering::SeqCst)
	}

	/// Count a call of `op`, answering its failure, if it has one, as a
	/// conflict at `key` of `table` or the backend unreachable.
	fn call(&self, op: TableOp, table: &str, key: &str) -> Option<BevyError> {
		if self.is_stopped() {
			return bevyhow!("faulty tables: the machine stopped").xsome();
		}
		if matches!(op, TableOp::Put | TableOp::Remove | TableOp::Apply)
			&& self.writes_left.load(Ordering::SeqCst) != usize::MAX
		{
			self.writes_left.fetch_sub(1, Ordering::SeqCst);
		}
		let called = self.calls[op as usize].fetch_add(1, Ordering::SeqCst);
		if called < self.spared[op as usize].load(Ordering::SeqCst) {
			return None;
		}
		let code = self.faults[op as usize].load(Ordering::SeqCst);
		Some(match TableFault::from_code(code)? {
			TableFault::Unavailable => {
				bevyhow!("faulty tables: {op:?} unavailable")
			}
			TableFault::Conflict => TableError::Conflict {
				table: table.into(),
				key: key.into(),
				expected: Precondition::Any,
				found: Some(Cid::raw(b"elsewhere")),
			}
			.into(),
			TableFault::Limit => TableError::Limit {
				backend: self.describe().into(),
				what: "records".into(),
				limit: 0,
				found: 1,
			}
			.into(),
		})
	}
}

impl StoreBackend for FaultyTableStore {
	fn id(&self) -> &'static str { "faulty" }
	fn describe(&self) -> String {
		format!("faulty tables over {}", self.inner.describe())
	}
	fn region(&self) -> Option<String> { None }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.inner.provider().store_exists()
	}
	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.inner.provider().store_create()
	}
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.inner.provider().store_remove()
	}
}

/// Answer `err` as the future an operation returns.
fn fail<T: 'static + Send>(err: BevyError) -> SendBoxedFuture<Result<T>> {
	Box::pin(async move { Err(err) })
}

impl TableProvider for FaultyTableStore {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}
	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		Ok(Box::new(Self {
			inner: TableStore::from_box(self.inner.provider().partition(id)?),
			faults: self.faults.clone(),
			calls: self.calls.clone(),
			spared: self.spared.clone(),
			gate: self.gate.clone(),
			writes_left: self.writes_left.clone(),
			yields: self.yields.clone(),
			races: self.races.clone(),
			unheard: self.unheard.clone(),
			late: self.late.clone(),
		}))
	}
	fn supports(&self, capability: Capability) -> bool {
		self.inner.supports(capability)
	}
	fn kept(&self) -> SendBoxedFuture<Result> { self.inner.provider().kept() }
	fn compact(&self) -> SendBoxedFuture<Result> {
		self.inner.provider().compact()
	}
	fn take(&self) -> SendBoxedFuture<Result> { self.inner.provider().take() }
	fn is_records_only(&self) -> bool { self.inner.is_records_only() }
	fn keeps_runtime_records(&self) -> bool {
		self.inner.keeps_runtime_records()
	}

	fn write_log(&self) -> Option<Box<dyn TableWriteLog>> {
		self.inner.write_log()
	}
	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		match self.call(TableOp::Get, &table.name, key) {
			Some(err) => fail(err),
			None => {
				let (this, table, key) =
					(self.clone(), table.clone(), key.clone());
				let late = self.take_late(TableOp::Get);
				Box::pin(async move {
					let read = this.inner.provider().get_row(&table, &key);
					let Some(late) = late else {
						return this.serve_read(read).await;
					};
					let answer = read.await;
					late.read().await;
					answer
				})
			}
		}
	}
	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		match self.call(TableOp::Put, &table.name, row.key()) {
			Some(err) => fail(err),
			None if !self.is_racing() => {
				self.inner.provider().put_row(table, row, precondition)
			}
			None => {
				let write = TableWrite::Put {
					table: table.clone(),
					row,
					precondition,
				};
				self.landing(write)
			}
		}
	}
	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		match self.call(TableOp::Remove, &table.name, key) {
			Some(err) => fail(err),
			None if !self.is_racing() => {
				self.inner.provider().remove_row(table, key, precondition)
			}
			None => {
				let write = TableWrite::Remove {
					table: table.clone(),
					key: key.clone(),
					precondition,
				};
				self.landing(write)
			}
		}
	}
	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		match self.call(TableOp::Scan, "", "") {
			Some(err) => fail(err),
			None => self.inner.provider().tables(),
		}
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		match self.call(TableOp::Scan, &table.name, "") {
			Some(err) => fail(err),
			None => {
				let (this, table) = (self.clone(), table.clone());
				let late = self.take_late(TableOp::Scan);
				Box::pin(async move {
					let read = this.inner.provider().scan_rows(&table, scan);
					let Some(late) = late else {
						return this.serve_read(read).await;
					};
					let answer = read.await;
					late.read().await;
					answer
				})
			}
		}
	}
	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let (table, key) = writes
			.first()
			.map(|write| (write.table().name.clone(), write.key().to_string()))
			.unwrap_or_default();
		match self.call(TableOp::Apply, &table, &key) {
			Some(err) => fail(err),
			None => {
				let this = self.clone();
				let late = self.take_late(TableOp::Apply);
				Box::pin(async move {
					let Some(late) = late else {
						this.gate.read().await;
						return this.land(writes).await;
					};
					let answer = this.land(writes).await;
					late.read().await;
					answer
				})
			}
		}
	}
	fn expire_rows(
		&self,
		table: &TableSpec,
		keys: Vec<TableKey>,
	) -> SendBoxedFuture<Result> {
		match self.call(TableOp::Expire, &table.name, "") {
			Some(err) => fail(err),
			None => self.inner.provider().expire_rows(table, keys),
		}
	}
	fn holds_blob(&self, event: &BlobEvent) -> bool {
		self.inner.holds_blob(event)
	}
	fn watch_paths(&self) -> Vec<AbsPath> { self.inner.watch_paths() }
	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		match self.call(TableOp::Scan, &table.name, "") {
			Some(err) => fail(err),
			None => self.inner.provider().scan_index(table, index, scan),
		}
	}
}
