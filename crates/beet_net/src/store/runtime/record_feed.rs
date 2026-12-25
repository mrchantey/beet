//! [`RecordFeed`]: which of a partition's records changed, in order.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A partition's records with the order they last changed in, kept beneath
/// every writer of them, a device's changes and an action's alike, so a device
/// asks for what came [`after`](Self::after) the last it saw and is sent
/// nothing twice.
///
/// Each record has one row of its own saying when it last changed, moved to the
/// end by the batch changing it, so the feed is as long as the records there
/// were and never as the changes made. A removed record keeps its row, which is
/// how a device learns it is gone.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let feed = RecordFeed::new(
/// 	TableStore::new(InMemoryTableStore::new()),
/// 	["org.beet.example.note"],
/// );
/// let note = |key: &str, text: &str| {
/// 	let note = value!({ "$type": "org.beet.example.note", "text": text });
/// 	StoredRow::new(key, Row::from_value(note)?)
/// };
/// let notes = feed.store();
/// notes
/// 	.put("org.beet.example.note", note("a", "plant")?, Precondition::Any)
/// 	.await?;
/// let seen = feed.after(0, 10).await?;
/// notes
/// 	.put("org.beet.example.note", note("b", "water")?, Precondition::Any)
/// 	.await?;
/// let next = feed.after(seen.seq, 10).await?;
/// next.changes.len().xpect_eq(1);
/// next.changes[0].key.as_str().xpect_eq("b");
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct RecordFeed {
	/// The partition's tables.
	tables: TableStore,
	/// The tables fed.
	fed: Arc<BTreeSet<SmolStr>>,
	/// The most bytes of records it holds.
	limit: u64,
}

/// Where a feed has come to, one row beside it.
#[derive(
	Debug, Default, Clone, PartialEq, Serialize, Deserialize, TypePath,
)]
struct FeedHead {
	/// The place of the last change.
	seq: u64,
	/// The bytes of every record there is and was ([`FeedEntry::bytes`]).
	bytes: u64,
}

impl TableStoreRow for FeedHead {
	fn table_name() -> SmolStr { "feed_head".into() }
	fn key(&self) -> TableKey { "head".into() }
}

/// When one record last changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct FeedEntry {
	/// The change's place, one no other has.
	seq: u64,
	/// The table.
	table: SmolStr,
	/// The record's key in it.
	record: TableKey,
	/// When it was changed, as whoever changed it says.
	written: Timestamp,
	/// The bytes it takes, those of its row, none once removed, and those of
	/// its place here.
	bytes: u64,
}

impl FeedEntry {
	/// What a record's place is counted as, so that records made and removed
	/// without end come to a limit too.
	const PLACE_BYTES: u64 = 128;

	fn place(table: &str, record: &TableKey) -> TableKey {
		format!("{table}/{record}").into()
	}

	/// The bytes the record `write` leaves takes.
	fn bytes_of(write: &TableWrite) -> Result<u64> {
		let row = match write {
			TableWrite::Put { row, .. } => {
				MediaType::Json.serialize(row.row())?.len() as u64
			}
			TableWrite::Remove { .. } => 0,
		};
		(row + Self::PLACE_BYTES).xok()
	}

	/// The index of [`seq`](Self::seq).
	const SEQ: &'static str = "seq";
}

impl TableStoreRow for FeedEntry {
	fn table_name() -> SmolStr { "feed".into() }
	fn key(&self) -> TableKey { Self::place(&self.table, &self.record) }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::SEQ, ["seq"])]
	}
}

/// One record as a [`RecordFeed`] has it.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedChange {
	/// The table.
	pub table: SmolStr,
	/// The record's key in it.
	pub key: TableKey,
	/// When it was last changed.
	pub written: Timestamp,
	/// What it holds, `None` once removed.
	pub row: Option<StoredRow>,
}

/// A page of what changed.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedPage {
	/// Each record changed, the longest ago first.
	pub changes: Vec<FeedChange>,
	/// The place this page ends at, what the next is asked for after.
	pub seq: u64,
	/// Whether more follow.
	pub more: bool,
}

impl RecordFeed {
	/// The feed of the tables `fed` of `tables`, one partition, every other
	/// table of it written as it comes.
	pub fn new(
		tables: TableStore,
		fed: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		Self {
			tables,
			fed: Arc::new(fed.into_iter().map(Into::into).collect()),
			limit: u64::MAX,
		}
	}

	/// This feed holding at most `limit` bytes of records: a write of more is
	/// refused, a [`TableError::Limit`], and a removal never is.
	pub fn with_limit(mut self, limit: u64) -> Self {
		self.limit = limit;
		self
	}

	/// The bytes of records it may still take.
	pub async fn room(&self) -> Result<u64> {
		self.head()
			.await
			.map(|(head, _)| self.limit.saturating_sub(head.bytes))
	}

	/// How many bytes more than now `write` takes, fewer where negative.
	pub(super) async fn growth(&self, write: &TableWrite) -> Result<i64> {
		let held = self
			.tables
			.table::<FeedEntry>()
			.get(FeedEntry::place(&write.table().name, write.key()))
			.await?
			.map_or(0, |entry| entry.bytes);
		(FeedEntry::bytes_of(write)? as i64 - held as i64).xok()
	}

	/// The feed of `tables`' records of each of `collections` a runtime keeps
	/// for an account, its seed's mark among them, which says a collection was
	/// emptied and never begun.
	pub fn of(tables: TableStore, collections: &Collections) -> Self {
		Self::new(
			tables,
			collections
				.0
				.iter()
				.filter(|decl| decl.is_runtime_kept())
				.map(|decl| &decl.name)
				.chain([&SeededMark::COLLECTION])
				.map(Nsid::as_str),
		)
	}

	/// The partition, every write of its records fed.
	pub fn store(&self) -> TableStore {
		TableStore::new(LayeredTables(self.clone()))
	}

	/// The last change's place, zero before any.
	pub async fn seq(&self) -> Result<u64> {
		self.head().await.map(|(head, _)| head.seq)
	}

	/// The most bytes of records a page holds past its first, so one is read
	/// whole within the little memory a Worker has.
	const PAGE_BYTES: usize = 1 << 20;

	/// At most `limit` records changed after `seq`, the longest ago first,
	/// fewer where they are large.
	///
	/// ## Errors
	/// Errors where the tables cannot be read or keep no index.
	pub async fn after(&self, seq: u64, limit: usize) -> Result<FeedPage> {
		let page = self
			.tables
			.table::<FeedEntry>()
			.scan_index(
				FeedEntry::SEQ,
				IndexScan::default()
					.after([Value::from_serde(&seq)?])
					.limit(limit),
			)
			.await?;
		let mut changes = Vec::with_capacity(page.rows.len());
		let (mut last, mut bytes, mut is_full) = (seq, 0, false);
		for entry in page.rows {
			let row = self
				.tables
				.get(entry.table.as_str(), entry.record.clone())
				.await?;
			bytes += match &row {
				Some(row) => MediaType::Json.serialize(row.row())?.len(),
				None => 0,
			};
			if bytes > Self::PAGE_BYTES && !changes.is_empty() {
				is_full = true;
				break;
			}
			last = entry.seq;
			changes.push(FeedChange {
				row,
				table: entry.table,
				key: entry.record,
				written: entry.written,
			});
		}
		FeedPage {
			changes,
			seq: last,
			more: is_full || page.cursor.is_some(),
		}
		.xok()
	}

	/// Land `writes`, every one or none, each of a record moved to the end of
	/// the feed, changed when `written` says and now where it says nothing,
	/// never earlier than it last was: a change made long ago and heard of
	/// now makes none after it older.
	pub(super) async fn land_written(
		&self,
		writes: Vec<TableWrite>,
		written: HashMap<(SmolStr, TableKey), Timestamp>,
	) -> Result {
		let changed = writes
			.iter()
			.filter(|write| self.fed.contains(&write.table().name))
			.map(|write| {
				let place = (write.table().name.clone(), write.key().clone());
				(place, FeedEntry::bytes_of(write)?).xok()
			})
			.collect::<Result<BTreeMap<_, _>>>()?;
		if changed.is_empty() {
			return self.tables.apply(writes).await;
		}
		let is_put = writes
			.iter()
			.any(|write| matches!(write, TableWrite::Put { .. }));
		let now = Timestamp::now();
		let entries = self.tables.table::<FeedEntry>();
		let heads = self.tables.table::<FeedHead>();
		// another writer may take the next place first, which says nothing of
		// what these writes asked, so only that conflict is tried again
		ConflictRetry::default()
			.run(|| async {
				let (mut head, precondition) = self.head().await?;
				let mut writes = writes.clone();
				let before = head.bytes;
				for (place, bytes) in &changed {
					let (table, record) = place;
					head.seq += 1;
					let held =
						entries.get(FeedEntry::place(table, record)).await?;
					let entry = FeedEntry {
						seq: head.seq,
						table: table.clone(),
						record: record.clone(),
						written: match (written.get(place), &held) {
							(Some(written), Some(held)) => {
								held.written.max(*written)
							}
							(Some(written), None) => *written,
							(None, _) => now,
						},
						bytes: *bytes,
					};
					head.bytes = (head.bytes + bytes)
						.saturating_sub(held.map_or(0, |held| held.bytes));
					writes.push(entries.put_write(entry, Precondition::Any)?);
				}
				if is_put && head.bytes > self.limit.max(before) {
					return Ok(Err(self.refusal(head.bytes).into()));
				}
				writes.push(heads.put_write(head, precondition)?);
				match self.tables.apply(writes).await {
					Err(err) if Self::is_asked(&err) => Ok(Err(err)),
					landed => landed.map(Ok),
				}
			})
			.await?
	}

	/// The refusal of `bytes` of records, more than the limit.
	fn refusal(&self, bytes: u64) -> TableError {
		let whole = |bytes: u64| usize::try_from(bytes).unwrap_or(usize::MAX);
		TableError::Limit {
			backend: self.tables.describe().into(),
			what: "bytes of records kept for one account".into(),
			limit: whole(self.limit),
			found: whole(bytes),
		}
	}

	/// Whether `err` is a conflict of a write as it was asked for, rather than
	/// of the feed's own.
	fn is_asked(err: &BevyError) -> bool {
		matches!(
			TableError::of(err),
			Some(TableError::Conflict { table, .. })
				if *table != FeedHead::table_name()
		)
	}

	/// The head, and what a write moving it rests on.
	async fn head(&self) -> Result<(FeedHead, Precondition)> {
		match self
			.tables
			.table::<FeedHead>()
			.get_with_cid(FeedHead::default().key())
			.await?
		{
			Some((head, cid)) => (head, Precondition::Matches(cid)),
			None => (default(), Precondition::Absent),
		}
		.xok()
	}
}

impl TableLayer for RecordFeed {
	fn inner(&self) -> &TableStore { &self.tables }
	fn partition(&self, id: &PartitionId) -> Result<Self> {
		Self {
			tables: self.tables.partition(id)?,
			fed: self.fed.clone(),
			limit: self.limit,
		}
		.xok()
	}
	fn land(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let feed = self.clone();
		Box::pin(async move { feed.land_written(writes, default()).await })
	}
	fn hides(&self, name: &str) -> bool {
		name == FeedHead::table_name() || name == FeedEntry::table_name()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const NOTE: &str = "org.beet.beetmania.note";

	fn row(key: &str, text: &str) -> StoredRow {
		let note = value!({ "$type": (NOTE), "text": text });
		StoredRow::new(key, Row::from_value(note).unwrap()).unwrap()
	}

	fn keys(page: &FeedPage) -> Vec<(String, bool)> {
		page.changes
			.iter()
			.map(|change| (change.key.to_string(), change.row.is_some()))
			.collect()
	}

	/// Each record is told of once, where it last changed, a removal too, and
	/// the feed's own rows are nobody's to list.
	#[beet_core::test]
	async fn tells_each_record_once_where_it_last_changed() {
		let feed =
			RecordFeed::new(TableStore::new(InMemoryTableStore::new()), [NOTE]);
		let store = feed.store();
		for key in ["a", "b", "c"] {
			store
				.put(NOTE, row(key, "new"), Precondition::Any)
				.await
				.unwrap();
		}
		let seen = feed.after(0, 2).await.unwrap();
		keys(&seen).xpect_eq(vec![("a".into(), true), ("b".into(), true)]);
		seen.more.xpect_true();
		store
			.put(NOTE, row("a", "changed"), Precondition::Any)
			.await
			.unwrap();
		store.remove(NOTE, "b", Precondition::Any).await.unwrap();
		// a table no one asked to be told of moves nothing
		store
			.put("jobs", row("job", "x"), Precondition::Any)
			.await
			.unwrap();
		let next = feed.after(seen.seq, 10).await.unwrap();
		keys(&next).xpect_eq(vec![
			("c".into(), true),
			("a".into(), true),
			("b".into(), false),
		]);
		next.more.xpect_false();
		feed.seq().await.unwrap().xpect_eq(next.seq);
		feed.after(next.seq, 10)
			.await
			.unwrap()
			.changes
			.xpect_empty();
		let mut tables = store.tables().await.unwrap();
		tables.sort();
		tables.xpect_eq(vec![SmolStr::from("jobs"), NOTE.into()]);
	}

	/// A page ends at its bytes too, one record larger than those by itself.
	#[beet_core::test]
	async fn a_page_holds_only_so_much() {
		let feed =
			RecordFeed::new(TableStore::new(InMemoryTableStore::new()), [NOTE]);
		let store = feed.store();
		for (key, size) in [("a", 2), ("b", 1), ("c", 1)] {
			let text = "x".repeat(size * RecordFeed::PAGE_BYTES * 2 / 5);
			store
				.put(NOTE, row(key, &text), Precondition::Any)
				.await
				.unwrap();
		}
		let mut told = Vec::new();
		let mut seq = 0;
		loop {
			let page = feed.after(seq, 10).await.unwrap();
			told.push(page.changes.len());
			seq = page.seq;
			if !page.more {
				break;
			}
		}
		told.xpect_eq(vec![1, 2]);
	}

	/// What would take it past its limit is refused whole, a smaller version
	/// and a removal never, and what is removed makes room but for its place.
	#[beet_core::test]
	async fn holds_only_so_much() {
		let feed =
			RecordFeed::new(TableStore::new(InMemoryTableStore::new()), [NOTE])
				.with_limit(1_000);
		let store = feed.store();
		let put = async |key: &str, size: usize| {
			store
				.put(NOTE, row(key, &"x".repeat(size)), Precondition::Any)
				.await
		};
		put("a", 500).await.unwrap();
		let left = feed.room().await.unwrap();
		put("b", 400)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("bytes of records kept for one account");
		feed.room().await.unwrap().xpect_eq(left);
		let brim = left as usize - 200;
		put("b", brim).await.unwrap();
		feed.clone()
			.with_limit(10)
			.store()
			.put(NOTE, row("a", "less"), Precondition::Any)
			.await
			.unwrap();
		store.remove(NOTE, "a", Precondition::Any).await.unwrap();
		store.remove(NOTE, "b", Precondition::Any).await.unwrap();
		feed.room().await.unwrap().xpect_eq(1_000 - 2 * 128);
	}

	/// Two writers at once each have a place, and a write refused by what it
	/// asked of its own record moves nothing and is not tried again.
	#[beet_core::test]
	async fn two_writers_each_have_a_place() {
		let feed =
			RecordFeed::new(TableStore::new(InMemoryTableStore::new()), [NOTE]);
		async_ext::try_join_all((0..5).map(|idx| {
			let store = feed.store();
			async move {
				store
					.put(
						NOTE,
						row(&format!("key{idx}"), "new"),
						Precondition::Absent,
					)
					.await
			}
		}))
		.await
		.unwrap();
		feed.seq().await.unwrap().xpect_eq(5);
		let refused = feed
			.store()
			.put(NOTE, row("key1", "again"), Precondition::Absent)
			.await
			.unwrap_err();
		TableError::is_conflict(&refused).xpect_true();
		feed.seq().await.unwrap().xpect_eq(5);
	}
}
