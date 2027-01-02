//! [`LayerSync`]: a layer's records on this device synced with an upstream
//! copy of them.
use super::begun_record::BegunRecord;
use super::layer_races::LayerRaces;
use super::layer_races::ReplacedMark;
use crate::prelude::*;
use alloc::sync::Arc;
use alloc::sync::Weak;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use core::ops::Bound;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;

/// A layer's records on this device synced with an upstream copy of them,
/// ie the user's space for a package kept in this device's [`UserTableStore`] with
/// the user's space on their PDS, record by record against the version both last
/// synced, which the local store keeps beside them ([`BASE`](Self::BASE)):
///
/// - a record only one side changed since takes that side's, a removal
///   being a change like any other;
/// - one both changed merges field by field, each field from the side that
///   changed it: where both changed one, a patch record's takes the later
///   write ([`PatchRecord::merge`]) and any other record's this device's,
///   since nothing says which came later, but for each counter of a declared
///   collection ([`with_collection`](Self::with_collection)), moved by both,
///   so two devices' offline increments both count ([`RecordOp::merge`]);
/// - one side removed and the other changed keeps the change, since a
///   removal leaves no time to say which came later;
/// - one a package's seed gave each device alike counts as changed only by
///   the device that changed it, so one removed on the first stays removed
///   when the next first syncs;
/// - an [`AuthorizationRecord`] merges action by action, one either side
///   revoked staying revoked ([`AuthorizationRecord::merge`]).
///
/// Each write, here or upstream, is conditional on the row the sync read, so
/// another device's sync and what the user writes here meanwhile are never
/// lost: a record that moved is read and merged again ([`ConflictRetry`]). A
/// merge lands here first, with what it merged from upstream as its base, so
/// one cut off before it reached upstream merges nothing twice.
///
/// What a merge lets go of a user's record, a field both changed or a removal
/// undone, is kept here in the same write, until they put it back or let it
/// go ([`LostChanges`]).
///
/// A space at a host that ignores `swapRecord` cannot refuse a write arriving
/// between the read and the write ([`XrpcPds`]), so there the race is
/// repaired: the sync reads the space's log ([`TableProvider::write_log`])
/// after it writes, leaves a mark for each version it replaced without
/// reading, and a device still holding that version merges it back at its
/// next sync.
///
/// A record that does not read, or that upstream refuses as it is, is left as
/// each side has it and reported ([`LayerSyncReport::refused`]), the rest
/// synced all the same.
///
/// One sync of a local store runs at a time, in a browser across its tabs:
/// two would each take the other's writes for their own.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let upstream = TableStore::new(InMemoryTableStore::default());
/// let device = TableStore::new(InMemoryTableStore::default());
/// let sync = LayerSync::new(device, upstream);
/// sync.sync(&[PatchRecord::COLLECTION.as_str().into()])
/// 	.await?
/// 	.is_empty()
/// 	.xpect_true();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct LayerSync {
	/// This device's copy, which also keeps what last synced.
	local: TableStore,
	/// The copy it syncs with.
	upstream: TableStore,
	/// The collections whose records merge by their fields, by table.
	collections: BTreeMap<SmolStr, CollectionDecl>,
	/// Records of the tables synced that are no part of the layer, by table
	/// and key.
	left: BTreeSet<(SmolStr, TableKey)>,
	/// Whether this device's value of a field both changed is taken.
	is_local_later: bool,
}

/// What one [`LayerSync::sync`] did, each record by its table and key.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct LayerSyncReport {
	/// Records upstream changed, written here.
	pub pulled: Vec<(SmolStr, TableKey)>,
	/// Records this device changed, written upstream.
	pub pushed: Vec<(SmolStr, TableKey)>,
	/// Records both changed, merged and written to both.
	pub merged: Vec<(SmolStr, TableKey)>,
	/// Records left as each side has them, each with why: one that does not
	/// read, or that upstream refuses as it is.
	pub refused: Vec<(SmolStr, TableKey, SmolStr)>,
}

/// One record as a sync read it: on this device, upstream, and as it last
/// synced.
#[derive(Debug)]
struct ReadRecord {
	local: Option<StoredRow>,
	upstream: Option<StoredRow>,
	base: Option<StoredRow>,
}

/// A record whose versions could not be merged, one not reading, for this
/// reason.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
struct UnmergedRecord(SmolStr);

/// The syncs running in this process, a lock for each local store by its
/// [`identity`](TableStore::identity).
static RUNNING: Mutex<BTreeMap<usize, Weak<async_lock::Mutex<()>>>> =
	Mutex::new(BTreeMap::new());

/// Which way a record went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordMove {
	/// Written here.
	Pulled,
	/// Written upstream.
	Pushed,
}

impl LayerSyncReport {
	/// Whether the sync wrote anything here, so what was read of it is
	/// stale.
	pub fn is_pulled(&self) -> bool {
		!self.pulled.is_empty() || !self.merged.is_empty()
	}

	/// Whether the sync found nothing to move.
	pub fn is_empty(&self) -> bool {
		self.pulled.is_empty()
			&& self.pushed.is_empty()
			&& self.merged.is_empty()
			&& self.refused.is_empty()
	}
}

impl LayerSync {
	/// The table of the local store keeping each record as it last synced,
	/// keyed `<table>/<key>`.
	pub const BASE: &'static str = "sync_base";

	/// The sync of `local`, this device's copy, with `upstream`.
	pub fn new(local: TableStore, upstream: TableStore) -> Self {
		Self {
			local,
			upstream,
			collections: default(),
			left: default(),
			is_local_later: true,
		}
	}

	/// This sync leaving the record at `key` of `table` as each side has it.
	pub fn without_record(
		mut self,
		table: impl Into<SmolStr>,
		key: impl Into<TableKey>,
	) -> Self {
		self.left.insert((table.into(), key.into()));
		self
	}

	/// This sync merging the records of `decl` by its fields, its counters
	/// moved by both sides, rather than keeping this device's whole.
	pub fn with_collection(mut self, decl: CollectionDecl) -> Self {
		self.collections.insert(decl.name.as_str().into(), decl);
		self
	}

	/// The tables of the local store a sync keeps for itself, no part of what
	/// it syncs.
	pub fn tables() -> Vec<SmolStr> {
		LayerRaces::tables()
			.into_iter()
			.chain([
				Self::BASE.into(),
				BegunRecord::table_name(),
				LostChange::table_name(),
			])
			.collect()
	}

	/// Sync every record of `tables` both ways.
	///
	/// ## Errors
	/// Errors when a store cannot be read or written, or a record keeps
	/// moving beneath the sync.
	pub async fn sync(&self, tables: &[SmolStr]) -> Result<LayerSyncReport> {
		let mut report = LayerSyncReport::default();
		self.sync_into(tables, &mut report).await?;
		report.xok()
	}

	/// [`sync`](Self::sync) adding what it did to `report`, which says so of
	/// one that failed too.
	///
	/// ## Errors
	/// Errors as [`sync`](Self::sync) does.
	pub async fn sync_into(
		&self,
		tables: &[SmolStr],
		report: &mut LayerSyncReport,
	) -> Result {
		let running = self.running();
		let _running = running.lock().await;
		// another tab of this browser may share the store, though never one
		// held in memory
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		let _held = match WebLock::is_supported()
			&& self.local.provider().id() != "memory"
		{
			true => Some(
				WebLock::acquire(&format!(
					"beet-layer-sync:{}",
					self.local.describe()
				))
				.await?,
			),
			false => None,
		};
		let races = &LayerRaces::new(&self.local, &self.upstream);
		// what a sync that stopped short wrote
		races.settle(self).await?;
		let mut marks = races.marks().await?;
		// a seed's mark goes up after its records, so one there says every
		// record of the seed was
		let seeds = SmolStr::from(SeededMark::COLLECTION.as_str());
		let (seeded, mut given) = match tables.contains(&seeds) {
			true => (
				Self::rows(&self.upstream, &seeds, default()).await?,
				// read before the records it is of, so one made meanwhile
				// waits for the next sync to take them up first
				Self::rows(&self.local, &seeds, default()).await?,
			),
			false => default(),
		};
		let ordered = tables
			.iter()
			.filter(|table| **table != seeds)
			.chain(tables.contains(&seeds).then_some(&seeds));
		for table in ordered {
			let is_seeded =
				seeded.contains_key(&TableKey::from(table.as_str()));
			// before the records, since a seed copied meanwhile is no record
			// neither side holds
			let begun = match is_seeded {
				true => self.kept(&BegunRecord::table_name(), table).await?,
				false => default(),
			};
			let mut local = match *table == seeds {
				true => core::mem::take(&mut given),
				false => Self::rows(&self.local, table, default()).await?,
			};
			let mut upstream =
				Self::rows(&self.upstream, table, Scan::default()).await?;
			let mut base = self.bases(table).await?;
			let marks = marks
				.extract_if(.., |(_, mark)| {
					mark.collection.as_str() == table.as_str()
				})
				.collect();
			let repaired = self
				.repair(races, table, marks, &local, &base, &mut upstream)
				.await?;
			let keys = local
				.keys()
				.chain(upstream.keys())
				.chain(base.keys())
				.cloned()
				.collect::<BTreeSet<_>>();
			// upstream was given the whole seed, so one of it that comes there
			// later was put back by another device
			for key in begun.keys().filter(|key| !keys.contains(key)) {
				self.forget_begun(table, key).await?;
			}
			for key in keys {
				let is_waiting = *table == seeds
					&& !upstream.contains_key(&key)
					&& report
						.refused
						.iter()
						.any(|(refused, ..)| refused == key.as_str());
				if is_waiting || self.is_left(table, &key) {
					continue;
				}
				let read = ReadRecord {
					local: local.remove(&key),
					upstream: upstream.remove(&key),
					base: base.remove(&key),
				};
				let is_merged = AtomicBool::new(false);
				let moved = self
					.sync_record(
						races, table, &key, read, is_seeded, &is_merged,
					)
					.await;
				// a merge landed here before upstream refused it, or was out
				// of reach, stays a merge
				let is_merged = is_merged.into_inner();
				if is_merged && moved.is_err() {
					report.merged.push((table.clone(), key.clone()));
				}
				let moved = match moved {
					Err(err) => {
						let reason = Self::refusal(&err).ok_or(err)?;
						report.refused.push((table.clone(), key, reason));
						continue;
					}
					_ if is_merged || repaired.contains(&key) => {
						&mut report.merged
					}
					Ok(Some(RecordMove::Pulled)) => &mut report.pulled,
					Ok(Some(RecordMove::Pushed)) => &mut report.pushed,
					Ok(None) => continue,
				};
				moved.push((table.clone(), key));
			}
		}
		races.settle(self).await?;
		races.release().await
	}

	/// The lock a sync of this local store holds while it runs.
	fn running(&self) -> Arc<async_lock::Mutex<()>> {
		let mut running = RUNNING.lock().unwrap();
		running.retain(|_, lock| lock.strong_count() > 0);
		let held = running.entry(self.local.identity()).or_default();
		held.upgrade().unwrap_or_else(|| {
			let lock = Arc::new(async_lock::Mutex::new(()));
			*held = Arc::downgrade(&lock);
			lock
		})
	}

	/// Why the one record `err` was met syncing is not synced, `None` where
	/// it says nothing of that record, ie upstream out of reach.
	fn refusal(err: &BevyError) -> Option<SmolStr> {
		let is_refused = err.is::<UnmergedRecord>()
			|| RecordBlobMissing::of(err).is_some()
			|| matches!(
				err.downcast_ref::<TableError>(),
				Some(TableError::Limit { .. })
			);
		#[cfg(feature = "atproto")]
		let is_refused = is_refused
			|| err
				.downcast_ref::<XrpcError>()
				.is_some_and(XrpcError::is_of_record);
		is_refused.then(|| err.to_string().trim().into())
	}

	/// Sync every collection either copy holds a record of, both ways, a
	/// table named by no NSID staying on this device, and one the syncs of a
	/// space keep there staying upstream.
	///
	/// ## Errors
	/// Errors where either copy cannot list its tables, and as
	/// [`sync`](Self::sync) does.
	pub async fn sync_all(&self) -> Result<LayerSyncReport> {
		let mut report = LayerSyncReport::default();
		self.sync_all_into(&mut report).await?;
		report.xok()
	}

	/// [`sync_all`](Self::sync_all) adding what it did to `report`, which says
	/// so of one that failed too.
	///
	/// ## Errors
	/// Errors as [`sync_all`](Self::sync_all) does.
	pub async fn sync_all_into(&self, report: &mut LayerSyncReport) -> Result {
		let kept = LayerRaces::upstream_tables();
		let tables = self
			.local
			.tables()
			.await?
			.into_iter()
			.chain(self.upstream.tables().await?)
			.filter(|table| Nsid::parse(table).is_ok() && !kept.contains(table))
			.collect::<BTreeSet<_>>();
		self.sync_into(&tables.into_iter().collect::<Vec<_>>(), report)
			.await
	}

	/// Sync the record at `key` of `table`, `read` what the sync read of it,
	/// read again for as long as either side moves beneath it. Where
	/// `is_seeded`, upstream was given every record of the collection's seed.
	/// `is_merged` is set once a merge lands here, whatever comes after.
	async fn sync_record(
		&self,
		races: &LayerRaces,
		table: &str,
		key: &TableKey,
		read: ReadRecord,
		is_seeded: bool,
		is_merged: &AtomicBool,
	) -> Result<Option<RecordMove>> {
		let first = Mutex::new(Some(read));
		ConflictRetry::default()
			.run(|| async {
				let first = first.lock().unwrap().take();
				let read = match first {
					Some(read) => read,
					None => self.read_record(table, key).await?,
				};
				self.try_record(races, table, key, read, is_seeded, is_merged)
					.await
			})
			.await
	}

	/// What each side holds of the record at `key` of `table`.
	async fn read_record(
		&self,
		table: &str,
		key: &TableKey,
	) -> Result<ReadRecord> {
		ReadRecord {
			local: self.local.get(table, key.clone()).await?,
			upstream: self.upstream.get(table, key.clone()).await?,
			base: self.base(table, key).await?,
		}
		.xok()
	}

	/// The record at `key` of `table` as it last synced.
	async fn base(
		&self,
		table: &str,
		key: &TableKey,
	) -> Result<Option<StoredRow>> {
		self.local
			.get(Self::BASE, Self::base_key(table, key))
			.await?
			.map(|row| StoredRow::new(key.clone(), row.into_row()))
			.transpose()
	}

	/// Sync the record at `key` of `table` over `read`, refused where either
	/// side moved since.
	async fn try_record(
		&self,
		races: &LayerRaces,
		table: &str,
		key: &TableKey,
		read: ReadRecord,
		is_seeded: bool,
		is_merged: &AtomicBool,
	) -> Result<Option<RecordMove>> {
		let (local, upstream, base) = (
			read.local.as_ref(),
			read.upstream.as_ref(),
			read.base.as_ref(),
		);
		let is_same = Self::cids(local) == Self::cids(upstream);
		if is_same && (local.is_none() || Self::cids(local) == Self::cids(base))
		{
			self.write_base(races, table, key, local, base).await?;
			return Ok(None);
		}
		let begun = match base {
			Some(_) => None,
			None => self.begun(table, key).await?,
		};
		// one put back since is this device's own, given or not
		let is_seeded = is_seeded
			&& !begun.as_ref().is_some_and(|begun| begun.is_user_made);
		let begun = begun.map(|begun| begun.stored()).transpose()?;
		let from = base.or(begun.as_ref());
		// upstream never having had one is no removal of it there
		let is_new = base.is_none() && upstream.is_none();
		if !is_same
			&& Self::cids(local) == Self::cids(from)
			&& (!is_new || is_seeded)
		{
			self.lay(
				races,
				table,
				key,
				upstream,
				local,
				[upstream, base],
				default(),
			)
			.await?;
			if upstream.is_none() && begun.is_some() {
				self.forget_begun(table, key).await?;
			}
			return Ok(Some(RecordMove::Pulled));
		}
		if !is_same && (is_new || Self::cids(upstream) == Self::cids(from)) {
			self.write_upstream(races, table, key, local, upstream)
				.await?;
			self.write_base(races, table, key, local, base).await?;
			if local.is_none() && begun.is_some() {
				self.forget_begun(table, key).await?;
			}
			return Ok(Some(RecordMove::Pushed));
		}
		// both changed, and to the same content each may have moved a counter
		// by as much
		let merged =
			self.merge(table, key, from, local, upstream, self.is_local_later)?;
		let merged = merged.as_ref();
		let lost = self.lost(table, key, from, [local, upstream], merged)?;
		// one removed there has nothing in it to merge twice, so what both
		// last had stays the base until this is there again
		let synced = upstream.or(base);
		self.lay(races, table, key, merged, local, [synced, base], lost)
			.await?;
		let is_pushed = Self::cids(merged) != Self::cids(upstream);
		if is_pushed || !is_same {
			is_merged.store(true, Ordering::Relaxed);
		}
		if is_pushed {
			self.write_upstream(races, table, key, merged, upstream)
				.await?;
		}
		self.write_base(races, table, key, merged, synced).await?;
		Ok(None)
	}

	/// Whether the record at `key` of `table` is left as each side has it.
	fn is_left(&self, table: &SmolStr, key: &TableKey) -> bool {
		self.left.contains(&(table.clone(), key.clone()))
	}

	/// Merge each version `marks` names that this device still holds back
	/// into `upstream`, the records of `table` there, answering the records
	/// written.
	async fn repair(
		&self,
		races: &LayerRaces,
		table: &SmolStr,
		marks: Vec<(Cid, ReplacedMark)>,
		local: &BTreeMap<TableKey, StoredRow>,
		base: &BTreeMap<TableKey, StoredRow>,
		upstream: &mut BTreeMap<TableKey, StoredRow>,
	) -> Result<BTreeSet<TableKey>> {
		let mut repaired = BTreeSet::new();
		// a write's own mark says what it was made from, so the older marks
		// of its record are answered over it and never before it
		let mut waiting = BTreeSet::new();
		for named in marks {
			let mark = &named.1;
			let key = &mark.record;
			if waiting.contains(key) || self.is_left(table, key) {
				continue;
			}
			let held = [base.get(key), local.get(key)]
				.into_iter()
				.flatten()
				.find(|row| row.cid() == &mark.cid)
				.cloned();
			let held = match held {
				Some(held) => Some(held),
				None => races.replaced(mark).await?,
			};
			let Some(held) = held else {
				if !LayerRaces::is_passed_over(mark) {
					waiting.insert(key.clone());
				}
				continue;
			};
			let there = Mutex::new(upstream.get(key).cloned());
			let answered = ConflictRetry::default()
				.run(|| async {
					let read = there.lock().unwrap().clone();
					let (base, current) = (mark.base()?, read.as_ref());
					let mut merged = self.merge(
						table,
						key,
						base.as_ref(),
						Some(&held),
						current,
						false,
					)?;
					// a mark may come long after, so gives back no permission
					// there is none of now, revoked since or never read
					if table == AuthorizationRecord::COLLECTION.as_str() {
						let of = |base: Option<&StoredRow>| {
							let merged = merged.as_ref();
							self.merge(table, key, base, merged, current, false)
						};
						merged = of(of(None)?.as_ref())?;
					}
					// kept before the answer, which lands elsewhere, and let
					// go where that was not this device's to make
					let lost = self.lost(
						table,
						key,
						base.as_ref(),
						[Some(&held), current],
						merged.as_ref(),
					)?;
					let kept = LostChanges::new(self.local.clone());
					let forgotten = lost
						.iter()
						.map(|lost| kept.forgotten(lost))
						.collect::<Vec<_>>();
					if !lost.is_empty() {
						let lost = lost
							.into_iter()
							.map(|lost| kept.kept(lost))
							.collect::<Result<Vec<_>>>()?;
						self.local.apply(lost).await?;
					}
					let answered = races
						.answer(&named, merged.as_ref(), read.as_ref())
						.await;
					if !matches!(answered, Ok(true)) && !forgotten.is_empty() {
						self.local.apply(forgotten).await?;
					}
					match answered {
						// another device's to answer, or its record moved
						Err(err) if TableError::is_conflict(&err) => {
							let now =
								self.upstream.get(table.as_str(), key.clone());
							*there.lock().unwrap() = now.await?;
							match races.is_answered(&named).await? {
								true => Ok(None),
								false => Err(err),
							}
						}
						answered => answered
							.map(|is_written| is_written.then_some(merged)),
					}
				})
				.await;
			let there = there.into_inner().unwrap();
			let answered = match answered {
				Ok(answered) => answered,
				Err(err) => {
					let reason = Self::refusal(&err).ok_or(err)?;
					warn!(
						"a change to {table}/{key} two devices raced to make \
						 is yet to be put back: {reason}"
					);
					waiting.insert(key.clone());
					None
				}
			};
			let there = match answered {
				Some(merged) => {
					repaired.insert(key.clone());
					merged
				}
				None => there,
			};
			match there {
				Some(row) => upstream.insert(key.clone(), row),
				None => upstream.remove(key),
			};
		}
		repaired.xok()
	}

	/// The rows of `table` in `store` within `scan`, by key.
	async fn rows(
		store: &TableStore,
		table: &str,
		scan: Scan,
	) -> Result<BTreeMap<TableKey, StoredRow>> {
		store
			.scan_all(table, scan)
			.await?
			.into_iter()
			.map(|row| (row.key().clone(), row))
			.collect::<BTreeMap<_, _>>()
			.xok()
	}

	/// Each record of `table` as it last synced, by its key in `table`.
	async fn bases(
		&self,
		table: &str,
	) -> Result<BTreeMap<TableKey, StoredRow>> {
		self.kept(Self::BASE, table).await
	}

	/// The rows of `kept`, a table this sync keeps for itself, of the records
	/// of `table`, by their key in it.
	async fn kept(
		&self,
		kept: &str,
		table: &str,
	) -> Result<BTreeMap<TableKey, StoredRow>> {
		let prefix = format!("{table}/");
		let scan = Scan {
			start: Bound::Included(TableKey::from(prefix.as_str())),
			end: Bound::Excluded(TableKey::from(format!("{table}0").as_str())),
			..default()
		};
		Self::rows(&self.local, kept, scan)
			.await?
			.into_values()
			.map(|row| {
				let (key, _, fields) = row.into_parts();
				let key = TableKey::from(&key.as_str()[prefix.len()..]);
				(key.clone(), StoredRow::new(key, fields)?).xok()
			})
			.collect()
	}

	/// What the record at `key` of `table`, with no version both sides had,
	/// was begun from ([`BegunRecord`]).
	async fn begun(
		&self,
		table: &str,
		key: &TableKey,
	) -> Result<Option<BegunRecord>> {
		self.local
			.table::<BegunRecord>()
			.get(BegunRecord::key_of(table, key))
			.await
	}

	/// Forget what the record at `key` of `table` was begun from, now that
	/// neither side has it.
	async fn forget_begun(&self, table: &str, key: &TableKey) -> Result {
		self.local
			.table::<BegunRecord>()
			.remove(BegunRecord::key_of(table, key))
			.await
	}

	/// The cid of `row`, `None` where it is absent.
	fn cids(row: Option<&StoredRow>) -> Option<&Cid> { row.map(StoredRow::cid) }

	/// What `merged` lets go of each of `sides`, this device's version and
	/// upstream's, both changed since `base`.
	fn lost(
		&self,
		table: &str,
		key: &TableKey,
		base: Option<&StoredRow>,
		sides: [Option<&StoredRow>; 2],
		merged: Option<&StoredRow>,
	) -> Result<Vec<LostChange>> {
		[true, false]
			.into_iter()
			.zip(sides)
			.filter_map(|(is_here, side)| {
				LostChange::of(
					table,
					key,
					is_here,
					self.collections.get(table),
					base,
					side,
					merged,
				)
				.transpose()
			})
			.collect()
	}

	/// `local` and `upstream`, both changed since `base`, merged as the
	/// type's docs say, the local value of a field both set where
	/// `is_local_later`, `None` where nothing is left of it.
	fn merge(
		&self,
		table: &str,
		key: &TableKey,
		base: Option<&StoredRow>,
		local: Option<&StoredRow>,
		upstream: Option<&StoredRow>,
		is_local_later: bool,
	) -> Result<Option<StoredRow>> {
		self.try_merge(table, key, base, local, upstream, is_local_later)
			.map_err(|err| UnmergedRecord(err.to_string().trim().into()).into())
	}

	fn try_merge(
		&self,
		table: &str,
		key: &TableKey,
		base: Option<&StoredRow>,
		local: Option<&StoredRow>,
		upstream: Option<&StoredRow>,
		is_local_later: bool,
	) -> Result<Option<StoredRow>> {
		let rkey = Rkey::parse(key.as_str())?;
		let value = |row: &StoredRow| {
			StoredRecord::from_row(
				rkey.clone(),
				row.row().clone().into_json_form(),
			)
			.map(|record| record.value)
		};
		let row = |value: Value| {
			StoredRecord {
				key: rkey.clone(),
				value,
				author: None,
				labels: Vec::new(),
			}
			.into_row(&Nsid::parse(table)?)
		};
		if table == AuthorizationRecord::COLLECTION.as_str() {
			let read = |row: Option<&StoredRow>| {
				row.map(|row| value(row)?.into_serde::<AuthorizationRecord>())
					.transpose()
			};
			return AuthorizationRecord::merge(
				read(base)?.as_ref(),
				read(local)?.as_ref(),
				read(upstream)?.as_ref(),
			)?
			.map(|merged| row(Value::from_serde(&merged)?))
			.transpose();
		}
		let (Some(local), Some(upstream)) = (local, upstream) else {
			return local.or(upstream).cloned().xok();
		};
		if table == PatchRecord::COLLECTION.as_str() {
			let patch = |row: &StoredRow| PatchRecord::read(&rkey, value(row)?);
			let merged = PatchRecord::merge(
				base.map(patch).transpose()?.as_ref(),
				&patch(local)?,
				&patch(upstream)?,
			);
			return row(Value::from_serde(&merged)?).map(Some);
		}
		let base = base.map(value).transpose()?;
		let (local, upstream) = (value(local)?, value(upstream)?);
		if let Some(decl) = self.collections.get(table) {
			return RecordOp::merge(
				decl,
				base.as_ref(),
				&local,
				&upstream,
				is_local_later,
			)?
			.xmap(row)
			.map(Some);
		}
		let (Value::Map(local), Value::Map(upstream)) = (&local, &upstream)
		else {
			bevybail!("a record of `{table}` is no map");
		};
		Map::merge_three_way(
			base.as_ref().and_then(|base| base.as_map().ok()),
			local,
			upstream,
			is_local_later,
		)
		.xmap(Value::Map)
		.xmap(row)
		.map(Some)
	}

	/// Write `row` here at `key` over `local`, with `synced` as the record
	/// last synced over `base`, both or neither: refused where the user wrote
	/// it since.
	async fn lay(
		&self,
		races: &LayerRaces,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		local: Option<&StoredRow>,
		[synced, base]: [Option<&StoredRow>; 2],
		lost: Vec<LostChange>,
	) -> Result {
		let kept = LostChanges::new(self.local.clone());
		let mut writes = lost
			.into_iter()
			.map(|lost| kept.kept(lost))
			.collect::<Result<Vec<_>>>()?;
		if Self::cids(row) != Self::cids(local) {
			writes.push(Self::write(table, key, row, local));
		}
		if Self::cids(synced) != Self::cids(base) {
			if let Some(base) = base {
				races.hold(table, base).await?;
			}
			writes.extend(self.base_writes(table, key, synced, base).await?);
		}
		match writes.is_empty() {
			true => OK,
			false => self.local.apply(writes).await,
		}
	}

	/// The write leaving `row` at `key` of `table` over `read`.
	pub(super) fn write(
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
	) -> TableWrite {
		let precondition = Precondition::over(Self::cids(read));
		match row {
			Some(row) => TableWrite::Put {
				table: SmolStr::from(table).into(),
				row: row.clone(),
				precondition,
			},
			None => TableWrite::Remove {
				table: SmolStr::from(table).into(),
				key: key.clone(),
				precondition,
			},
		}
	}

	/// The writes keeping `synced` as the record at `key` last synced over
	/// `base`, and what it was begun from no longer: refused where another
	/// sync here moved it since.
	async fn base_writes(
		&self,
		table: &str,
		key: &TableKey,
		synced: Option<&StoredRow>,
		base: Option<&StoredRow>,
	) -> Result<Vec<TableWrite>> {
		let key = Self::base_key(table, key);
		let row = |row: Option<&StoredRow>| {
			row.map(|row| StoredRow::new(key.clone(), row.row().clone()))
				.transpose()
		};
		let mut writes = vec![Self::write(
			Self::BASE,
			&key,
			row(synced)?.as_ref(),
			row(base)?.as_ref(),
		)];
		let begun = self.local.table::<BegunRecord>();
		if synced.is_some() && begun.exists(key.clone()).await? {
			writes.push(begun.remove_write(key, Precondition::Any));
		}
		writes.xok()
	}

	/// The key [`BASE`](Self::BASE) keeps the record at `key` of `table` at.
	fn base_key(table: &str, key: &TableKey) -> TableKey {
		TableKey::from(format!("{table}/{key}").as_str())
	}

	/// Write `row` upstream at `key` over `read`, the row this sync read
	/// there, refused where upstream moved since.
	async fn write_upstream(
		&self,
		races: &LayerRaces,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
	) -> Result {
		let receipt = races.note(table, key, row, read, true).await?;
		let written = match (Self::write(table, key, row, read), receipt) {
			(write, Some(receipt)) => {
				self.upstream.apply(vec![write, receipt]).await
			}
			// one write asks less of a store than a batch
			(
				TableWrite::Put {
					row, precondition, ..
				},
				None,
			) => self.upstream.put(table, row, precondition).await,
			(
				TableWrite::Remove {
					key, precondition, ..
				},
				None,
			) => self.upstream.remove(table, key, precondition).await,
		};
		if written.as_ref().is_err_and(|err| {
			TableError::is_conflict(err) || Self::refusal(err).is_some()
		}) {
			races.refused(table, key).await?;
		}
		written
	}

	/// Keep `wrote`, which this device wrote upstream at `key`, as the record
	/// last synced, where a sync stopped before it did.
	pub(super) async fn landed(
		&self,
		races: &LayerRaces,
		table: &str,
		key: &TableKey,
		wrote: Option<&StoredRow>,
	) -> Result {
		let base = self.base(table, key).await?;
		self.write_base(races, table, key, wrote, base.as_ref())
			.await
	}

	/// Keep `synced` as the record at `key` last synced, over `base`, which is
	/// held a while where a race may have replaced it. The write that made it
	/// so upstream is answered.
	async fn write_base(
		&self,
		races: &LayerRaces,
		table: &str,
		key: &TableKey,
		synced: Option<&StoredRow>,
		base: Option<&StoredRow>,
	) -> Result {
		if Self::cids(synced) == Self::cids(base) {
			return OK;
		}
		if let Some(base) = base {
			races.hold(table, base).await?;
		}
		let mut writes = self.base_writes(table, key, synced, base).await?;
		writes.extend(races.answered(table, key));
		self.local.apply(writes).await
	}
}

#[cfg(test)]
mod test {
	use super::LayerRaces;
	use crate::prelude::*;
	use alloc::sync::Arc;
	use beet_core::prelude::*;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::Ordering;

	fn tables() -> Vec<SmolStr> {
		vec![PatchRecord::COLLECTION.as_str().into()]
	}

	fn store() -> TableStore { TableStore::new(InMemoryTableStore::default()) }

	/// Set `fields` of the theme on `device` at `secs`.
	async fn set(device: &TableStore, fields: Value, secs: i64) {
		let patch = PatchRecord::parse(
			"main.bsx#0/org.beet.ui#theme",
			PatchOp::Set(fields),
		)
		.unwrap()
		.with_written(Timestamp::from_secs(secs));
		let row = AtprotoValue::try_from(Value::from_serde(&patch).unwrap())
			.unwrap()
			.into_record(&PatchRecord::COLLECTION)
			.unwrap()
			.into_wire()
			.xmap(Row::from_value)
			.unwrap();
		device
			.put(
				PatchRecord::COLLECTION.as_str(),
				StoredRow::new(patch.rkey(), row).unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
	}

	/// The theme's set fields on `device`.
	async fn theme(device: &TableStore) -> Value {
		let rows = device
			.scan_all(PatchRecord::COLLECTION.as_str(), Scan::default())
			.await
			.unwrap();
		let row = rows.into_iter().next().unwrap();
		let rkey = Rkey::parse(row.key().as_str()).unwrap();
		let patch = PatchRecord::read(
			&rkey,
			AtprotoValue::from_wire(row.into_row().into_json_form())
				.unwrap()
				.decode(),
		)
		.unwrap();
		match patch.op() {
			PatchOp::Set(value) => value.clone(),
			other => panic!("{other:?}"),
		}
	}

	#[beet_core::test]
	async fn two_devices_set_different_fields() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let laptop_sync = LayerSync::new(laptop.clone(), upstream.clone());
		let phone_sync = LayerSync::new(phone.clone(), upstream.clone());
		// offline, each sets one field of the theme
		set(&laptop, value!({ "hue": 300 }), 1).await;
		set(&phone, value!({ "contrast": "high" }), 2).await;
		laptop_sync
			.sync(&tables())
			.await
			.unwrap()
			.pushed
			.len()
			.xpect_eq(1);
		phone_sync
			.sync(&tables())
			.await
			.unwrap()
			.merged
			.len()
			.xpect_eq(1);
		laptop_sync
			.sync(&tables())
			.await
			.unwrap()
			.pulled
			.len()
			.xpect_eq(1);
		for device in [&laptop, &phone, &upstream] {
			theme(device)
				.await
				.xpect_eq(value!({ "contrast": "high", "hue": 300 }));
		}
		// and a sync with nothing new moves nothing
		phone_sync
			.sync(&tables())
			.await
			.unwrap()
			.is_empty()
			.xpect_true();
	}

	#[beet_core::test]
	async fn the_later_write_wins_a_field() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let laptop_sync = LayerSync::new(laptop.clone(), upstream.clone());
		let phone_sync = LayerSync::new(phone.clone(), upstream.clone());
		set(&laptop, value!({ "hue": 1, "contrast": "low" }), 1).await;
		laptop_sync.sync(&tables()).await.unwrap();
		phone_sync.sync(&tables()).await.unwrap();
		// both set hue offline, the phone later, though the laptop syncs last
		set(&phone, value!({ "hue": 3, "contrast": "low" }), 3).await;
		set(&laptop, value!({ "hue": 2, "contrast": "low" }), 2).await;
		phone_sync.sync(&tables()).await.unwrap();
		laptop_sync.sync(&tables()).await.unwrap();
		phone_sync.sync(&tables()).await.unwrap();
		for device in [&laptop, &phone, &upstream] {
			theme(device)
				.await
				.xpect_eq(value!({ "contrast": "low", "hue": 3 }));
		}
	}

	/// A removal synced from one device removes the record on the other,
	/// whose base remembered it.
	#[beet_core::test]
	async fn syncs_a_removal() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let laptop_sync = LayerSync::new(laptop.clone(), upstream.clone());
		let phone_sync = LayerSync::new(phone.clone(), upstream.clone());
		set(&laptop, value!({ "hue": 1 }), 1).await;
		laptop_sync.sync(&tables()).await.unwrap();
		phone_sync.sync(&tables()).await.unwrap();
		let key = phone
			.scan_all(PatchRecord::COLLECTION.as_str(), Scan::default())
			.await
			.unwrap()[0]
			.key()
			.clone();
		phone
			.remove(PatchRecord::COLLECTION.as_str(), key, Precondition::Any)
			.await
			.unwrap();
		phone_sync
			.sync(&tables())
			.await
			.unwrap()
			.pushed
			.len()
			.xpect_eq(1);
		laptop_sync
			.sync(&tables())
			.await
			.unwrap()
			.pulled
			.len()
			.xpect_eq(1);
		laptop
			.scan_all(PatchRecord::COLLECTION.as_str(), Scan::default())
			.await
			.unwrap()
			.xpect_empty();
	}

	/// The beetmania likes table, a counter `count` beside a `note`.
	const LIKES: &str = "org.beet.beetmania.likes";

	fn likes_decl() -> CollectionDecl {
		let field = |name: &str, schema: ValueSchema| {
			NamedFieldSchema::new(name, schema).with_on_missing(OnMissing::Zero)
		};
		let mut decl = CollectionDecl::table(
			Nsid::parse(LIKES).unwrap(),
			RecordKeyKind::Literal(Rkey::SELF),
			ValueSchema::Struct(StructSchema {
				fields: vec![
					field("count", ValueSchema::I64(default())),
					field("note", ValueSchema::String(default())),
					field("title", ValueSchema::String(default())),
				],
				..default()
			}),
		);
		decl.owner = Owner::User;
		decl.grants.fields.insert("count".into(), FieldGrants {
			set: None,
			increment: Some(vec![Grantee::Nobody]),
			decrement: Some(vec![Grantee::Nobody]),
		});
		decl
	}

	/// Write `value` as the likes record on `device`.
	async fn like(device: &TableStore, value: Value) {
		let row = AtprotoValue::try_from(value)
			.unwrap()
			.into_record(&Nsid::parse(LIKES).unwrap())
			.unwrap()
			.into_wire()
			.xmap(Row::from_value)
			.unwrap();
		device
			.put(
				LIKES,
				StoredRow::new(Rkey::SELF, row).unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
	}

	/// The likes record on `device`, its `$type` dropped.
	async fn likes(device: &TableStore) -> Value {
		let row = device.get(LIKES, Rkey::SELF).await.unwrap().unwrap();
		let mut value =
			AtprotoValue::from_wire(row.into_row().into_json_form())
				.unwrap()
				.decode();
		if let Value::Map(map) = &mut value {
			map.remove("$type");
		}
		value
	}

	/// Two devices' offline increments both count after they sync, while
	/// every other field takes the device syncing last.
	#[beet_core::test]
	async fn offline_increments_sum() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let sync = |device: &TableStore| {
			LayerSync::new(device.clone(), upstream.clone())
				.with_collection(likes_decl())
		};
		let tables = vec![SmolStr::from(LIKES)];
		like(&laptop, value!({ "count": 0, "note": "" })).await;
		sync(&laptop).sync(&tables).await.unwrap();
		sync(&phone).sync(&tables).await.unwrap();
		// offline, the laptop likes twice and the phone three times
		like(&laptop, value!({ "count": 2, "note": "laptop" })).await;
		like(&phone, value!({ "count": 3, "note": "phone" })).await;
		sync(&laptop)
			.sync(&tables)
			.await
			.unwrap()
			.pushed
			.len()
			.xpect_eq(1);
		sync(&phone)
			.sync(&tables)
			.await
			.unwrap()
			.merged
			.len()
			.xpect_eq(1);
		sync(&laptop)
			.sync(&tables)
			.await
			.unwrap()
			.pulled
			.len()
			.xpect_eq(1);
		for device in [&laptop, &phone, &upstream] {
			likes(device)
				.await
				.xpect_eq(value!({ "count": 5, "note": "phone" }));
		}
	}

	/// Two devices liking as much are two likes, and one that removed what
	/// the others liked loses to both.
	#[beet_core::test]
	async fn the_same_like_on_two_devices_is_two() {
		let upstream = store();
		let devices = [store(), store(), store()];
		let sync = async |device: &TableStore| {
			LayerSync::new(device.clone(), upstream.clone())
				.with_collection(likes_decl())
				.sync(&[LIKES.into()])
				.await
				.unwrap()
		};
		let [laptop, phone, tablet] = &devices;
		like(laptop, value!({ "count": 0, "note": "" })).await;
		for device in &devices {
			sync(device).await;
		}
		for is_removed in [false, true] {
			let count = likes(laptop).await["count"].as_i64().unwrap();
			if is_removed {
				tablet
					.remove(LIKES, Rkey::SELF, Precondition::Any)
					.await
					.unwrap();
				sync(tablet).await;
			}
			for device in [laptop, phone] {
				like(device, value!({ "count": (count + 1), "note": "" }))
					.await;
			}
			for device in [laptop, phone, laptop, tablet] {
				sync(device).await;
			}
			for device in &devices {
				likes(device)
					.await
					.xpect_eq(value!({ "count": (count + 2), "note": "" }));
				sync(device).await.is_empty().xpect_true();
			}
		}
	}

	/// A device stopped at any step counts each like once, its own and the
	/// other's, where a host keeps its preconditions and where it does not.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_sync_stopped_counts_once() {
		for is_plain in [true, false] {
			for has_liked in [true, false] {
				for writes in 1..8 {
					let racing = Racing::new().await;
					let upstream = match is_plain {
						true => {
							let plain = store();
							for device in [&racing.laptop, &racing.phone] {
								// begun again with the plain one
								for table in LayerSync::tables() {
									for row in device
										.scan_all(table.as_str(), default())
										.await
										.unwrap()
									{
										device
											.remove(
												table.as_str(),
												row.key().clone(),
												Precondition::Any,
											)
											.await
											.unwrap();
									}
								}
							}
							plain
						}
						false => TableStore::new(racing.upstream.clone()),
					};
					let sync = async |device: TableStore| {
						LayerSync::new(device, upstream.clone())
							.with_collection(likes_decl())
							.sync(&[LIKES.into()])
							.await
					};
					let Racing { laptop, phone, .. } = &racing;
					let count = |count: i64| value!({ "count": count, "note": "", "title": "" });
					sync(laptop.clone()).await.unwrap();
					sync(phone.clone()).await.unwrap();
					like(laptop, count(3)).await;
					sync(laptop.clone()).await.unwrap();
					let own = i64::from(has_liked);
					if has_liked {
						like(phone, count(1)).await;
					}
					let stopping = FaultyTableStore::over(phone.clone())
						.stop_after(writes);
					sync(TableStore::new(stopping)).await.ok();
					let held = likes(phone).await["count"].as_i64().unwrap();
					like(phone, count(held + 1)).await;
					for device in [phone, laptop, phone] {
						sync(device.clone()).await.unwrap();
					}
					for device in [phone, laptop, &upstream] {
						likes(device).await.xpect_eq(count(4 + own));
					}
				}
			}
		}
	}

	/// Two devices syncing with one space, whose host lets a race through.
	struct Racing {
		upstream: FaultyTableStore,
		laptop: TableStore,
		phone: TableStore,
	}

	impl Racing {
		/// Both having synced a record nobody liked.
		async fn new() -> Self {
			let did = Did::parse("did:plc:xfhml5eyathkdgloyiresv4d").unwrap();
			let space = EmulatorPds::new(did.clone(), BlobStore::temp())
				.xmap(Pds::new)
				.space(SpaceRef::package(did, "beetmania").unwrap())
				.unwrap();
			space.create_space().await.unwrap();
			let this = Self {
				upstream: FaultyTableStore::new(PdsTableStore::new(space)),
				laptop: store(),
				phone: store(),
			};
			let start = value!({ "count": 0, "note": "", "title": "" });
			like(&this.laptop, start).await;
			this.sync(&this.laptop).await;
			this.sync(&this.phone).await;
			this
		}

		async fn sync(&self, device: &TableStore) -> LayerSyncReport {
			Self::sync_with(device.clone(), self.upstream.clone()).await
		}

		async fn sync_with(
			device: TableStore,
			upstream: FaultyTableStore,
		) -> LayerSyncReport {
			LayerSync::new(device, TableStore::new(upstream))
				.with_collection(likes_decl())
				.sync(&[LIKES.into()])
				.await
				.unwrap()
		}

		/// Sync `late`, every sync of `first` landing between its next write
		/// being checked and landing.
		async fn race(&self, late: &TableStore, first: &TableStore) {
			let (first, upstream) = (first.clone(), self.upstream.clone());
			self.upstream.race(async move {
				Self::sync_with(first, upstream).await;
			});
			self.sync(late).await;
		}

		/// The marks and the devices' own rows left, once both have synced to
		/// the same record.
		async fn settled(&self) -> Value {
			let laptop = likes(&self.laptop).await;
			likes(&self.phone).await.xpect_eq(laptop.clone());
			likes(&TableStore::new(self.upstream.clone()))
				.await
				.xpect_eq(laptop.clone());
			TableStore::new(self.upstream.clone())
				.scan_all("org.beet.core.replaced", default())
				.await
				.unwrap()
				.xpect_empty();
			for device in [&self.laptop, &self.phone] {
				device
					.scan_all("sync_written", default())
					.await
					.unwrap()
					.xpect_empty();
				self.sync(device).await.is_empty().xpect_true();
			}
			laptop
		}
	}

	/// The phone's write replaces one of the laptop's it never read, which
	/// the laptop, still holding it, merges back.
	#[beet_core::test]
	async fn a_version_replaced_unread_is_merged_back() {
		let racing = Racing::new().await;
		let Racing { laptop, phone, .. } = &racing;
		like(laptop, value!({ "count": 2, "note": "", "title": "beets" }))
			.await;
		like(phone, value!({ "count": 3, "note": "phone", "title": "" })).await;
		racing.race(phone, laptop).await;
		// the laptop's is gone until it syncs
		likes(phone)
			.await
			.xpect_eq(value!({ "count": 3, "note": "phone", "title": "" }));
		racing.sync(laptop).await.merged.len().xpect_eq(1);
		racing.sync(phone).await.pulled.len().xpect_eq(1);
		racing.settled().await.xpect_eq(
			value!({ "count": 5, "note": "phone", "title": "beets" }),
		);
	}

	/// A like replaced unread by another device's leaving the same count is
	/// one more all the same.
	#[beet_core::test]
	async fn the_same_like_raced_is_two() {
		let racing = Racing::new().await;
		let Racing { laptop, phone, .. } = &racing;
		let once = value!({ "count": 1, "note": "", "title": "" });
		like(laptop, once.clone()).await;
		like(phone, once).await;
		racing.race(phone, laptop).await;
		for device in [laptop, phone, laptop] {
			racing.sync(device).await;
		}
		racing
			.settled()
			.await
			.xpect_eq(value!({ "count": 2, "note": "", "title": "" }));
	}

	/// The laptop merges its version back and stops at any step, the phone
	/// writing over what it merged unread: no change is lost.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_version_merged_back_and_replaced_is_merged_back() {
		for writes in 1..8 {
			let racing = Racing::new().await;
			let Racing {
				laptop,
				phone,
				upstream,
			} = &racing;
			like(laptop, value!({ "count": 2, "note": "", "title": "beets" }))
				.await;
			like(phone, value!({ "count": 3, "note": "phone", "title": "" }))
				.await;
			racing.race(phone, laptop).await;
			like(phone, value!({ "count": 4, "note": "again", "title": "" }))
				.await;
			let stopping =
				FaultyTableStore::over(laptop.clone()).stop_after(writes);
			let there = upstream.clone();
			upstream.race(async move {
				LayerSync::new(
					TableStore::new(stopping),
					TableStore::new(there),
				)
				.with_collection(likes_decl())
				.sync(&[LIKES.into()])
				.await
				.ok();
			});
			racing.sync(phone).await;
			for device in [laptop, phone, laptop, phone] {
				racing.sync(device).await;
			}
			racing.settled().await.xpect_eq(value!({
				"count": 6, "note": "again", "title": "beets"
			}));
		}
	}

	/// The laptop took the phone's version before the mark came, and changed
	/// it since, so merges back what it replaced here.
	#[beet_core::test]
	async fn a_version_replaced_here_is_merged_back() {
		let racing = Racing::new().await;
		let Racing {
			laptop,
			phone,
			upstream,
		} = &racing;
		like(laptop, value!({ "count": 2, "note": "", "title": "beets" }))
			.await;
		like(phone, value!({ "count": 3, "note": "phone", "title": "" })).await;
		// the phone stops as its write lands, before it reads the log
		let (first, there) = (laptop.clone(), upstream.clone());
		upstream.race(async move {
			Racing::sync_with(first, there).await;
		});
		// having named itself and noted the write
		let stopping = FaultyTableStore::over(phone.clone()).stop_after(2);
		LayerSync::new(
			TableStore::new(stopping),
			TableStore::new(upstream.clone()),
		)
		.with_collection(likes_decl())
		.sync(&[LIKES.into()])
		.await
		.unwrap_err();
		racing.sync(laptop).await.pulled.len().xpect_eq(1);
		like(
			laptop,
			value!({ "count": 4, "note": "phone", "title": "", "more": 1 }),
		)
		.await;
		racing.sync(laptop).await;
		racing.sync(phone).await;
		racing.sync(laptop).await;
		racing.sync(phone).await;
		racing.settled().await.xpect_eq(value!({
			"count": 6, "more": 1, "note": "phone", "title": "beets"
		}));
	}

	/// The phone merges the laptop's change, is refused as the laptop writes
	/// again, and merges that too, each like counted once.
	#[beet_core::test]
	async fn a_merge_refused_begins_again() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let sync = async |device: &TableStore, upstream: TableStore| {
			LayerSync::new(device.clone(), upstream)
				.with_collection(likes_decl())
				.sync(&[LIKES.into()])
				.await
				.unwrap()
		};
		like(&laptop, value!({ "count": 1, "note": "" })).await;
		like(&phone, value!({ "count": 1, "note": "phone" })).await;
		sync(&laptop, upstream.clone()).await;
		like(&laptop, value!({ "count": 2, "note": "" })).await;
		// refused once, the laptop's second like landing before it retries
		let moving = FaultyTableStore::over(upstream.clone())
			.with_fault(TableOp::Apply, TableFault::Conflict);
		LayerSync::new(phone.clone(), TableStore::new(moving))
			.with_collection(likes_decl())
			.sync(&[LIKES.into()])
			.await
			.unwrap_err();
		sync(&laptop, upstream.clone()).await;
		sync(&phone, upstream.clone()).await;
		sync(&laptop, upstream.clone()).await;
		for device in [&laptop, &phone, &upstream] {
			likes(device)
				.await
				.xpect_eq(value!({ "count": 3, "note": "phone" }));
		}
	}

	/// Each device replaces a version of the other's, and neither change is
	/// lost whichever syncs first after.
	#[beet_core::test]
	async fn devices_replacing_each_other_both_keep_their_changes() {
		for first in [0, 1] {
			let racing = Racing::new().await;
			let Racing {
				laptop,
				phone,
				upstream,
			} = &racing;
			like(laptop, value!({ "count": 2, "note": "", "title": "beets" }))
				.await;
			let of_phone = value!({ "count": 3, "note": "phone", "title": "" });
			like(phone, of_phone.clone()).await;
			let wait = async |is_come: Arc<AtomicBool>| {
				while !is_come.load(Ordering::SeqCst) {
					futures_lite::future::yield_now().await;
				}
			};
			let (is_written, is_checked) = (
				Arc::new(AtomicBool::default()),
				Arc::new(AtomicBool::default()),
			);
			// the laptop writes and the phone's write waits, checked, until the
			// laptop's next is checked too
			upstream.race({
				let (laptop, upstream) = (laptop.clone(), upstream.clone());
				let (is_written, is_checked) =
					(is_written.clone(), is_checked.clone());
				async move {
					Racing::sync_with(laptop, upstream).await;
					is_written.store(true, Ordering::SeqCst);
					wait(is_checked).await;
				}
			});
			let changes_again = async {
				wait(is_written).await;
				let next =
					value!({ "count": 3, "note": "", "title": "beets!" });
				like(laptop, next).await;
				let there = TableStore::new(upstream.clone());
				upstream.race(async move {
					is_checked.store(true, Ordering::SeqCst);
					while likes(&there).await != of_phone {
						futures_lite::future::yield_now().await;
					}
				});
				racing.sync(laptop).await;
			};
			futures_lite::future::zip(racing.sync(phone), changes_again).await;
			let devices = [laptop, phone];
			for turn in 0..5 {
				racing.sync(devices[(first + turn) % 2]).await;
			}
			racing.settled().await.xpect_eq(value!({
				"count": 6, "note": "phone", "title": "beets!"
			}));
		}
	}

	/// A removal that replaced a change unread gives way to it.
	#[beet_core::test]
	async fn a_change_removed_unread_is_put_back() {
		let racing = Racing::new().await;
		let Racing { laptop, phone, .. } = &racing;
		let changed = value!({ "count": 2, "note": "", "title": "beets" });
		like(laptop, changed.clone()).await;
		phone
			.remove(LIKES, Rkey::SELF, Precondition::Any)
			.await
			.unwrap();
		racing.race(phone, laptop).await;
		racing.sync(laptop).await;
		racing.sync(phone).await;
		racing.settled().await.xpect_eq(changed);
	}

	/// Whichever side a field both changed is taken from, the other's words
	/// are kept on the device that merged them, with whose they were, through
	/// more syncs, until they are put back, which every device then has, or
	/// let go.
	#[beet_core::test]
	async fn keeps_the_words_that_lost() {
		for is_local_later in [true, false] {
			for is_declared in [true, false] {
				let upstream = store();
				let (laptop, phone) = (store(), store());
				let sync = async |device: &TableStore| {
					let mut sync =
						LayerSync::new(device.clone(), upstream.clone());
					if is_declared {
						sync = sync.with_collection(likes_decl());
					}
					sync.is_local_later = is_local_later;
					sync.sync_all().await.unwrap();
				};
				let note = async |device: &TableStore, note: &str| {
					like(device, value!({ "note": note, "title": "garden" }))
						.await
				};
				let notes = async || {
					let mut notes = Vec::new();
					for device in [&laptop, &phone, &upstream] {
						notes.push(
							likes(device).await["note"]
								.as_str()
								.unwrap()
								.to_string(),
						);
					}
					notes
				};
				let (won, lost) = match is_local_later {
					true => ("at nine", "at five"),
					false => ("at five", "at nine"),
				};
				note(&laptop, "").await;
				sync(&laptop).await;
				sync(&phone).await;
				note(&laptop, "at nine").await;
				note(&phone, "at five").await;
				sync(&phone).await;
				sync(&laptop).await;
				sync(&laptop).await;
				sync(&phone).await;
				notes().await.xpect_eq(vec![won; 3]);

				LostChanges::new(phone.clone())
					.list()
					.await
					.unwrap()
					.xpect_empty();
				let kept = LostChanges::new(laptop.clone());
				let changes = kept.list().await.unwrap();
				changes.len().xpect_eq(1);
				changes[0].is_here.xpect_eq(!is_local_later);
				changes[0]
					.lost_fields()
					.unwrap()
					.xpect_eq(vec![("note".into(), Value::str(lost))]);

				// let go, it can't be put back, and put back it is everywhere
				kept.let_go(&changes[0]).await.unwrap();
				kept.put_back(&changes[0]).await.unwrap();
				notes().await.xpect_eq(vec![won; 3]);
				let again = laptop.table::<LostChange>();
				again.put(changes[0].clone()).await.unwrap();
				kept.put_back(&changes[0]).await.unwrap();
				kept.list().await.unwrap().xpect_empty();
				sync(&laptop).await;
				sync(&phone).await;
				notes().await.xpect_eq(vec![lost; 3]);
				LostChanges::new(phone.clone())
					.list()
					.await
					.unwrap()
					.xpect_empty();
			}
		}
	}

	/// Words written since the merge are kept in their turn as those that lost
	/// are put back, and a record changed since is not removed again unseen.
	#[beet_core::test]
	async fn puts_back_over_no_later_words_unkept() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let sync = async |device: &TableStore| {
			LayerSync::new(device.clone(), upstream.clone())
				.sync_all()
				.await
				.unwrap();
		};
		let note = async |device: &TableStore, note: &str| {
			like(device, value!({ "note": note })).await
		};
		note(&laptop, "").await;
		sync(&laptop).await;
		sync(&phone).await;
		note(&laptop, "at nine").await;
		note(&phone, "at five").await;
		sync(&phone).await;
		sync(&laptop).await;
		// and the other device writes again before it is answered
		sync(&phone).await;
		note(&phone, "at six").await;
		sync(&phone).await;
		sync(&laptop).await;
		likes(&laptop).await.xpect_eq(value!({ "note": "at six" }));

		let kept = LostChanges::new(laptop.clone());
		let lost = async || {
			let mut lost = Vec::new();
			for change in kept.list().await.unwrap() {
				for (_, words) in change.lost_fields().unwrap() {
					lost.push(words.to_string());
				}
			}
			lost
		};
		lost().await.xpect_eq(vec!["at five"]);
		kept.put_back(&kept.list().await.unwrap()[0]).await.unwrap();
		likes(&laptop).await.xpect_eq(value!({ "note": "at five" }));
		lost().await.xpect_eq(vec!["at six"]);
		kept.put_back(&kept.list().await.unwrap()[0]).await.unwrap();
		likes(&laptop).await.xpect_eq(value!({ "note": "at six" }));
		lost().await.xpect_empty();

		// a removal undone, and the record written again
		sync(&laptop).await;
		sync(&phone).await;
		phone
			.remove(LIKES, Rkey::SELF, Precondition::Any)
			.await
			.unwrap();
		sync(&phone).await;
		note(&laptop, "at seven").await;
		sync(&laptop).await;
		note(&laptop, "at eight").await;
		let again =
			async || kept.put_back(&kept.list().await.unwrap()[0]).await;
		again()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("changed since");
		likes(&laptop)
			.await
			.xpect_eq(value!({ "note": "at eight" }));
		again().await.unwrap();
		laptop
			.get(LIKES, Rkey::SELF)
			.await
			.unwrap()
			.is_none()
			.xpect_true();
		kept.list().await.unwrap().xpect_empty();
	}

	/// Two devices changing different fields, or both making one change, lose
	/// nothing, and neither do two counts.
	#[beet_core::test]
	async fn keeps_nothing_where_nothing_lost() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let sync = async |device: &TableStore| {
			LayerSync::new(device.clone(), upstream.clone())
				.with_collection(likes_decl())
				.sync_all()
				.await
				.unwrap();
		};
		like(&laptop, value!({ "count": 0, "note": "", "title": "" })).await;
		sync(&laptop).await;
		sync(&phone).await;
		like(
			&laptop,
			value!({ "count": 1, "note": "one", "title": "same" }),
		)
		.await;
		like(&phone, value!({ "count": 2, "note": "", "title": "same" })).await;
		sync(&phone).await;
		sync(&laptop).await;
		likes(&laptop)
			.await
			.xpect_eq(value!({ "count": 3, "note": "one", "title": "same" }));
		LostChanges::new(laptop).list().await.unwrap().xpect_empty();
	}

	/// A removal another device's change undid is kept where the two met, with
	/// whose it was, and made again it is gone from every device.
	#[beet_core::test]
	async fn keeps_a_removal_that_was_undone() {
		for is_removal_first in [true, false] {
			let upstream = store();
			let (laptop, phone) = (store(), store());
			let sync = async |device: &TableStore| {
				LayerSync::new(device.clone(), upstream.clone())
					.sync_all()
					.await
					.unwrap();
			};
			like(&laptop, value!({ "note": "water" })).await;
			sync(&laptop).await;
			sync(&phone).await;
			phone
				.remove(LIKES, Rkey::SELF, Precondition::Any)
				.await
				.unwrap();
			like(&laptop, value!({ "note": "water twice" })).await;
			let (first, last) = match is_removal_first {
				true => (&phone, &laptop),
				false => (&laptop, &phone),
			};
			sync(first).await;
			sync(last).await;
			sync(first).await;
			for device in [&laptop, &phone] {
				likes(device)
					.await
					.xpect_eq(value!({ "note": "water twice" }));
			}
			LostChanges::new(first.clone())
				.list()
				.await
				.unwrap()
				.xpect_empty();
			let kept = LostChanges::new(last.clone());
			let changes = kept.list().await.unwrap();
			changes.len().xpect_eq(1);
			changes[0].lost_fields().unwrap().xpect_empty();
			changes[0].record_value().unwrap()["note"]
				.xpect_eq(Value::str("water twice"));
			matches!(changes[0].change, LostEdit::Remove { .. }).xpect_true();
			changes[0].is_here.xpect_eq(!is_removal_first);
			kept.put_back(&changes[0]).await.unwrap();
			sync(last).await;
			sync(first).await;
			for store in [&laptop, &phone, &upstream] {
				store
					.get(LIKES, Rkey::SELF)
					.await
					.unwrap()
					.is_none()
					.xpect_true();
			}
		}
	}

	/// Two devices offline each set one field of one plain record, and both
	/// fields land, where both set one the device syncing last winning it.
	#[beet_core::test]
	async fn two_devices_change_one_record() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let sync = |device: &TableStore| {
			LayerSync::new(device.clone(), upstream.clone())
		};
		like(&laptop, value!({ "note": "", "hue": 0.5, "size": 1 })).await;
		sync(&laptop).sync_all().await.unwrap();
		sync(&phone).sync_all().await.unwrap();
		like(
			&laptop,
			value!({ "note": "laptop", "hue": 0.25, "size": 1 }),
		)
		.await;
		like(&phone, value!({ "note": "phone", "hue": 0.5, "size": 2 })).await;
		sync(&laptop).sync_all().await.unwrap();
		sync(&phone)
			.sync_all()
			.await
			.unwrap()
			.merged
			.len()
			.xpect_eq(1);
		sync(&laptop).sync_all().await.unwrap();
		for device in [&laptop, &phone, &upstream] {
			likes(device)
				.await
				.xpect_eq(value!({ "note": "phone", "hue": 0.25, "size": 2 }));
		}
	}

	/// A write landing upstream between a sync's read and its write is
	/// merged, counted once, rather than lost or refused.
	#[beet_core::test]
	async fn a_record_moving_beneath_a_sync_is_merged() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		like(&phone, value!({ "count": 0, "note": "" })).await;
		let tables = vec![SmolStr::from(LIKES)];
		let sync = |device: &TableStore, upstream: TableStore| {
			LayerSync::new(device.clone(), upstream)
				.with_collection(likes_decl())
		};
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();
		sync(&laptop, upstream.clone()).sync(&tables).await.unwrap();
		like(&phone, value!({ "count": 1, "note": "" })).await;
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();

		// the laptop likes twice, and has read both before the phone's
		// second like lands upstream and a third of its own lands here
		like(&laptop, value!({ "count": 2, "note": "" })).await;
		let running = sync(&laptop, upstream.clone());
		let key = TableKey::from(Rkey::SELF);
		let read = running.read_record(LIKES, &key).await.unwrap();
		like(&phone, value!({ "count": 2, "note": "" })).await;
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();
		like(&laptop, value!({ "count": 3, "note": "" })).await;
		let is_merged = AtomicBool::new(false);
		running
			.sync_record(
				&LayerRaces::new(&laptop, &upstream),
				LIKES,
				&key,
				read,
				false,
				&is_merged,
			)
			.await
			.unwrap()
			.xpect_none();
		is_merged.into_inner().xpect_true();
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();
		for device in [&laptop, &phone, &upstream] {
			likes(device)
				.await
				.xpect_eq(value!({ "count": 5, "note": "" }));
		}
	}

	/// A permission revoked over a version nobody here read stays revoked, and
	/// what that one allowed is asked for again rather than given back, since
	/// it may have been revoked since.
	#[beet_core::test]
	async fn a_raced_revocation_stays_revoked() {
		let Racing {
			laptop,
			phone,
			upstream,
		} = Racing::new().await;
		let sync = |device: &TableStore| {
			let sync = LayerSync::new(
				device.clone(),
				TableStore::new(upstream.clone()),
			);
			async move { sync.sync_all().await.unwrap() }
		};
		let shop = PackageAddress::parse("@did:plc:beet/shop").unwrap();
		let read = |collection: &str| {
			let collection = Nsid::parse(collection).unwrap();
			Permission::new(&collection, CollectionSource::Home, &[
				PermissionAction::Read,
			])
			.unwrap()
		};
		let (profile, diary) =
			(read("org.beet.profile"), read("org.beet.diary"));
		let on = |device: &TableStore| Authorizations::new(device.clone());
		on(&laptop).authorize(&shop, &[profile]).await.unwrap();
		sync(&laptop).await;
		sync(&phone).await;
		on(&laptop).revoke(&shop, None).await.unwrap();
		on(&phone).authorize(&shop, &[diary.clone()]).await.unwrap();
		upstream.race({
			let phone = sync(&phone);
			async move { drop(phone.await) }
		});
		sync(&laptop).await;
		for device in [&phone, &laptop, &phone] {
			sync(device).await;
		}
		for device in [&laptop, &phone] {
			on(device).get(&shop).await.unwrap().xpect_none();
			sync(device).await.is_empty().xpect_true();
		}
	}

	/// A write whose answer never came counts once, though another device
	/// wrote over it before this one learned that it landed.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_write_never_answered_counts_once() {
		for writes in 1..8 {
			let upstream = store();
			let (laptop, phone) = (store(), store());
			let sync = async |device: TableStore| {
				LayerSync::new(device, upstream.clone())
					.with_collection(likes_decl())
					.sync(&[LIKES.into()])
					.await
			};
			let like_once = async |device: &TableStore| {
				let count = likes(device).await["count"].as_i64().unwrap();
				like(device, value!({ "count": (count + 1), "note": "" }))
					.await;
			};
			like(&laptop, value!({ "count": 0, "note": "" })).await;
			sync(laptop.clone()).await.unwrap();
			sync(phone.clone()).await.unwrap();
			like_once(&phone).await;
			let stopping =
				FaultyTableStore::over(phone.clone()).stop_after(writes);
			sync(TableStore::new(stopping)).await.ok();
			// the laptop likes what the phone's stopped sync left there
			sync(laptop.clone()).await.unwrap();
			like_once(&laptop).await;
			for device in [&laptop, &phone, &laptop] {
				sync(device.clone()).await.unwrap();
			}
			for device in [&laptop, &phone, &upstream] {
				likes(device)
					.await
					.xpect_eq(value!({ "count": 2, "note": "" }));
			}
		}
	}

	/// A record that does not read is left as each side has it and said, and
	/// every other syncs.
	#[beet_core::test]
	async fn a_record_that_does_not_read_holds_back_no_other() {
		let upstream = store();
		let device = store();
		let patch = |value: Value| {
			StoredRow::new("unreadable", Row::from_value(value).unwrap())
				.unwrap()
		};
		let patches = PatchRecord::COLLECTION;
		for (side, value) in [
			(&device, value!({ "$type": "org.beet.patch", "target": 1 })),
			(
				&upstream,
				value!({ "$type": "org.beet.patch", "target": 2 }),
			),
		] {
			side.put(patches.as_str(), patch(value), Precondition::Any)
				.await
				.unwrap();
		}
		like(&device, value!({ "count": 1, "note": "" })).await;
		let report = LayerSync::new(device.clone(), upstream.clone())
			.with_collection(likes_decl())
			.sync(&[patches.as_str().into(), LIKES.into()])
			.await
			.unwrap();
		report.refused.len().xpect_eq(1);
		report.refused[0].1.as_str().xpect_eq("unreadable");
		report.pushed.len().xpect_eq(1);
		likes(&upstream)
			.await
			.xpect_eq(value!({ "count": 1, "note": "" }));
	}

	/// A merge written here says so though upstream could not then be reached,
	/// so what is shown of it is read again.
	#[beet_core::test]
	async fn a_merge_never_sent_is_reported() {
		let upstream = store();
		let faulty = FaultyTableStore::over(upstream.clone());
		let (laptop, phone) = (store(), store());
		like(&phone, value!({ "count": 1, "note": "" })).await;
		LayerSync::new(phone.clone(), upstream.clone())
			.with_collection(likes_decl())
			.sync(&[LIKES.into()])
			.await
			.unwrap();
		like(&laptop, value!({ "count": 0, "note": "beans" })).await;
		faulty.set_fault(TableOp::Apply, Some(TableFault::Unavailable));
		let mut report = LayerSyncReport::default();
		LayerSync::new(laptop.clone(), TableStore::new(faulty))
			.with_collection(likes_decl())
			.sync_into(&[LIKES.into()], &mut report)
			.await
			.unwrap_err();
		report.merged.len().xpect_eq(1);
		report.is_pulled().xpect_true();
	}

	/// A seed's mark goes up only once its every record is there, so a record
	/// upstream refused is removed nowhere for never having got there.
	#[beet_core::test]
	async fn a_seed_refused_in_part_is_not_marked() {
		let (device, upstream) = (store(), store());
		let patches = PatchRecord::COLLECTION;
		let seeds = SeededMark::COLLECTION;
		let row = |key: &str, value: Value| {
			StoredRow::new(key, Row::from_value(value).unwrap()).unwrap()
		};
		for (side, target) in [(&device, 1), (&upstream, 2)] {
			let unreadable =
				value!({ "$type": "org.beet.patch", "target": target });
			side.put(
				patches.as_str(),
				row("unreadable", unreadable),
				Precondition::Any,
			)
			.await
			.unwrap();
		}
		let mark =
			value!({ "$type": "org.beet.core.seeded", "seed": "bafyseed" });
		device
			.put(
				seeds.as_str(),
				row(patches.as_str(), mark),
				Precondition::Any,
			)
			.await
			.unwrap();
		let sync = LayerSync::new(device.clone(), upstream.clone());
		let tables = [seeds.as_str().into(), patches.as_str().into()];
		let is_marked = async || {
			upstream
				.get(seeds.as_str(), patches.as_str())
				.await
				.unwrap()
				.is_some()
		};
		sync.sync(&tables).await.unwrap().refused.len().xpect_eq(1);
		is_marked().await.xpect_false();
		device
			.remove(patches.as_str(), "unreadable", Precondition::Any)
			.await
			.unwrap();
		sync.sync(&tables).await.unwrap().refused.xpect_empty();
		is_marked().await.xpect_true();
	}

	/// Two syncs of one copy running at once count each like once, however far
	/// the one is as the other begins.
	#[beet_core::test]
	async fn two_syncs_at_once_count_once() {
		for steps in 0..24 {
			let upstream = store();
			let (laptop, phone) = (store(), store());
			// each step of a sync giving way to the other
			let yielding = TableStore::new(
				FaultyTableStore::over(upstream.clone()).yielding(),
			);
			let sync = async |device: &TableStore| {
				LayerSync::new(device.clone(), yielding.clone())
					.with_collection(likes_decl())
					.sync(&[LIKES.into()])
					.await
					.unwrap()
			};
			like(&laptop, value!({ "count": 0, "note": "" })).await;
			sync(&laptop).await;
			sync(&phone).await;
			like(&laptop, value!({ "count": 1, "note": "" })).await;
			like(&phone, value!({ "count": 1, "note": "" })).await;
			sync(&laptop).await;
			futures_lite::future::zip(sync(&phone), async {
				for _ in 0..steps {
					futures_lite::future::yield_now().await;
				}
				sync(&phone).await;
			})
			.await;
			sync(&laptop).await;
			for device in [&laptop, &phone, &upstream] {
				likes(device)
					.await
					.xpect_eq(value!({ "count": 2, "note": "" }));
			}
		}
	}

	/// A permission revoked on one device stays revoked, though another
	/// offline authorized more meanwhile.
	#[beet_core::test]
	async fn a_revoked_permission_stays_revoked() {
		let upstream = store();
		let (laptop, phone) = (store(), store());
		let sync = |device: &TableStore| {
			LayerSync::new(device.clone(), upstream.clone())
		};
		let shop = PackageAddress::parse("@did:plc:beet/shop").unwrap();
		let read = |collection: &str| {
			Permission::new(
				&Nsid::parse(collection).unwrap(),
				CollectionSource::Home,
				&[PermissionAction::Read],
			)
			.unwrap()
		};
		let (profile, diary) =
			(read("org.beet.profile"), read("org.beet.diary"));
		Authorizations::new(laptop.clone())
			.authorize(&shop, &[profile.clone()])
			.await
			.unwrap();
		sync(&laptop).sync_all().await.unwrap();
		sync(&phone).sync_all().await.unwrap();
		Authorizations::new(laptop.clone())
			.revoke(&shop, None)
			.await
			.unwrap();
		Authorizations::new(phone.clone())
			.authorize(&shop, &[diary.clone()])
			.await
			.unwrap();
		sync(&laptop).sync_all().await.unwrap();
		sync(&phone).sync_all().await.unwrap();
		sync(&laptop).sync_all().await.unwrap();
		for device in [&laptop, &phone] {
			Authorizations::new(device.clone())
				.get(&shop)
				.await
				.unwrap()
				.unwrap()
				.permissions
				.xpect_eq(vec![diary.clone()]);
		}
		// revoked everywhere, nothing of it is left upstream
		Authorizations::new(phone.clone())
			.revoke(&shop, None)
			.await
			.unwrap();
		sync(&phone).sync_all().await.unwrap();
		sync(&laptop).sync_all().await.unwrap();
		Authorizations::new(laptop)
			.list()
			.await
			.unwrap()
			.xpect_empty();
	}
}
