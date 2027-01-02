//! [`RowBlobs`]: the blobs a partition's rows name, written before the rows
//! naming them and removed once none does.
//!
//! # Why a blob in use is never removed
//!
//! A blob is written before the row naming it, by a writer the sweep may know
//! nothing of, so for a while it looks just like one nobody wants. Age tells
//! the two apart only by guessing how slow a writer may be. A sweep asks the
//! tables instead, by one row ([`BlobSweep`]) naming the blobs it means to
//! remove.
//!
//! - A sweep writes that row and only then reads every other, and removes
//!   those of its blobs that no row it read names.
//! - A writer reads that row, waits where it lists a blob of its own, writes
//!   the blobs missing, then lands its rows in one atomic batch that holds
//!   only while the sweep's row is as it was read.
//!
//! So a writer's rows land before the sweep's row, and the sweep reads them,
//! or after it, and the writer has seen it. A writer may take as long as it
//! likes: one that slept through a sweep is refused, looks again and writes
//! what is gone.
//!
//! How long a blob has gone unnamed is agreed the same way, for whoever still
//! holds a row that named it. A sweep notes a blob it finds unnamed
//! ([`UnnamedBlob`]) beside a new version of its row, and a writer naming one
//! that is noted forgets the note in its batch. So the while a blob is kept
//! begins again each time it is let go of, however many sweeps pass between.
//!
//! What time decides is only when a sweep has died. A sweep removes nothing
//! for longer than [`LEASE`](RowBlobs::LEASE) after it last wrote its row,
//! and only one that has not changed for [`PATIENCE`](RowBlobs::PATIENCE) by
//! the clock of whoever waits is taken over, so no two machines' clocks are
//! ever compared.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use serde::Deserialize;
use serde::Serialize;

/// One partition's rows and the blobs they name, each blob kept at its cid
/// at the root of a blob store of the partition's own.
///
/// [`apply`](Self::apply) is the one way a row naming a blob is written, and
/// [`sweep`](Self::sweep) removes the blobs no row has named for
/// [a while](Self::with_grace), in any process and beside any number of
/// writers (the module docs say why that is safe). A row names a blob by a
/// [`BlobRef`] in any field, however deep, as its backup reads it. A cid
/// alone names nothing, and nor does a blob: what one holds of others its row
/// lists beside it, ie a document's [`SpilledRefs`].
///
/// The blob store must be this partition's alone, ie a subfolder named for
/// it, since another partition's rows are never read. Only what is named as a
/// blob's cid at its root is ever removed.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let tables = TableStore::new(InMemoryTableStore::new());
/// let notes = tables.table::<TableItem<BlobRef>>();
/// let row_blobs = RowBlobs::new(tables, BlobStore::temp())?;
///
/// let text = "a long text";
/// let note = TableItem::new(BlobRef::of(text.as_bytes(), MediaType::Text));
/// row_blobs
/// 	.apply(vec![text.into()], vec![
/// 		notes.put_write(note, Precondition::Absent)?,
/// 	])
/// 	.await?;
/// row_blobs.sweep().await?.removed.xpect_empty();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct RowBlobs {
	/// The partition.
	tables: TableStore,
	/// The blobs its rows name.
	blobs: BlobStore,
	/// How long a blob goes unnamed before it is removed.
	grace: Duration,
	/// [`LEASE`](Self::LEASE), shorter in a test.
	lease: Duration,
	/// [`PATIENCE`](Self::PATIENCE), shorter in a test.
	patience: Duration,
	/// [`LOOK`](Self::LOOK), shorter in a test.
	look: Duration,
	/// How a write refused as a sweep moved on is made again.
	retry: ConflictRetry,
}

/// What a [`RowBlobs::sweep`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BlobSweepReport {
	/// The blobs removed.
	pub removed: Vec<Cid>,
	/// How many blobs no row names, left until they have gone unnamed for
	/// long enough.
	pub unnamed: usize,
	/// How many blobs a row names.
	pub named: usize,
}

impl RowBlobs {
	/// How long a blob goes unnamed before it is removed, by default: a
	/// week, for whoever still holds a row since rewritten.
	pub const GRACE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
	/// The longest a sweep removes blobs after writing the row naming them.
	const LEASE: Duration = Duration::from_secs(30);
	/// How long a sweep's row goes unchanged before the sweep is taken for
	/// dead, well past its [`LEASE`](Self::LEASE) for a removal still on its
	/// way to the store.
	const PATIENCE: Duration = Duration::from_secs(120);
	/// How often a sweep's row is read by whoever waits on it.
	const LOOK: Duration = Duration::from_millis(100);
	/// The most blobs a sweep sets out to remove at once, whose cids fit in
	/// one row of any store.
	const ROUND: usize = 1_000;
	/// The most rows a sweep writes in one batch, within any store's limit.
	const BATCH: usize = 90;
	/// The first letters of a blob's printed cid: raw bytes under sha2-256.
	const PREFIX: &'static [u8] = b"bafkrei";
	/// How long a printed cid is.
	const CID_LEN: usize = 59;

	/// The rows of the partition `tables` and the blobs in `blobs`, which
	/// must be this partition's alone.
	///
	/// ## Errors
	/// Errors where `tables` cannot land rows naming a blob in one batch with
	/// the check that it is still there, and for a PDS, which reclaims its
	/// blobs itself.
	pub fn new(tables: TableStore, blobs: BlobStore) -> Result<Self> {
		if tables.is_records_only() {
			bevybail!(
				"`{}` reclaims the blobs its records name by itself, so none \
				 are swept for it",
				tables.describe()
			);
		}
		if !tables.supports(Capability::AtomicApply) {
			return Err(TableError::unsupported(
				tables.provider(),
				Capability::AtomicApply,
			)
			.into());
		}
		Self {
			tables,
			blobs,
			grace: Self::GRACE,
			lease: Self::LEASE,
			patience: Self::PATIENCE,
			look: Self::LOOK,
			retry: default(),
		}
		.xok()
	}

	/// Remove a blob once it has gone unnamed for `grace`, counted from the
	/// first sweep to find it so. No writer needs it to be any length: it is
	/// for a reader holding a row since rewritten.
	pub fn with_grace(mut self, grace: Duration) -> Self {
		self.grace = grace;
		self
	}

	/// The partition's tables, for reading, and for writing rows that name no
	/// blob.
	pub fn tables(&self) -> &TableStore { &self.tables }

	/// The blobs the rows name, each at its cid, for reading.
	pub fn blobs(&self) -> &BlobStore { &self.blobs }

	/// Apply `writes` as one atomic batch once each of `blobs` is stored: the
	/// one way a row naming a blob is written, whether its bytes are new or
	/// the row before named it too.
	///
	/// A blob already stored whole is not written again. A row naming one whose
	/// bytes are not given lands whether it is stored here or not, since it
	/// may be kept elsewhere, so a caller bringing back a name long unused
	/// gives the bytes with it. Where a sweep is removing a blob named here,
	/// this waits for it.
	///
	/// ## Errors
	/// Errors where no row of `writes` names one of `blobs`, having written
	/// nothing, and as [`TableStore::apply`], a failed precondition of `writes` a
	/// [`TableError::Conflict`] for the caller to retry, and a batch too large
	/// a [`TableError::Limit`] of how many of `writes` fit in one. The blobs
	/// may be left stored by one, for a sweep to remove.
	pub async fn apply(
		&self,
		blobs: Vec<Bytes>,
		writes: Vec<TableWrite>,
	) -> Result {
		// each once, since a batch names a row once
		let blobs = blobs
			.into_iter()
			.map(|bytes| (Cid::raw(&bytes), bytes))
			.collect::<HashMap<_, _>>()
			.into_iter()
			.collect::<Vec<_>>();
		let named = writes
			.iter()
			.flat_map(|write| match write {
				TableWrite::Put { row, .. } => Self::named_by(row),
				TableWrite::Remove { .. } => default(),
			})
			.collect::<HashSet<_>>();
		if let Some((cid, _)) =
			blobs.iter().find(|(cid, _)| !named.contains(cid))
		{
			bevybail!(
				"none of the rows written with the blob `{cid}` names it by a \
				 `BlobRef`, so a sweep would remove it"
			);
		}
		if named.is_empty() {
			return self.tables.apply(writes).await;
		}
		self.retry
			.run(|| async {
				match self.try_apply(&blobs, &named, &writes).await {
					// the caller's own precondition is the caller's to retry
					Err(err)
						if TableError::is_conflict(&err)
							&& !BlobSweep::is_conflict(&err) =>
					{
						Ok(Err(err))
					}
					other => other.map(Ok),
				}
			})
			.await?
	}

	/// One attempt of [`apply`](Self::apply), a conflict at the sweep's row
	/// where a sweep began or moved on since it was read.
	async fn try_apply(
		&self,
		blobs: &[(Cid, Bytes)],
		named: &HashSet<Cid>,
		writes: &[TableWrite],
	) -> Result {
		let sweeps = self.tables.table::<BlobSweep>();
		// read before a blob is looked for, so one removed since is noticed
		let guard = match self.wait_for_sweep(|cid| named.contains(cid)).await?
		{
			None => sweeps.remove_write(BlobSweep::KEY, Precondition::Absent),
			Some((sweep, found)) => {
				// a dead sweep still listing these gives them up, its other
				// blobs left for the next to finish
				let sweep = match sweep
					.removing
					.iter()
					.any(|cid| named.contains(cid))
				{
					true => BlobSweep::new(
						sweep
							.removing
							.into_iter()
							.filter(|cid| !named.contains(cid))
							.collect(),
					),
					false => sweep,
				};
				sweeps.put_write(sweep, Precondition::Matches(found))?
			}
		};
		async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			blobs.iter().map(|(cid, bytes)| async move {
				// one of another size is damaged, so written again
				let path = FwdPath::from(cid);
				if self.blobs.size(&path).await? != Some(bytes.len() as u64) {
					self.blobs.insert(&path, bytes.clone()).await?;
				}
				OK
			}),
		)
		.await?;
		// named again, so its while begins again once it is let go of
		let notes = self.tables.table::<UnnamedBlob>();
		let forgotten = async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			named.iter().map(|cid| notes.get(cid.as_str())),
		)
		.await?
		.into_iter()
		.flatten()
		.map(|note| notes.remove_write(note.key(), Precondition::Any));
		let batch = core::iter::once(guard)
			.chain(forgotten)
			.chain(writes.iter().cloned())
			.collect::<Vec<_>>();
		let own = batch.len() - writes.len();
		self.tables
			.apply(batch)
			.await
			.map_err(|err| Self::less_own(err, own))
	}

	/// `err` where it is a batch past its limit, as the caller's writes are
	/// counted: without the `own` this added to them.
	fn less_own(err: BevyError, own: usize) -> BevyError {
		match TableError::of(&err) {
			Some(TableError::Limit {
				backend,
				what,
				limit,
				found,
			}) => TableError::Limit {
				backend: backend.clone(),
				what: what.clone(),
				limit: limit.saturating_sub(own),
				found: found.saturating_sub(own),
			}
			.into(),
			_ => err,
		}
	}

	/// The sweep's row and its version, `None` before the first, once it lists
	/// no blob that `wanted` holds of. One still listing them is of a sweep
	/// that died.
	async fn wait_for_sweep(
		&self,
		wanted: impl Fn(&Cid) -> bool,
	) -> Result<Option<(BlobSweep, Cid)>> {
		let sweeps = self.tables.table::<BlobSweep>();
		let mut unchanged: Option<(Cid, Instant)> = None;
		loop {
			let Some((sweep, found)) =
				sweeps.get_with_cid(BlobSweep::KEY).await?
			else {
				return Ok(None);
			};
			if !sweep.removing.iter().any(&wanted) {
				return Ok(Some((sweep, found)));
			}
			match &unchanged {
				Some((seen, since)) if *seen == found => {
					if since.elapsed() >= self.patience {
						return Ok(Some((sweep, found)));
					}
				}
				_ => unchanged = Some((found, Instant::now())),
			}
			time_ext::sleep(self.look).await;
		}
	}

	/// Remove the blobs no row has named for the [grace](Self::with_grace),
	/// noting each found so for the first time. A blob is removed by the
	/// second sweep to find it unnamed at the earliest.
	///
	/// Reads every row of the partition, once and again for each thousand
	/// blobs it removes. Safe to run in any process beside any number of
	/// writers and other sweeps, and to stop anywhere: the next finishes what
	/// one began.
	///
	/// ## Errors
	/// Errors where a store does, and where another sweep began or a writer
	/// took this one for dead, having removed nothing it should not have.
	pub async fn sweep(&self) -> Result<BlobSweepReport> {
		// what a sweep before this one left undone, once it is over or dead
		let current = self.wait_for_sweep(|_| true).await?;
		let mut due = current
			.as_ref()
			.map(|(sweep, _)| sweep.removing.clone())
			.unwrap_or_default();
		let mut version = current.map(|(_, found)| found);
		let stored = self
			.blobs
			.list()
			.await?
			.iter()
			.filter_map(|path| Self::parse_blob(path.as_str()))
			.collect::<HashSet<_>>();
		let mut notes = self.read_notes().await?;
		let now = Timestamp::now();
		let is_due = |notes: &HashMap<Cid, Timestamp>, cid: &Cid| {
			notes
				.get(cid)
				.is_some_and(|since| *since + self.grace <= now)
		};
		let mut noted = notes
			.keys()
			.filter(|cid| is_due(&notes, cid) && !due.contains(cid))
			.cloned()
			.collect::<Vec<_>>();
		noted.sort();
		due.extend(noted);

		// remove what is due, a round at a time
		let mut report = BlobSweepReport::default();
		let mut names = None;
		for round in due.chunks(Self::ROUND) {
			let mut claim = self.claim(version, round.to_vec()).await?;
			// one named and let go of since the notes were read lost its own
			notes = self.read_notes().await?;
			let read = self.read_names().await?;
			let unnamed = round
				.iter()
				.filter(|cid| !read.contains(*cid) && is_due(&notes, cid))
				.cloned()
				.collect::<Vec<_>>();
			// give back what is named, and begin a lease to remove the rest in
			claim = self.claim(Some(claim.version), unnamed.clone()).await?;
			version = Some(self.remove(claim, &unnamed).await?);
			report
				.removed
				.extend(unnamed.into_iter().filter(|cid| stored.contains(cid)));
			names = Some(read);
		}

		// note what is unnamed for the first time
		let mut names = match names {
			Some(names) => names,
			None => self.read_names().await?,
		};
		let removed = report.removed.iter().cloned().collect::<HashSet<_>>();
		let mut left = stored.difference(&removed).cloned().collect::<Vec<_>>();
		left.sort();
		let fresh = left
			.iter()
			.filter(|cid| !names.contains(*cid) && !notes.contains_key(*cid))
			.cloned()
			.collect::<Vec<_>>();
		if !fresh.is_empty() {
			self.note(version, &fresh, now).await?;
			// a writer that saw no note landed before it, so is read here
			names = self.read_names().await?;
		}

		// and forget what is named
		let table = self.tables.table::<UnnamedBlob>();
		let fresh = fresh.into_iter().collect::<HashSet<_>>();
		let mut writes = Vec::new();
		for cid in &left {
			match names.contains(cid) {
				true => {
					report.named += 1;
					if notes.contains_key(cid) || fresh.contains(cid) {
						writes.push(
							table.remove_write(cid.as_str(), Precondition::Any),
						);
					}
				}
				false => report.unnamed += 1,
			}
		}
		for batch in writes.chunks(Self::BATCH) {
			self.tables.apply(batch.to_vec()).await?;
		}
		report.xok()
	}

	/// Note each of `unnamed` as first found so at `since`, each batch with a
	/// version of the sweep's row over the version `over`, so that a writer
	/// naming one either landed before it or finds the note and forgets it.
	async fn note(
		&self,
		mut over: Option<Cid>,
		unnamed: &[Cid],
		since: Timestamp,
	) -> Result {
		let sweeps = self.tables.table::<BlobSweep>();
		let notes = self.tables.table::<UnnamedBlob>();
		for batch in unnamed.chunks(Self::BATCH - 1) {
			let next = BlobSweep::new(Vec::new());
			let version = sweeps.stored(next.clone())?.cid().clone();
			let precondition =
				over.map_or(Precondition::Absent, Precondition::Matches);
			let mut writes = vec![sweeps.put_write(next, precondition)?];
			for cid in batch {
				let note = UnnamedBlob {
					cid: cid.clone(),
					since,
				};
				writes.push(notes.put_write(note, Precondition::Any)?);
			}
			self.tables.apply(writes).await.map_err(BlobSweep::lost)?;
			over = Some(version);
		}
		OK
	}

	/// Write the sweep's row over the version `over`, naming `removing`, which
	/// no writer names from then on until a later version lets it.
	async fn claim(
		&self,
		over: Option<Cid>,
		removing: Vec<Cid>,
	) -> Result<SweepClaim> {
		let began = SweepClock::now();
		let over = over.map_or(Precondition::Absent, Precondition::Matches);
		let sweep = BlobSweep::new(removing);
		SweepClaim {
			version: self
				.tables
				.table::<BlobSweep>()
				.put_if(sweep, over)
				.await
				.map_err(BlobSweep::lost)?,
			began,
		}
		.xok()
	}

	/// Remove `unnamed`, which `claim` holds, and what is noted of them,
	/// answering the version left, which lists none.
	async fn remove(
		&self,
		mut claim: SweepClaim,
		unnamed: &[Cid],
	) -> Result<Cid> {
		let sweeps = self.tables.table::<BlobSweep>();
		// each takes a write beside the sweep's row
		let batches = unnamed.chunks(Self::BATCH - 1);
		for (index, batch) in batches.clone().enumerate() {
			let left = batches.clone().skip(index).flatten().cloned();
			// a machine asleep since the claim finds whether it was taken over
			if claim.began.elapsed() >= self.lease {
				claim = self.claim(Some(claim.version), left.collect()).await?;
			}
			async_ext::try_join_all_bounded(
				BlobStore::GET_ALL_CONCURRENCY,
				batch.iter().map(|cid| self.remove_blob(&claim, cid)),
			)
			.await?;
			// and only then forget them, so a sweep stopped between finds them
			let began = SweepClock::now();
			let left = batches.clone().skip(index + 1).flatten().cloned();
			let next = BlobSweep::new(left.collect());
			let version = sweeps.stored(next.clone())?.cid().clone();
			let mut writes = vec![
				sweeps.put_write(next, Precondition::Matches(claim.version))?,
			];
			for cid in batch {
				writes.push(
					self.tables
						.table::<UnnamedBlob>()
						.remove_write(cid.as_str(), Precondition::Any),
				);
			}
			self.tables.apply(writes).await.map_err(BlobSweep::lost)?;
			claim = SweepClaim { version, began };
		}
		claim.version.xok()
	}

	/// Remove the blob `cid` while `claim` is held, one already gone
	/// included.
	async fn remove_blob(&self, claim: &SweepClaim, cid: &Cid) -> Result {
		let path = FwdPath::from(cid);
		if !self.blobs.exists(&path).await? {
			return OK;
		}
		// the last thing asked before the removal
		if claim.began.elapsed() >= self.lease {
			bevybail!(
				"the blob store took too long to remove blobs, the rest left \
				 for the next sweep"
			);
		}
		match self.blobs.remove(&path).await {
			Err(err) if !BlobStore::is_not_found(&err) => Err(err),
			_ => OK,
		}
	}

	/// Since when each blob noted as unnamed has been.
	async fn read_notes(&self) -> Result<HashMap<Cid, Timestamp>> {
		self.tables
			.table::<UnnamedBlob>()
			.get_all()
			.await?
			.into_iter()
			.map(|note| (note.cid, note.since))
			.collect::<HashMap<_, _>>()
			.xok()
	}

	/// Every blob a row of the partition names, read a page at a time.
	async fn read_names(&self) -> Result<HashSet<Cid>> {
		let mut names = HashSet::default();
		for table in self.tables.tables().await? {
			if Self::is_sweep_note(&table) {
				continue;
			}
			let table = TableSpec::new(table);
			let mut scan = Scan::default();
			loop {
				let page = self.tables.scan(&table, scan.clone()).await?;
				names.extend(page.rows.iter().flat_map(Self::named_by));
				match page.cursor {
					Some(cursor) => scan.cursor = Some(cursor),
					None => break,
				}
			}
		}
		names.xok()
	}

	/// The blobs `row` names.
	fn named_by(row: &StoredRow) -> Vec<Cid> {
		row.row()
			.iter()
			.flat_map(|(_, value)| BlobRef::all_in(value))
			.map(|blob| blob.cid)
			.collect()
	}

	/// Whether `table` is what a sweep notes of its own blob store, which says
	/// nothing of any other the rows are copied beside, ie a backup's.
	pub(super) fn is_sweep_note(table: &str) -> bool {
		[BlobSweep::TABLE, UnnamedBlob::TABLE].contains(&table)
	}

	/// The blob named by `text`, `None` for anything but its cid alone.
	fn parse_blob(text: &str) -> Option<Cid> {
		(text.len() == Self::CID_LEN
			&& text.as_bytes().starts_with(Self::PREFIX))
		.then(|| Cid::parse(text).ok())
		.flatten()
	}
}

/// The one row a partition's sweeps and the writers of rows naming a blob
/// agree by, kept once there has been a sweep: a writer's batch lands only
/// while it is as the writer read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct BlobSweep {
	/// Its own for each version written, so none is ever taken for another.
	version: Tid,
	/// The blobs being removed, none between sweeps.
	removing: Vec<Cid>,
}

impl TableStoreRow for BlobSweep {
	fn table_name() -> SmolStr { Self::TABLE.into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl BlobSweep {
	/// The table it is kept in, in the partition swept.
	const TABLE: &'static str = "blob_sweeps";
	/// The key of the one row.
	const KEY: &'static str = "current";

	/// A new version, naming `removing`.
	fn new(removing: Vec<Cid>) -> Self {
		Self {
			version: Tid::now(),
			removing,
		}
	}

	/// Whether `err` is a conflict at this row.
	fn is_conflict(err: &BevyError) -> bool {
		matches!(
			TableError::of(err),
			Some(TableError::Conflict { table, .. }) if table == Self::TABLE
		)
	}

	/// The error of a sweep whose write of this row failed with `err`.
	fn lost(err: BevyError) -> BevyError {
		match Self::is_conflict(&err) {
			true => bevyhow!(
				"another sweep began, or a writer took this one for dead, so \
				 the rest is left for the next"
			),
			false => err,
		}
	}
}

/// A blob a sweep found no row naming, and none has since.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct UnnamedBlob {
	/// The blob.
	cid: Cid,
	/// When a sweep first found it so.
	since: Timestamp,
}

impl TableStoreRow for UnnamedBlob {
	fn table_name() -> SmolStr { Self::TABLE.into() }
	fn key(&self) -> TableKey { self.cid.as_str().into() }
}

impl UnnamedBlob {
	/// The table they are kept in, in the partition swept.
	const TABLE: &'static str = "unnamed_blobs";
}

/// A sweep's row as the sweep last wrote it.
struct SweepClaim {
	/// The version written.
	version: Cid,
	/// Just before it was.
	began: SweepClock,
}

/// A moment, read off two clocks: one stops while a machine sleeps and the
/// other may be set back, so the time since is whichever says longer.
struct SweepClock {
	monotonic: Instant,
	wall: Timestamp,
}

impl SweepClock {
	fn now() -> Self {
		Self {
			monotonic: Instant::now(),
			wall: Timestamp::now(),
		}
	}

	fn elapsed(&self) -> Duration {
		let wall = Timestamp::now().millis() - self.wall.millis();
		self.monotonic
			.elapsed()
			.max(Duration::from_millis(wall.max(0) as u64))
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use core::pin::Pin;
	use core::task::Context;
	use core::task::Poll;
	use core::task::Waker;

	/// A partition and its blobs, held in memory beneath the handles its
	/// writers and sweeps use.
	struct Partition {
		tables: TableStore,
		blobs: BlobStore,
		/// What counts the calls `tables` takes.
		counted_tables: FaultyTableStore,
		/// What counts the calls `blobs` takes.
		counted_blobs: CountingBlobStore,
	}

	/// A batch past its store's limit says how many of the caller's own
	/// writes fit in one.
	#[beet_core::test]
	fn a_limit_counts_the_writes_given() {
		let limit = |limit, found| TableError::Limit {
			backend: "a store".into(),
			what: "writes in one batch".into(),
			limit,
			found,
		};
		RowBlobs::less_own(limit(100, 101).into(), 1)
			.xmap(|err| TableError::of(&err).cloned())
			.unwrap()
			.to_string()
			.xpect_eq(limit(99, 100).to_string());
	}

	/// A task driven a step at a time.
	type Task<'a> = Pin<Box<dyn 'a + Future<Output = ()>>>;

	/// Take one step of `task`, answering whether it is over.
	fn step(task: &mut Task) -> bool {
		task.as_mut().poll(&mut Context::from_waker(Waker::noop()))
			!= Poll::Pending
	}

	impl RowBlobs {
		fn looking_often(mut self) -> Self {
			self.look = Duration::from_micros(100);
			self
		}

		/// Waiting by turns alone, so that whoever steps the tasks of several
		/// decides the order they act in.
		fn without_a_clock(mut self) -> Self {
			self.look = Duration::ZERO;
			self.patience = Duration::from_secs(60 * 60);
			self.retry = ConflictRetry::new(Backoff::new(
				1_000,
				Duration::ZERO,
				Duration::ZERO,
			));
			self
		}
	}

	impl Partition {
		fn new() -> Self {
			let counted_tables =
				FaultyTableStore::new(InMemoryTableStore::new());
			let counted_blobs =
				CountingBlobStore::new(InMemoryBlobStore::new());
			Self {
				tables: TableStore::new(counted_tables.clone()),
				blobs: BlobStore::new(counted_blobs.clone()),
				counted_tables,
				counted_blobs,
			}
		}

		/// A handle removing what the second sweep finds unnamed.
		fn row_blobs(&self) -> RowBlobs {
			RowBlobs::new(self.tables.clone(), self.blobs.clone())
				.unwrap()
				.with_grace(Duration::ZERO)
				.looking_often()
		}

		/// The same, letting others go first around each read of a row and each
		/// call of the blob store, or around the rows alone where `rows_only`.
		fn interrupted(&self, rows_only: bool) -> RowBlobs {
			let tables = FaultyTableStore::over(self.tables.clone()).yielding();
			let blobs = match rows_only {
				true => self.blobs.clone(),
				false => BlobStore::new(
					CountingBlobStore::new(self.blobs.clone())
						.with_yielding_writes()
						.with_yielding_answers(),
				),
			};
			RowBlobs::new(TableStore::new(tables), blobs)
				.unwrap()
				.with_grace(Duration::ZERO)
				.looking_often()
		}

		/// The write of the row `key` naming the blob of each of `texts`.
		fn row(&self, key: &str, texts: &[&str]) -> TableWrite {
			let blobs = texts
				.iter()
				.map(|text| BlobRef::of(text.as_bytes(), MediaType::Text))
				.collect::<Vec<_>>();
			let row = Row::from_serde(&value!({
				"title": "a row",
				"spilled": { "texts": (Value::from_serde(&blobs).unwrap()) }
			}))
			.unwrap();
			TableWrite::Put {
				table: "documents".into(),
				row: StoredRow::new(key, row).unwrap(),
				precondition: Precondition::Any,
			}
		}

		/// Write the row `key` naming the blob of `text`.
		async fn write(&self, row_blobs: &RowBlobs, key: &str, text: &str) {
			self.write_all(row_blobs, key, &[text]).await
		}

		/// Write the row `key` naming the blob of each of `texts`.
		async fn write_all(
			&self,
			row_blobs: &RowBlobs,
			key: &str,
			texts: &[&str],
		) {
			let blobs =
				texts.iter().map(|text| text.to_string().into()).collect();
			row_blobs
				.apply(blobs, vec![self.row(key, texts)])
				.await
				.unwrap();
		}

		async fn remove(&self, key: &str) {
			self.tables
				.remove("documents", key, Precondition::Any)
				.await
				.unwrap();
		}

		async fn holds(&self, text: &str) -> bool {
			self.blobs
				.exists(&FwdPath::from(&Cid::raw(text.as_bytes())))
				.await
				.unwrap()
		}

		/// How many calls could have left a row naming a blob that is gone,
		/// the writes of rows and the removals of blobs.
		fn risks(&self) -> usize {
			[TableOp::Put, TableOp::Apply]
				.map(|op| self.counted_tables.calls(op))
				.into_iter()
				.chain(
					[BlobOp::Remove, BlobOp::RemoveIf]
						.map(|op| self.counted_blobs.calls(op)),
				)
				.sum()
		}

		/// Whether each blob a row names is stored.
		async fn is_whole(&self) -> bool {
			for cid in self.row_blobs().read_names().await.unwrap() {
				if !self.blobs.exists(&FwdPath::from(&cid)).await.unwrap() {
					return false;
				}
			}
			true
		}

		/// Sweep until nothing is left to remove, as a new process would after
		/// one was lost.
		async fn sweep_clean(&self) {
			let mut row_blobs = self.row_blobs();
			row_blobs.patience = Duration::from_millis(5);
			for _ in 0..3 {
				row_blobs.sweep().await.unwrap();
			}
		}
	}

	#[beet_core::test]
	async fn removes_what_no_row_names() {
		let partition = Partition::new();
		let row_blobs = partition.row_blobs();
		partition.write(&row_blobs, "a", "first").await;
		partition.write(&row_blobs, "b", "kept").await;
		partition.write(&row_blobs, "a", "second").await;
		// what a person keeps beside them is not a blob of a row's
		let other = fwd_path!("notes.txt");
		partition.blobs.insert(&other, "mine").await.unwrap();

		// the first sweep to find it unnamed notes it
		row_blobs.sweep().await.unwrap().xpect_eq(BlobSweepReport {
			removed: default(),
			unnamed: 1,
			named: 2,
		});
		partition.holds("first").await.xpect_true();
		row_blobs.sweep().await.unwrap().xpect_eq(BlobSweepReport {
			removed: vec![Cid::raw(b"first")],
			unnamed: 0,
			named: 2,
		});
		partition.holds("first").await.xpect_false();
		partition.is_whole().await.xpect_true();
		partition.blobs.exists(&other).await.unwrap().xpect_true();
		// and nothing is left of it but the one row
		partition.tables.tables().await.unwrap().xpect_eq(vec![
			SmolStr::from(BlobSweep::TABLE),
			"documents".into(),
		]);
	}

	#[beet_core::test]
	async fn keeps_an_unnamed_blob_for_a_while() {
		let partition = Partition::new();
		let row_blobs = partition.row_blobs().with_grace(RowBlobs::GRACE);
		partition.write(&row_blobs, "a", "first").await;
		partition.remove("a").await;
		for _ in 0..3 {
			row_blobs.sweep().await.unwrap().unnamed.xpect_eq(1);
		}
		// named again, its wait begins anew
		partition.write(&row_blobs, "a", "first").await;
		row_blobs.sweep().await.unwrap().named.xpect_eq(1);
		partition
			.tables
			.table::<UnnamedBlob>()
			.get_all()
			.await
			.unwrap()
			.xpect_empty();
	}

	/// What a component moved to a blob names is named by its document's row,
	/// and a cid that is no reference names nothing.
	#[cfg(feature = "postcard")]
	#[beet_core::test]
	async fn keeps_what_a_spilled_component_names() {
		let partition = Partition::new();
		let row_blobs = partition.row_blobs();
		let picture = BlobRef::of(b"a picture", MediaType::Png);
		let def = DefId::parse("com.example.post#files").unwrap();
		let mut document = DocumentRecord::default();
		document
			.insert_value(
				def,
				AtprotoValue::from_serde(&value!({
					"files": [(Value::from_serde(&picture).unwrap())],
					"text": (format!(
						"{}{}",
						"long ".repeat(20_000),
						Cid::raw(b"a mention")
					))
				}))
				.unwrap(),
			)
			.unwrap();
		partition
			.blobs
			.insert(&FwdPath::from(&Cid::raw(b"a mention")), "a mention")
			.await
			.unwrap();
		let mut blobs = vec!["a picture".into()];
		blobs.extend(
			document
				.spill(|_| false)
				.unwrap()
				.into_iter()
				.map(|spilled| spilled.bytes),
		);
		let row = Row::from_serde(&document).unwrap();
		row_blobs
			.apply(blobs, vec![TableWrite::Put {
				table: "documents".into(),
				row: StoredRow::new("a", row).unwrap(),
				precondition: Precondition::Any,
			}])
			.await
			.unwrap();
		partition.sweep_clean().await;
		row_blobs.sweep().await.unwrap().named.xpect_eq(2);
		partition.holds("a picture").await.xpect_true();
		partition.holds("a mention").await.xpect_false();
		// and gone with it
		partition.remove("a").await;
		partition.sweep_clean().await;
		partition.blobs.list().await.unwrap().xpect_empty();
	}

	/// A row holding a cid alone would have its blob swept.
	#[beet_core::test]
	async fn refuses_a_blob_no_row_names() {
		let partition = Partition::new();
		let row = value!({ "file": (Cid::raw(b"text").as_str()) });
		partition
			.row_blobs()
			.apply(vec!["text".into()], vec![TableWrite::Put {
				table: "documents".into(),
				row: StoredRow::new("a", Row::from_value(row).unwrap())
					.unwrap(),
				precondition: Precondition::Any,
			}])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("by a `BlobRef`");
		partition.blobs.list().await.unwrap().xpect_empty();
	}

	#[beet_core::test]
	async fn writes_a_damaged_blob_again() {
		let partition = Partition::new();
		let path = FwdPath::from(&Cid::raw(b"text"));
		partition.blobs.insert(&path, "te").await.unwrap();
		partition.write(&partition.row_blobs(), "a", "text").await;
		partition
			.blobs
			.get(&path)
			.await
			.unwrap()
			.xpect_eq(Bytes::from("text"));
	}

	#[beet_core::test]
	async fn a_callers_conflict_is_its_own() {
		let partition = Partition::new();
		let row_blobs = partition.row_blobs();
		partition.write(&row_blobs, "a", "first").await;
		let write = partition.row("a", &["second"]).over(Precondition::Absent);
		let err = row_blobs
			.apply(vec!["second".into()], vec![write])
			.await
			.unwrap_err();
		TableError::is_conflict(&err).xpect_true();
		BlobSweep::is_conflict(&err).xpect_false();
		partition.sweep_clean().await;
		partition.holds("first").await.xpect_true();
		partition.holds("second").await.xpect_false();
	}

	/// Writers and sweeps taking turns at random at every step, over so few
	/// texts that they are forever naming what another just let go. No clock
	/// has a say in the order, so a seed is the same one again. A page takes
	/// far longer over each, so tries fewer.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn never_removes_what_a_writer_is_about_to_name() {
		let texts: [&[&str]; 4] =
			[&["one"], &["two"], &["one", "two"], &["two", "three"]];
		let orders = match cfg!(target_arch = "wasm32") {
			true => 30,
			false => 150,
		};
		let mut removed = 0;
		for seed in 1..=orders {
			let mut source = FastRandom::from_seed(seed);
			let mut random = |below: usize| source.random_range(0..below);
			let partition = Partition::new();
			let removals = core::cell::Cell::new(0);
			let mut tasks = Vec::<Task>::new();
			for writer in 0..3 {
				let steps = (0..4)
					.map(|_| (random(3), random(texts.len())))
					.collect::<Vec<_>>();
				let (partition, texts) = (&partition, &texts);
				tasks.push(Box::pin(async move {
					let row_blobs =
						partition.interrupted(false).without_a_clock();
					for (action, text) in steps {
						let key = format!("row-{writer}");
						match action {
							0 => partition.remove(&key).await,
							_ => {
								partition
									.write_all(&row_blobs, &key, texts[text])
									.await
							}
						}
						async_ext::yield_now().await;
					}
				}));
			}
			for _ in 0..2 {
				let (partition, removals) = (&partition, &removals);
				tasks.push(Box::pin(async move {
					let row_blobs =
						partition.interrupted(false).without_a_clock();
					for _ in 0..3 {
						// one of two sweeps gives way to the other
						if let Ok(report) = row_blobs.sweep().await {
							removals.set(removals.get() + report.removed.len());
						}
					}
				}));
			}
			let mut checked = 0;
			for steps in 1.. {
				if tasks.is_empty() {
					break;
				}
				// a page's timers run only while nothing else does, even one of
				// no time at all
				if cfg!(target_arch = "wasm32") && steps % 50 == 0 {
					time_ext::sleep(Duration::from_micros(100)).await;
				}
				let next = random(tasks.len());
				if step(&mut tasks[next]) {
					drop(tasks.swap_remove(next));
				}
				// a check reads every row and blob, so only where one is due
				let risks = partition.risks();
				if core::mem::replace(&mut checked, risks) != risks
					&& !partition.is_whole().await
				{
					panic!("a row names a blob that is gone, seed {seed}");
				}
			}
			removed += removals.get();
		}
		// they did meet
		(removed as u64 > orders / 2).xpect_true();
	}

	#[beet_core::test]
	async fn a_writer_asleep_through_a_sweep_writes_again() {
		for steps in 0.. {
			let partition = Partition::new();
			partition.write(&partition.row_blobs(), "a", "text").await;
			partition.remove("a").await;
			let row_blobs = partition.interrupted(false);
			let mut writer: Task =
				Box::pin(partition.write(&row_blobs, "b", "text"));
			let over = (0..steps).any(|_| step(&mut writer));
			partition.sweep_clean().await;
			partition.is_whole().await.xpect_true();
			if over {
				break;
			}
			partition.holds("text").await.xpect_false();
			writer.await;
			partition.holds("text").await.xpect_true();
			partition.is_whole().await.xpect_true();
		}
	}

	#[beet_core::test]
	async fn a_sweep_stopped_anywhere_loses_nothing() {
		for steps in 0.. {
			let partition = Partition::new();
			let row_blobs = partition.row_blobs();
			partition.write(&row_blobs, "a", "first").await;
			partition.write(&row_blobs, "b", "second").await;
			partition.write(&row_blobs, "c", "kept").await;
			partition.write(&row_blobs, "d", "again").await;
			for key in ["a", "b", "d"] {
				partition.remove(key).await;
			}
			row_blobs.sweep().await.unwrap().unnamed.xpect_eq(3);

			// a machine lost after so many steps of the sweep
			let interrupted = partition.interrupted(false);
			let mut sweep: Task = Box::pin(async {
				interrupted.sweep().await.unwrap();
			});
			let over = (0..steps).any(|_| step(&mut sweep));
			drop(sweep);
			partition.is_whole().await.xpect_true();

			// neither a writer nor the next sweep is held up by it
			let mut writer = partition.row_blobs();
			writer.patience = Duration::from_millis(5);
			partition.write(&writer, "d", "again").await;
			partition.is_whole().await.xpect_true();
			partition.sweep_clean().await;
			partition.is_whole().await.xpect_true();
			partition.blobs.list().await.unwrap().len().xpect_eq(2);
			partition.tables.tables().await.unwrap().xpect_eq(vec![
				SmolStr::from(BlobSweep::TABLE),
				"documents".into(),
			]);
			if over {
				break;
			}
		}
	}

	#[beet_core::test]
	async fn a_writer_stopped_anywhere_loses_nothing() {
		for steps in 0.. {
			let partition = Partition::new();
			partition.write(&partition.row_blobs(), "a", "first").await;
			let interrupted = partition.interrupted(false);
			let mut writer: Task =
				Box::pin(partition.write(&interrupted, "a", "second"));
			let over = (0..steps).any(|_| step(&mut writer));
			drop(writer);
			partition.is_whole().await.xpect_true();
			partition.sweep_clean().await;
			partition.is_whole().await.xpect_true();
			partition.blobs.list().await.unwrap().len().xpect_eq(1);
			if over {
				partition.holds("second").await.xpect_true();
				break;
			}
		}
	}

	#[beet_core::test]
	async fn a_sweep_that_wakes_late_removes_nothing_more() {
		for steps in 0.. {
			let partition = Partition::new();
			partition.write(&partition.row_blobs(), "a", "text").await;
			partition.remove("a").await;
			partition.row_blobs().sweep().await.unwrap();

			let mut interrupted = partition.interrupted(true);
			interrupted.lease = Duration::from_millis(4);
			let mut sweep: Task = Box::pin(async {
				interrupted.sweep().await.ok();
			});
			let over = (0..steps).any(|_| step(&mut sweep));
			// long enough for a writer to take it for dead
			let mut writer = partition.row_blobs();
			writer.patience = Duration::from_millis(8);
			partition.write(&writer, "b", "text").await;
			time_ext::sleep(interrupted.lease).await;
			if over {
				break;
			}
			sweep.await;
			partition.holds("text").await.xpect_true();
			partition.is_whole().await.xpect_true();
		}
	}

	#[beet_core::test]
	fn refuses_a_pds() {
		RowBlobs::new(
			TableStore::new(PdsTableStore::new(Pds::temp())),
			BlobStore::temp(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("by itself");
	}
}
