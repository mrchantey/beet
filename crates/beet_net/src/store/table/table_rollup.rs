//! [`TableRollup`]: every change to a partition shipped to a bucket.
use crate::prelude::*;
use alloc::sync::Arc;
use alloc::sync::Weak;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::PoisonError;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::AtomicU64;
use core::sync::atomic::Ordering;
use serde::Deserialize;
use serde::Serialize;

/// Table stores whose every change is shipped to a bucket, so a partition
/// outlives the machine holding it: the way Litestream and `celld` keep a
/// SQLite database in object storage, by row and not by page, since a Durable
/// Object lets nobody read its pages and one format then moves a partition
/// between a machine and an object.
///
/// Each partition is its own rollup. Every batch lands beside a copy of its
/// writes in one transaction, numbered; the copies are shipped together as a
/// segment within a second, or at once for a caller waiting on
/// [`kept`](TableStore::kept), then removed. Segments merge as they gather,
/// and a base, every row there is, stands for them after a day, which is when
/// a removed row leaves the bucket ([`compact`](TableStore::compact) makes one
/// now). Each is in parts of a megabyte, its rows in order, so none is ever
/// held whole: a partition may be larger than the memory of whatever keeps or
/// restores it, and a base cut short goes on from its last part.
///
/// ## One owner
/// A partition is written by one machine, which the bucket decides: opening a
/// partition this database never held takes it, by a conditional write, and
/// restores what is in the bucket, so a new machine needs only the bucket. The
/// machine it was taken from learns so before it next calls anything kept, and
/// takes no more writes ([`RollupLost`]); [`TableStore::take`] brings
/// the partition back.
///
/// A database can also come back older than its rollup, its disk restored from
/// a snapshot or its power lost: each process compares the two as it opens a
/// partition, so it needs the bucket in reach then, and where the bucket is
/// ahead what is there replaces what is here, in a new epoch.
///
/// ## What a dead machine loses
/// The last second of writes, none of which were called kept.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let bucket = BlobStore::temp();
/// let machine = |name: &str| {
/// 	let tables = TableStore::new(SqliteStore::memory(name));
/// 	TableRollup::new(tables, bucket.clone())
/// };
/// let first = machine("first-machine")?.store();
/// first.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
/// first.kept().await?;
/// // the first is lost, and another carries on
/// let second = machine("second-machine")?.store();
/// second.table::<TableItem<u32>>().get_all().await?.len().xpect_eq(1);
/// // the first wakes, and can no longer add to what it lost
/// first.table::<TableItem<u32>>().push(TableItem::new(8)).await?;
/// first.kept().await.unwrap_err();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct TableRollup {
	/// The stores whose partitions are kept.
	tables: TableStore,
	/// Where they are kept.
	bucket: BlobStore,
	/// Whether a write is shipped within a second unasked.
	unasked: bool,
	/// The declaration's own partition.
	own: Arc<KeptPartition>,
	/// Each other partition opened.
	partitions: Arc<Mutex<HashMap<PartitionId, Arc<KeptPartition>>>>,
}

impl TableRollup {
	/// The partitions of `tables`, each kept in `bucket`.
	///
	/// ## Errors
	/// Errors naming the one at fault when `tables` cannot land a batch
	/// whole, or `bucket` has no conditional writes to decide an owner with.
	pub fn new(tables: TableStore, bucket: BlobStore) -> Result<Self> {
		if !tables.supports(Capability::AtomicApply) {
			return Err(TableError::unsupported(
				tables.provider(),
				Capability::AtomicApply,
			)
			.into());
		}
		if !bucket.conditional_writes() {
			bevybail!(
				"`{}` cannot keep a rollup: it has no conditional writes, which \
				 decide the one machine that may write a partition",
				bucket.describe()
			);
		}
		Self {
			own: KeptPartition::new(None, tables.clone(), &bucket, true)?,
			tables,
			bucket,
			unasked: true,
			partitions: default(),
		}
		.xok()
	}

	/// The one partition `id`, whose tables are `tables`, for whatever hosts it
	/// alone and has a clock of its own, ie a Durable Object: shipped only for
	/// a caller asking ([`TableStore::kept`], [`TableStore::compact`]).
	pub fn of_partition(
		id: Option<PartitionId>,
		tables: TableStore,
		bucket: BlobStore,
	) -> Result<Self> {
		let mut rollup = Self::new(tables, bucket)?;
		rollup.unasked = false;
		rollup.own = KeptPartition::new(
			id,
			rollup.tables.clone(),
			&rollup.bucket,
			false,
		)?;
		rollup.xok()
	}

	/// Whether the declaration's own partition has landed anything not yet in
	/// the bucket.
	pub async fn is_waiting(&self) -> Result<bool> {
		self.own
			.batches()
			.scan(Scan::default().limit(1))
			.await?
			.rows
			.is_empty()
			.xmap(|empty| !empty)
			.xok()
	}

	/// The declaration's own partition, and through it every other.
	pub fn store(&self) -> TableStore {
		TableStore::new(LayeredTables(RollupLayer {
			partition: self.own.clone(),
			rollup: self.clone(),
		}))
	}

	/// The partition `id`, opened once however many ask.
	fn partition(&self, id: PartitionId) -> Result<Arc<KeptPartition>> {
		let mut partitions = self
			.partitions
			.lock()
			.unwrap_or_else(PoisonError::into_inner);
		if let Some(partition) = partitions.get(&id) {
			return partition.clone().xok();
		}
		let partition = KeptPartition::new(
			Some(id.clone()),
			self.tables.partition(id.as_str())?,
			&self.bucket,
			self.unasked,
		)?;
		partitions.insert(id, partition.clone());
		partition.xok()
	}
}

/// One partition of a [`TableRollup`], as a layer over its tables.
#[derive(Clone)]
struct RollupLayer {
	rollup: TableRollup,
	partition: Arc<KeptPartition>,
}

impl TableLayer for RollupLayer {
	fn inner(&self) -> &TableStore { &self.partition.tables }
	fn partition(&self, id: &PartitionId) -> Result<Self> {
		let id = match &self.partition.id {
			Some(parent) => parent.join(id),
			None => id.clone(),
		};
		Self {
			partition: self.rollup.partition(id)?,
			rollup: self.rollup.clone(),
		}
		.xok()
	}
	fn ready(&self) -> SendBoxedFuture<Result> {
		let partition = self.partition.clone();
		Box::pin(async move { partition.opened().await.map(|_| ()) })
	}
	fn land(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let partition = self.partition.clone();
		Box::pin(async move { partition.land(writes).await })
	}
	fn kept(&self) -> SendBoxedFuture<Result> {
		let partition = self.partition.clone();
		Box::pin(async move { partition.kept().await })
	}
	fn compact(&self) -> SendBoxedFuture<Result> {
		let partition = self.partition.clone();
		Box::pin(async move { partition.compact().await })
	}
	fn take(&self) -> SendBoxedFuture<Result> {
		let partition = self.partition.clone();
		Box::pin(async move { partition.take().await })
	}
	/// The partition leaves the bucket too, and every one nested in it: here
	/// first, so a removal cut short leaves a partition the bucket restores
	/// rather than one it lost.
	fn remove(&self) -> SendBoxedFuture<Result> {
		let (rollup, partition) = (self.rollup.clone(), self.partition.clone());
		Box::pin(async move {
			let nested = rollup
				.partitions
				.lock()
				.unwrap_or_else(PoisonError::into_inner)
				.values()
				.filter(|other| match (&partition.id, &other.id) {
					(Some(id), Some(other)) => {
						other != id && other.is_within(id)
					}
					(None, _) => true,
					(_, None) => false,
				})
				.cloned()
				.collect::<Vec<_>>();
			let _shipping = partition.shipping.lock().await;
			let mut landing = partition.landing.lock().await;
			if partition.tables.store_exists().await? {
				partition.tables.store_remove().await?;
			}
			let folder = RollupFolder::partition_folder(partition.id.as_ref())?;
			rollup.bucket.remove_folder(&folder).await?;
			partition.forget(&mut landing);
			for other in nested {
				let _shipping = other.shipping.lock().await;
				let mut landing = other.landing.lock().await;
				other.forget(&mut landing);
			}
			OK
		})
	}
	fn hides(&self, name: &str) -> bool {
		[RollupState::TABLE, RollupBatch::TABLE].contains(&name)
	}
}

/// What a database knows of its own place in a rollup, one row beside the
/// rows it is of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct RollupState {
	/// The epoch it writes in.
	owner: RollupOwner,
	/// The last batch landed.
	seq: u64,
	/// How far its rows and the rollup agree.
	phase: RollupPhase,
}

/// How far a partition got in joining its rollup, so a machine stopped amid
/// it carries on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum RollupPhase {
	/// Each holds what the other does, but for batches waiting to be shipped.
	Joined,
	/// Rows are still arriving from the bucket, so are not to be read.
	Restoring,
	/// Rows from before there was a rollup are becoming its first base.
	Adopting,
}

impl RollupState {
	const TABLE: &'static str = "rollup_state";
	const KEY: &'static str = "state";
}

impl TableStoreRow for RollupState {
	fn table_name() -> SmolStr { Self::TABLE.into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

/// A batch landed and not yet shipped, in parts small enough for a row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct RollupBatch {
	/// The batch's number.
	seq: u64,
	/// Which part this is, from zero.
	part: u32,
	/// How many there are.
	parts: u32,
	/// The part of the writes' json.
	text: String,
}

impl RollupBatch {
	const TABLE: &'static str = "rollup_batches";
	/// The most text in a row, under the two megabytes a Durable Object
	/// takes even where json escapes it.
	const PART: usize = 512 * 1024;

	/// The rows holding the batch `seq` of `writes`.
	fn split(seq: u64, writes: &[TableWrite]) -> Result<Vec<Self>> {
		let text = String::from_utf8(MediaType::Json.serialize(&writes)?)?;
		let mut texts = Vec::new();
		let mut rest = text.as_str();
		while !rest.is_empty() {
			let mut end = rest.len().min(Self::PART);
			while !rest.is_char_boundary(end) {
				end -= 1;
			}
			let (text, after) = rest.split_at(end);
			texts.push(text.to_string());
			rest = after;
		}
		let parts = texts.len() as u32;
		texts
			.into_iter()
			.enumerate()
			.map(|(part, text)| Self {
				seq,
				part: part as u32,
				parts,
				text,
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// The key every part of the batches up to `seq` sorts before.
	fn after(seq: u64) -> TableKey { format!("{:020}", seq + 1).into() }
}

impl TableStoreRow for RollupBatch {
	fn table_name() -> SmolStr { Self::TABLE.into() }
	fn key(&self) -> TableKey {
		format!("{:020}/{:06}", self.seq, self.part).into()
	}
}

/// One partition and its rollup.
struct KeptPartition {
	/// This, for the task shipping what lands.
	this: Weak<Self>,
	/// The partition, `None` the declaration's own.
	id: Option<PartitionId>,
	/// Its tables, beneath the rollup.
	tables: TableStore,
	/// Its place in the bucket.
	folder: RollupFolder,
	/// Whether what lands is shipped within a second unasked.
	unasked: bool,
	/// Where the next batch lands, `None` until opened. Held while one does.
	landing: async_lock::Mutex<Option<Landing>>,
	/// What the epoch's folder holds, `None` until read. Held while anything
	/// is shipped, and taken before [`landing`](Self::landing) by whoever
	/// takes both.
	shipping: async_lock::Mutex<Option<Shipping>>,
	/// The last batch known to be in the bucket, and this machine's to put
	/// there.
	shipped: AtomicU64,
	/// Whether another machine was found to have the partition.
	lost: AtomicBool,
	/// Whether a task is waiting to ship what landed.
	nudged: AtomicBool,
	/// Whether this process found the database no older than its rollup.
	compared: AtomicBool,
}

/// What an owner has shipped.
struct Shipping {
	owner: RollupOwner,
	held: RollupEpoch,
}

/// The [`RollupState`] as stored.
#[derive(Clone)]
struct Landing {
	state: RollupState,
	cid: Cid,
}

impl KeptPartition {
	/// How long what lands waits for what lands after it.
	const SOON: Duration = Duration::from_secs(1);
	/// How long after a shipment failed it is tried again.
	const RETRY: Duration = Duration::from_secs(5);
	/// How many segments of a level are merged into one of the next.
	const FAN: usize = 16;
	/// The most batches' text shipped as one segment.
	const SEGMENT: usize = 4 * 1024 * 1024;
	/// The oldest a base grows before another stands for it and what
	/// followed.
	const BASE_AGE: Duration = Duration::from_secs(24 * 60 * 60);

	fn new(
		id: Option<PartitionId>,
		tables: TableStore,
		bucket: &BlobStore,
		unasked: bool,
	) -> Result<Arc<Self>> {
		let folder = RollupFolder::new(bucket, id.as_ref())?;
		Arc::new_cyclic(|this| Self {
			this: this.clone(),
			id,
			tables,
			folder,
			unasked,
			landing: default(),
			shipping: default(),
			shipped: default(),
			lost: default(),
			nudged: default(),
			compared: default(),
		})
		.xok()
	}

	fn state(&self) -> Table<RollupState> { self.tables.table() }
	fn batches(&self) -> Table<RollupBatch> { self.tables.table() }

	/// Where the partition stands, opened if it was not.
	async fn opened(&self) -> Result<Landing> {
		let mut landing = self.landing.lock().await;
		self.open_in(&mut landing).await
	}

	async fn open_in(&self, landing: &mut Option<Landing>) -> Result<Landing> {
		match landing {
			Some(landing) => landing.clone().xok(),
			None => landing.insert(self.open().await?).clone().xok(),
		}
	}

	/// Where the partition stands now, another process of this machine
	/// perhaps having landed more.
	async fn current(&self) -> Result<RollupState> {
		let mut landing = self.landing.lock().await;
		let known = self.open_in(&mut landing).await?.state;
		*landing = None;
		let state = self.open_in(&mut landing).await?.state;
		if state.owner != known.owner {
			// that process took the partition back
			self.lost.store(false, Ordering::SeqCst);
		}
		state.xok()
	}

	/// Whether the rollup holds batches of `state`'s epoch this database does
	/// not, which only a machine that came back older than it was finds.
	async fn is_behind(&self, state: &RollupState) -> Result<bool> {
		let shipped = self.folder.epoch(&state.owner.name()).await?.seq();
		// read after the bucket was, another process perhaps shipping
		// meanwhile what it had landed
		let landed = self
			.state()
			.get(RollupState::KEY)
			.await?
			.map_or(0, |state| state.seq);
		Ok(shipped > landed && self.folder.is_owner(&state.owner).await?)
	}

	/// What this database holds of the partition, or once it holds nothing or
	/// less than the bucket, the partition taken from the bucket. Who may
	/// write a partition already here is not asked: it is before anything is
	/// called kept.
	async fn open(&self) -> Result<Landing> {
		let mut adopted = None;
		match self.state().get_with_cid(RollupState::KEY).await? {
			Some((state, cid)) if state.phase == RollupPhase::Joined => {
				if self.compared.load(Ordering::SeqCst)
					|| !self.is_behind(&state).await?
				{
					self.compared.store(true, Ordering::SeqCst);
					return Landing { state, cid }.xok();
				}
				warn!(
					"the partition `{}` in {} is older than its rollup, which \
					 replaces it",
					self.name(),
					self.tables.describe()
				);
				self.erase().await?;
			}
			Some((state, _)) if state.phase == RollupPhase::Adopting => {
				adopted = Some(state.owner);
			}
			Some(_) => self.erase().await?,
			None => {}
		}
		let holder = || -> SmolStr {
			format!("{:016x}", FastRandom::default().random::<u64>()).into()
		};
		let (owner, seq) = match adopted {
			// still this machine's, so a base cut short is made again
			Some(owner) if self.folder.is_owner(&owner).await? => {
				self.adopt(&owner).await?;
				(owner, 0)
			}
			_ => {
				let bare = self.tables.tables().await?.is_empty();
				let epochs = self
					.folder
					.owner()
					.await?
					.map(|(owner, _)| owner.epochs())
					.unwrap_or_default();
				let held = self.folder.first_held(epochs).await?;
				if !bare && held.is_some() {
					bevybail!(
						"the partition `{}` has rows in {} and a rollup of \
						 others in {}: remove one, or take the rollup's with \
						 `TableStore::take`",
						self.name(),
						self.tables.describe(),
						self.folder.describe()
					);
				}
				let owner = self.folder.claim(holder()).await?;
				// read once it is claimed, so nothing more is added to it
				let held = self.folder.first_held(owner.after.clone());
				let seq = match held.await? {
					Some((epoch, held)) => {
						self.restore(&owner, &epoch, held).await?
					}
					None if bare => 0,
					None => {
						self.adopt(&owner).await?;
						0
					}
				};
				(owner, seq)
			}
		};
		if !self.folder.is_owner(&owner).await? {
			return Err(self.lost_to(&owner));
		}
		self.lost.store(false, Ordering::SeqCst);
		self.shipped.store(seq, Ordering::SeqCst);
		self.compared.store(true, Ordering::SeqCst);
		let state = RollupState {
			owner,
			seq,
			phase: RollupPhase::Joined,
		};
		self.state().put(state.clone()).await?;
		let cid = state.clone().into_row()?.cid()?;
		Landing { state, cid }.xok()
	}

	/// Make the rows already here the first base of a rollup that has none.
	async fn adopt(&self, owner: &RollupOwner) -> Result {
		self.state()
			.put(RollupState {
				owner: owner.clone(),
				seq: 0,
				phase: RollupPhase::Adopting,
			})
			.await?;
		let mut names = self.tables.tables().await?;
		names.sort();
		let mut writer = self.folder.write(&owner.name(), RollupSpan::Base {
			seq: 0,
			made: Timestamp::now(),
		});
		for name in names {
			if name == RollupState::TABLE {
				continue;
			}
			let table = TableSpec::new(name);
			let mut scan = Scan::default().limit(TableCopy::BATCH);
			loop {
				let page =
					self.tables.scan(table.clone(), scan.clone()).await?;
				for row in page.rows {
					writer
						.push(TableWrite::Put {
							table: table.clone(),
							row,
							precondition: Precondition::Any,
						})
						.await?;
				}
				match page.cursor {
					Some(cursor) => scan.cursor = Some(cursor),
					None => break,
				}
			}
		}
		writer.finish().await?;
		OK
	}

	/// Bring back the partition as `held` of `epoch` leaves it, a base of
	/// `owner`'s before anything is written after it, answering its last
	/// batch.
	async fn restore(
		&self,
		owner: &RollupOwner,
		epoch: &EpochName,
		mut held: RollupEpoch,
	) -> Result<u64> {
		let seq = held.seq();
		self.state()
			.put(RollupState {
				owner: owner.clone(),
				seq,
				phase: RollupPhase::Restoring,
			})
			.await?;
		let own = owner.name();
		let base = self.folder.rebase(epoch, &mut held, &own).await?;
		let mut rows = self.folder.read(&own, &RollupEpoch {
			base: Some(base),
			..default()
		});
		loop {
			let page = rows.page(TableCopy::BATCH).await?;
			if page.is_empty() {
				return seq.xok();
			}
			self.tables.apply(page).await?;
		}
	}

	/// Remove every row held here, the state saying so until the last is
	/// gone: one stopped amid this is erased again, never read as whole.
	async fn erase(&self) -> Result {
		if let Some(state) = self.state().get(RollupState::KEY).await? {
			self.state()
				.put(RollupState {
					phase: RollupPhase::Restoring,
					..state
				})
				.await?;
		}
		let mut tables = self.tables.tables().await?;
		tables.sort_by_key(|name| name == RollupState::TABLE);
		for name in tables {
			let table = TableSpec::new(name);
			loop {
				let page = self
					.tables
					.scan(
						table.clone(),
						Scan::default().limit(TableCopy::BATCH),
					)
					.await?;
				if page.rows.is_empty() {
					break;
				}
				self.tables
					.apply(
						page.rows
							.iter()
							.map(|row| TableWrite::Remove {
								table: table.clone(),
								key: row.key().clone(),
								precondition: Precondition::Any,
							})
							.collect(),
					)
					.await?;
			}
		}
		OK
	}

	/// Take the partition for this machine whoever has it, replacing what is
	/// held here with what is in the bucket.
	async fn take(&self) -> Result {
		let _shipping = self.shipping.lock().await;
		let mut landing = self.landing.lock().await;
		self.forget(&mut landing);
		self.erase().await?;
		*landing = self.open().await?.xsome();
		OK
	}

	/// Remember nothing of a partition removed.
	fn forget(&self, landing: &mut Option<Landing>) {
		*landing = None;
		self.shipped.store(0, Ordering::SeqCst);
		self.lost.store(false, Ordering::SeqCst);
		self.compared.store(false, Ordering::SeqCst);
	}

	/// Land `writes` beside the copy to ship.
	async fn land(&self, writes: Vec<TableWrite>) -> Result {
		if writes.is_empty() {
			return OK;
		}
		// what is shipped is what the rows became, whatever they had to be
		let copied = writes
			.iter()
			.cloned()
			.map(|write| write.over(Precondition::Any))
			.collect::<Vec<_>>();
		let mut landing = self.landing.lock().await;
		loop {
			let Landing { mut state, cid } = self.open_in(&mut landing).await?;
			if self.lost.load(Ordering::SeqCst) {
				return Err(self.lost_to(&state.owner));
			}
			state.seq += 1;
			let batches = self.batches();
			let mut batch = writes.clone();
			for part in RollupBatch::split(state.seq, &copied)? {
				batch.push(batches.put_write(part, Precondition::Any)?);
			}
			let next = state.clone().into_row()?.cid()?;
			batch.push(
				self.state()
					.put_write(state.clone(), Precondition::Matches(cid))?,
			);
			match self.tables.apply(batch).await {
				Ok(()) => {
					*landing = Landing { state, cid: next }.xsome();
					break;
				}
				// another process of this machine landed one first
				Err(err) if RollupState::is_conflict(&err) => *landing = None,
				Err(err) => return Err(err),
			}
		}
		drop(landing);
		self.nudge(Self::SOON);
		OK
	}

	/// Ship what has landed after `wait`, unless something is waiting to.
	fn nudge(&self, wait: Duration) {
		if !self.unasked || self.nudged.swap(true, Ordering::SeqCst) {
			return;
		}
		// a process with no pool to run it on asks before it calls anything
		// kept, as any does
		if bevy::tasks::IoTaskPool::try_get().is_none() {
			self.nudged.store(false, Ordering::SeqCst);
			return;
		}
		let this = self.this.clone();
		async_ext::spawn(async move {
			time_ext::sleep(wait).await;
			let Some(this) = this.upgrade() else { return };
			this.nudged.store(false, Ordering::SeqCst);
			if let Err(err) = this.kept().await {
				if this.lost.load(Ordering::SeqCst) {
					error!("{err}");
				} else {
					warn!("shipping the partition `{}`: {err}", this.name());
					this.nudge(Self::RETRY);
				}
			}
		})
		.detach();
	}

	/// Wait until everything landed so far is in the bucket, put there while
	/// the partition was this machine's.
	async fn kept(&self) -> Result {
		let target = self.current().await?.seq;
		if self.shipped.load(Ordering::SeqCst) >= target {
			return OK;
		}
		let mut shipping = self.shipping.lock().await;
		// whoever held it may have shipped this too
		if self.shipped.load(Ordering::SeqCst) >= target {
			return OK;
		}
		self.ship(&mut shipping).await
	}

	/// What `owner` has shipped, read from the bucket where `shipping` is not
	/// of it.
	async fn held<'a>(
		&self,
		owner: &RollupOwner,
		shipping: &'a mut Option<Shipping>,
	) -> Result<&'a mut RollupEpoch> {
		if shipping.as_ref().is_none_or(|held| held.owner != *owner) {
			*shipping = Some(Shipping {
				owner: owner.clone(),
				held: self.folder.epoch(&owner.name()).await?,
			});
		}
		shipping
			.as_mut()
			.map(|shipping| &mut shipping.held)
			.ok_or_else(|| bevyhow!("nothing shipped was read"))
	}

	/// Ship every batch waiting, in as many segments as they need.
	async fn ship(&self, shipping: &mut Option<Shipping>) -> Result {
		let state = self.current().await?;
		let owner = &state.owner;
		if self.lost.load(Ordering::SeqCst) {
			return Err(self.lost_to(owner));
		}
		loop {
			let Some((segment, writes)) = self.waiting().await? else {
				// shipped by another process, or before this one
				self.shipped.fetch_max(state.seq, Ordering::SeqCst);
				return OK;
			};
			let held = self.held(owner, shipping).await?;
			let mut writer = self.folder.write(&owner.name(), segment);
			for write in writes.into_writes() {
				writer.push(write).await?;
			}
			let run = writer.finish().await?;
			self.still_owned(owner).await?;
			// put there, and there while the partition was this machine's: so
			// whoever takes it next finds it
			self.shipped.fetch_max(segment.to(), Ordering::SeqCst);
			self.tables
				.expire(
					TableSpec::of::<RollupBatch>(),
					self.batches()
						.scan_stored(
							Scan::default()
								.before(RollupBatch::after(segment.to())),
						)
						.await?
						.into_iter()
						.map(|row| row.key().clone())
						.collect(),
				)
				.await?;
			// another process of this machine shipped some since the folder
			// was read, and what follows a gap is never merged over it
			if segment.from() != held.seq() + 1 {
				*shipping = None;
				continue;
			}
			held.segments.push(run);
			if let Err(err) = self.tidy(owner, held).await {
				// what was shipped stays shipped, the folder read again
				*shipping = None;
				return match self.lost.load(Ordering::SeqCst) {
					true => Err(err),
					false => {
						warn!("merging the rollup of `{}`: {err}", self.name());
						OK
					}
				};
			}
		}
	}

	/// The next batches to ship, as one segment's writes.
	async fn waiting(&self) -> Result<Option<(RollupSpan, MergedWrites)>> {
		let table = self.batches();
		// the first and the last batch
		let mut span: Option<(u64, u64)> = None;
		let mut merged = MergedWrites::default();
		let (mut text, mut size) = (String::new(), 0);
		let mut scan = Scan::default().limit(4);
		loop {
			let page = table.scan(scan.clone()).await?;
			for part in page.rows {
				text.push_str(&part.text);
				if part.part + 1 < part.parts {
					continue;
				}
				size += text.len();
				merged.extend(
					MediaType::Json
						.deserialize::<Vec<TableWrite>>(text.as_bytes())?,
				);
				text.clear();
				span.get_or_insert((part.seq, part.seq)).1 = part.seq;
				if size >= Self::SEGMENT {
					return Self::segment(span, merged).xok();
				}
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return Self::segment(span, merged).xok(),
			}
		}
	}

	/// The segment of the batches `span`, whose writes are `merged`.
	fn segment(
		span: Option<(u64, u64)>,
		merged: MergedWrites,
	) -> Option<(RollupSpan, MergedWrites)> {
		let (from, to) = span?;
		let level = 0;
		Some((RollupSpan::Segment { from, to, level }, merged))
	}

	/// Merge segments that have gathered, and make a base once one is due.
	async fn tidy(
		&self,
		owner: &RollupOwner,
		held: &mut RollupEpoch,
	) -> Result {
		let made = held.made().unwrap_or(owner.since);
		if held.begun.is_some() || Timestamp::now() >= made + Self::BASE_AGE {
			return self.rebase(owner, held).await;
		}
		while held.is_gathered(Self::FAN) {
			self.folder.merge(&owner.name(), held, Self::FAN).await?;
			self.still_owned(owner).await?;
			self.folder.remove(&held.spent).await?;
			held.spent.clear();
		}
		OK
	}

	/// A base in place of everything `held`, or of what one cut short was to
	/// stand for, made of what is in the bucket, so it is of one moment
	/// whatever lands meanwhile.
	async fn rebase(
		&self,
		owner: &RollupOwner,
		held: &mut RollupEpoch,
	) -> Result {
		let epoch = owner.name();
		let base = self.folder.rebase(&epoch, held, &epoch).await?;
		self.still_owned(owner).await?;
		let seq = base.span.to();
		held.begun = None;
		held.segments.retain(|run| run.span.to() > seq);
		if let Some(before) = held.base.replace(base) {
			held.spent.extend(before.paths(&epoch)?);
		}
		self.folder.remove(&held.spent).await?;
		held.spent.clear();
		self.folder.forget_before(owner).await
	}

	/// Ship what is waiting, then make a base of it all where anything has
	/// changed since the last.
	async fn compact(&self) -> Result {
		self.kept().await?;
		let owner = self.opened().await?.state.owner;
		let mut shipping = self.shipping.lock().await;
		let held = self.held(&owner, &mut shipping).await?;
		// again where a base cut short was finished first
		while !held.segments.is_empty() {
			if let Err(err) = self.rebase(&owner, held).await {
				*shipping = None;
				return Err(err);
			}
		}
		OK
	}

	/// The partition is this machine's as of now, else it writes no more.
	async fn still_owned(&self, owner: &RollupOwner) -> Result {
		match self.folder.is_owner(owner).await? {
			true => OK,
			false => {
				self.lost.store(true, Ordering::SeqCst);
				Err(self.lost_to(owner))
			}
		}
	}

	fn lost_to(&self, owner: &RollupOwner) -> BevyError {
		RollupLost {
			partition: self.name(),
			bucket: self.folder.describe().into(),
			epoch: owner.epoch,
		}
		.into()
	}

	fn name(&self) -> SmolStr {
		self.id.as_ref().map_or("/".into(), |id| id.as_str().into())
	}
}

impl RollupState {
	/// Whether `err` is another process of this machine landing a batch
	/// first.
	fn is_conflict(err: &BevyError) -> bool {
		matches!(
			TableError::of(err),
			Some(TableError::Conflict { table, .. }) if table == Self::TABLE
		)
	}
}

#[cfg(all(test, feature = "sqlite"))]
mod test {
	use super::*;
	use table_test::NamedRow;

	/// The tables of the machine `name`, kept in `bucket`.
	fn machine(name: &str, bucket: &BlobStore) -> TableRollup {
		asked(TableStore::new(SqliteStore::memory(name)), bucket)
	}

	/// `tables` kept in `bucket` and shipped only when asked, so a test
	/// decides when.
	fn asked(tables: TableStore, bucket: &BlobStore) -> TableRollup {
		TableRollup::of_partition(None, tables, bucket.clone()).unwrap()
	}

	async fn put(store: &TableStore, key: &str, value: i64) -> Result {
		store
			.table::<NamedRow>()
			.put(NamedRow::new(key, value))
			.await
			.map(|_| ())
	}

	/// Every row of `store`, as `key=value`.
	async fn rows(store: &TableStore) -> String {
		store
			.table::<NamedRow>()
			.get_all()
			.await
			.unwrap()
			.into_iter()
			.map(|row| format!("{}={}", row.key, row.value))
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// The files of the rollup, each by its name alone.
	async fn files(bucket: &BlobStore) -> Vec<String> {
		let mut files = bucket
			.list()
			.await
			.unwrap()
			.into_iter()
			.map(|path| {
				// a holder's name is made up
				path.as_str()
					.split('/')
					.map(|part| match part.split_once('-') {
						Some((epoch, _)) if epoch.len() == 10 => epoch,
						_ => part,
					})
					.collect::<Vec<_>>()
					.join("/")
			})
			.collect::<Vec<_>>();
		files.sort();
		files
	}

	/// Tables kept in a bucket behave as tables do.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn suite() {
		table_test::run(machine("rollup-suite", &BlobStore::temp()).store())
			.await;
	}

	/// Another machine restores every partition as the last left what it
	/// called kept, and the first, woken, adds nothing to it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn outlives_its_machine() {
		let bucket = BlobStore::temp();
		let first = machine("outlived-first", &bucket).store();
		let ada = first.partition("ada").unwrap();
		put(&first, "host", 1).await.unwrap();
		put(&ada, "one", 1).await.unwrap();
		put(&ada, "two", 2).await.unwrap();
		ada.table::<NamedRow>().remove("one").await.unwrap();
		first.kept().await.unwrap();
		ada.kept().await.unwrap();
		// landed, and never called kept
		put(&ada, "three", 3).await.unwrap();

		let second = machine("outlived-second", &bucket).store();
		rows(&second).await.xpect_eq("host=1");
		let restored = second.partition("ada").unwrap();
		rows(&restored).await.xpect_eq("two=2");
		put(&restored, "four", 4).await.unwrap();
		restored.kept().await.unwrap();

		put(&ada, "five", 5).await.unwrap();
		ada.kept()
			.await
			.unwrap_err()
			.downcast_ref::<RollupLost>()
			.unwrap()
			.partition
			.as_str()
			.xpect_eq("ada");
		// told so once, it takes no more
		put(&ada, "six", 6).await.unwrap_err();
		let third = machine("outlived-third", &bucket).store();
		rows(&third.partition("ada").unwrap())
			.await
			.xpect_eq("four=4 two=2");
	}

	/// Two processes of one machine, ie a server and its operator's command,
	/// each ship what is waiting, and neither merges over what the other
	/// shipped.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn shipped_by_two_processes() {
		let bucket = BlobStore::temp();
		let file = SqliteStore::memory("two-processes");
		let process = || asked(TableStore::new(file.clone()), &bucket).store();
		let (server, command) = (process(), process());
		let mut expected = Vec::new();
		for round in 0..3 {
			for (name, tables, times) in [
				("server", &server, KeptPartition::FAN),
				("command", &command, 1),
			] {
				for time in 0..times {
					let key = format!("{name}-{round}-{time:02}");
					put(tables, &key, 1).await.unwrap();
					tables.kept().await.unwrap();
					expected.push(format!("{key}=1"));
				}
			}
		}
		server.compact().await.unwrap();
		expected.sort();
		rows(&machine("two-processes-lost", &bucket).store())
			.await
			.xpect_eq(expected.join(" "));
	}

	/// A database restored from a snapshot, older than what it had called
	/// kept, takes what the bucket holds before anything is written over it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn catches_up_with_its_bucket() {
		let bucket = BlobStore::temp();
		let disk = SqliteStore::memory("caught-up");
		let store = asked(TableStore::new(disk.clone()), &bucket).store();
		put(&store, "one", 1).await.unwrap();
		store.kept().await.unwrap();
		let snapshot = disk.to_bytes().await.unwrap();
		put(&store, "two", 2).await.unwrap();
		store.kept().await.unwrap();

		let restored = TableStore::new(SqliteStore::memory("caught-up-older"));
		TableCopy::new(
			TableStore::new(
				SqliteStore::from_bytes("caught-up-snapshot", snapshot)
					.await
					.unwrap(),
			),
			restored.clone(),
		)
		.run()
		.await
		.unwrap();
		let store = asked(restored, &bucket).store();
		put(&store, "three", 3).await.unwrap();
		store.kept().await.unwrap();
		rows(&store).await.xpect_eq("one=1 three=3 two=2");
		rows(&machine("caught-up-reader", &bucket).store())
			.await
			.xpect_eq("one=1 three=3 two=2");
	}

	/// What another process of this machine landed is not called kept by one
	/// that never heard of it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn keeps_what_another_process_landed() {
		let bucket = BlobStore::temp();
		let file = SqliteStore::memory("landed-by-another");
		let process = || asked(TableStore::new(file.clone()), &bucket).store();
		let (server, command) = (process(), process());
		put(&server, "one", 1).await.unwrap();
		server.kept().await.unwrap();
		put(&command, "two", 2).await.unwrap();
		rows(&server).await.xpect_eq("one=1 two=2");
		server.kept().await.unwrap();
		rows(&machine("landed-by-another-reader", &bucket).store())
			.await
			.xpect_eq("one=1 two=2");
	}

	/// A machine stopped at each step of taking a partition back has all of
	/// it or takes it again.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn stopped_taking_back() {
		for step in 0..8 {
			let bucket = BlobStore::temp();
			let disk = SqliteStore::memory(format!("taking-{step}"));
			let store = asked(TableStore::new(disk.clone()), &bucket).store();
			for value in 0..3 {
				put(&store, &format!("row{value}"), value).await.unwrap();
			}
			store.kept().await.unwrap();
			asked(
				TableStore::new(
					FaultyTableStore::new(disk.clone()).with_fault_after(
						TableOp::Apply,
						step,
						TableFault::Unavailable,
					),
				),
				&bucket,
			)
			.store()
			.take()
			.await
			.ok();
			let again = asked(TableStore::new(disk), &bucket).store();
			rows(&again).await.xpect_eq("row0=0 row1=1 row2=2");
		}
	}

	/// A partition goes to another machine and comes back, each time with
	/// everything since.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn comes_back() {
		let bucket = BlobStore::temp();
		let home = machine("home", &bucket);
		put(&home.store(), "one", 1).await.unwrap();
		home.store().kept().await.unwrap();
		let away = machine("away", &bucket).store();
		put(&away, "two", 2).await.unwrap();
		away.kept().await.unwrap();
		home.store().take().await.unwrap();
		rows(&home.store()).await.xpect_eq("one=1 two=2");
		put(&home.store(), "three", 3).await.unwrap();
		home.store().kept().await.unwrap();
		put(&away, "four", 4).await.unwrap();
		away.kept().await.unwrap_err();
	}

	/// Rows from before there was a rollup are kept as any others, and a
	/// rollup of others is never written over by them.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn adopts_what_was_there() {
		let bucket = BlobStore::temp();
		let before = TableStore::new(SqliteStore::memory("adopted"));
		put(&before, "one", 1).await.unwrap();
		machine("adopted", &bucket).store().kept().await.unwrap();
		rows(&machine("adopted-elsewhere", &bucket).store())
			.await
			.xpect_eq("one=1");
		let other = TableStore::new(SqliteStore::memory("adopted-other"));
		put(&other, "other", 1).await.unwrap();
		machine("adopted-other", &bucket)
			.store()
			.table::<NamedRow>()
			.get_all()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a rollup of others");
	}

	/// Segments merge as they gather, and a base stands for them all, a
	/// removed row gone from the bucket with it.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn gathers_into_a_base() {
		let bucket = BlobStore::temp();
		let store = machine("gathering", &bucket).store();
		for value in 0..KeptPartition::FAN as i64 + 1 {
			put(&store, &format!("row{}", value % 3), value)
				.await
				.unwrap();
			store.kept().await.unwrap();
		}
		files(&bucket).await.xpect_eq(vec![
			"+rollup/0000000001/00000000000000000001-00000000000000000016-1-000000-end.json",
			"+rollup/0000000001/00000000000000000017-00000000000000000017-0-000000-end.json",
			"+rollup/owner.json",
		]);
		rows(&machine("gathering-reader", &bucket).store())
			.await
			.xpect_eq("row0=15 row1=16 row2=14");
		let store = machine("gathering-reader", &bucket).store();
		store.table::<NamedRow>().remove("row0").await.unwrap();
		store.compact().await.unwrap();
		let held = files(&bucket).await;
		held.len().xpect_eq(2);
		held[0]
			.as_str()
			.xpect_starts_with("+rollup/0000000002/base-00000000000000000018-");
		// an unchanged partition needs no other
		store.compact().await.unwrap();
		files(&bucket).await.xpect_eq(held);
		rows(&machine("gathering-last", &bucket).store())
			.await
			.xpect_eq("row1=16 row2=14");
	}

	/// Rows of `size` bytes, `count` of them from `first`.
	async fn fill(store: &TableStore, first: i64, count: i64, size: usize) {
		let text = "x".repeat(size);
		for value in first..first + count {
			put(store, &format!("{value:03}-{text}"), value).await.unwrap();
		}
	}

	/// A partition of many parts is kept, folded and restored with no file
	/// larger than one, each row as it was last written and a removed one in
	/// none.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn kept_in_parts() {
		let bucket = BlobStore::temp();
		let store = machine("in-parts", &bucket).store();
		let size = 100_000;
		fill(&store, 0, 25, size).await;
		store.kept().await.unwrap();
		store.compact().await.unwrap();
		// one written again, one removed, and some after
		let long = "x".repeat(size);
		put(&store, &format!("003-{long}"), 1_003).await.unwrap();
		store
			.table::<NamedRow>()
			.remove(format!("004-{long}"))
			.await
			.unwrap();
		fill(&store, 25, 15, size).await;
		store.kept().await.unwrap();
		for path in bucket.list().await.unwrap() {
			let bytes = bucket.get(&path).await.unwrap().len();
			bytes.xpect_less_or_equal_to(RollupFolder::PART + 2);
		}
		let read = |name: &'static str| {
			let bucket = bucket.clone();
			async move {
				machine(name, &bucket)
					.store()
					.table::<NamedRow>()
					.get_all()
					.await
					.unwrap()
					.into_iter()
					.map(|row| row.value)
					.collect::<Vec<_>>()
			}
		};
		let expected = (0..40)
			.filter(|value| *value != 4)
			.map(|value| if value == 3 { 1_003 } else { value })
			.collect::<Vec<_>>();
		read("in-parts-reader").await.xpect_eq(expected.clone());
		files(&bucket)
			.await
			.iter()
			.filter(|file| file.contains("/base-"))
			.count()
			.xpect_greater_than(3);
		read("in-parts-again").await.xpect_eq(expected);
	}

	/// A base cut short at any of its parts counts for nothing, and is gone on
	/// with from there.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn goes_on_with_a_base_cut_short() {
		let size = 100_000;
		for parts in [1, 4] {
			let bucket = BlobStore::temp();
			let store = machine(&format!("cut-{parts}"), &bucket).store();
			fill(&store, 0, 25, size).await;
			store.kept().await.unwrap();
			let folder = RollupFolder::new(&bucket, None).unwrap();
			let epoch = folder.owner().await.unwrap().unwrap().0.name();
			let mut held = folder.epoch(&epoch).await.unwrap();
			// as a machine stopped after some of its parts leaves it
			let whole = folder.rebase(&epoch, &mut held, &epoch).await.unwrap();
			let paths = whole.paths(&epoch).unwrap();
			paths.len().xpect_eq(5);
			folder.remove(&paths[parts..]).await.unwrap();
			let begun = folder.epoch(&epoch).await.unwrap();
			begun.base.is_none().xpect_true();
			begun.begun.unwrap().parts.xpect_eq(parts as u32);
			let first = bucket
				.with_subfolder(FwdPath::new("+rollup").unwrap())
				.get_versioned(&paths[0])
				.await
				.unwrap()
				.unwrap()
				.1;

			let store = machine(&format!("cut-{parts}"), &bucket).store();
			fill(&store, 25, 1, 1).await;
			store.kept().await.unwrap();
			let based = folder.epoch(&epoch).await.unwrap();
			based.base.xpect_eq(Some(whole));
			based.begun.is_none().xpect_true();
			based.seq().xpect_eq(26);
			bucket
				.with_subfolder(FwdPath::new("+rollup").unwrap())
				.get_versioned(&paths[0])
				.await
				.unwrap()
				.unwrap()
				.1
				.xpect_eq(first);
			machine(&format!("cut-reader-{parts}"), &bucket)
				.store()
				.table::<NamedRow>()
				.get_all()
				.await
				.unwrap()
				.len()
				.xpect_eq(26);
		}
	}

	/// A bucket out of reach refuses what asks to be kept and loses nothing:
	/// what landed is shipped once it is back, by a process started since
	/// too.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn waits_for_its_bucket() {
		let dir = TempDir::new_ws().unwrap();
		let bucket = BlobStore::new(FsStore::new(dir.path().join("bucket")));
		let store = machine("waiting", &bucket).store();
		put(&store, "one", 1).await.unwrap();
		store.kept().await.unwrap();
		fs_ext::rename(
			&dir.path().join("bucket"),
			&dir.path().join("elsewhere"),
		)
		.unwrap();
		put(&store, "two", 2).await.unwrap();
		store.kept().await.unwrap_err();
		fs_ext::remove(dir.path().join("bucket")).ok();
		fs_ext::rename(
			&dir.path().join("elsewhere"),
			&dir.path().join("bucket"),
		)
		.unwrap();
		machine("waiting", &bucket).store().kept().await.unwrap();
		rows(&machine("waiting-reader", &bucket).store())
			.await
			.xpect_eq("one=1 two=2");
	}

	/// A machine stopped at each write to the bucket: what was called kept is
	/// restored, and nothing torn.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn stopped_at_each_step() {
		for step in 0..12 {
			let bucket = BlobStore::temp();
			let store = asked(
				TableStore::new(
					FaultyTableStore::new(SqliteStore::memory(format!(
						"stopped-{step}"
					)))
					.with_fault_after(
						TableOp::Apply,
						step,
						TableFault::Unavailable,
					),
				),
				&bucket,
			)
			.store();
			let mut kept = 0;
			let mut landed = 0;
			for value in 1..=4 {
				if put(&store, "count", value).await.is_err() {
					break;
				}
				landed = value;
				if store.kept().await.is_err() {
					break;
				}
				kept = value;
			}
			let restored =
				machine(&format!("stopped-reader-{step}"), &bucket).store();
			let count = restored
				.table::<NamedRow>()
				.get("count")
				.await
				.unwrap()
				.map_or(0, |row| row.value);
			(kept..=landed).contains(&count).xpect_true();
			// the machine started again carries on or learns it was replaced
			let again = machine(&format!("stopped-{step}"), &bucket).store();
			put(&restored, "count", 9).await.unwrap();
			restored.kept().await.unwrap();
			match again.kept().await {
				Ok(()) => {
					put(&again, "late", 1).await.unwrap();
					again.kept().await.unwrap_err();
				}
				Err(_) => {}
			}
		}
	}

	/// A partition removed leaves the bucket, those nested in it too, and a
	/// new one of its name starts empty.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn removes_its_copies() {
		let bucket = BlobStore::temp();
		let store = machine("removed", &bucket).store();
		let ada = store.partition("ada").unwrap();
		let nested = ada.partition("notes").unwrap();
		let bob = store.partition("bob").unwrap();
		for partition in [&ada, &nested, &bob] {
			put(partition, "one", 1).await.unwrap();
			partition.kept().await.unwrap();
		}
		ada.store_remove().await.unwrap();
		files(&bucket)
			.await
			.iter()
			.any(|file| file.starts_with("ada/"))
			.xpect_false();
		rows(&ada).await.xpect_eq("");
		rows(&nested).await.xpect_eq("");
		rows(&bob).await.xpect_eq("one=1");
		put(&ada, "two", 2).await.unwrap();
		ada.kept().await.unwrap();
		let reader = machine("removed-reader", &bucket).store();
		rows(&reader.partition("ada").unwrap())
			.await
			.xpect_eq("two=2");
	}

	/// A batch larger than a row is shipped whole.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn ships_a_large_batch() {
		let bucket = BlobStore::temp();
		let store = machine("large", &bucket).store();
		let key = "é".repeat(700);
		let table = store.table::<NamedRow>();
		store
			.apply(
				(0..500)
					.map(|value| {
						table.put_write(
							NamedRow::new(format!("{key}{value}"), value),
							Precondition::Any,
						)
					})
					.collect::<Result<_>>()
					.unwrap(),
			)
			.await
			.unwrap();
		store.kept().await.unwrap();
		machine("large-reader", &bucket)
			.store()
			.table::<NamedRow>()
			.get_all()
			.await
			.unwrap()
			.len()
			.xpect_eq(500);
	}

	/// A bucket that cannot decide an owner is refused as it is given.
	#[cfg(feature = "atproto")]
	#[beet_core::test]
	fn refuses_a_bucket_with_no_conditional_writes() {
		let tables = TableStore::new(SqliteStore::memory("refused"));
		TableRollup::new(
			tables,
			BlobStore::new(PdsStore::new(
				Pds::temp(),
				PackageName::parse("todos").unwrap(),
				PackageVariant::Branch(BranchName::MAIN),
			)),
		)
		.err()
		.unwrap()
		.to_string()
		.xpect_contains("no conditional writes");
	}
}
