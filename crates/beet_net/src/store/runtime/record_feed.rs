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
/// ## Lines
/// A partition brought back from a copy lacks whatever came after the copy, and
/// its devices were told of some of it. So places are counted in lines, one
/// begun by each partition as it is first written and another each time it is
/// brought back, its places far past the last's: a place says which line it is
/// of, and the feed keeps where each earlier one was [cut](Self::cut_before).
/// A record changed in a new line keeps the version it had at the end of the
/// last, so what a device knew past the cut is merged from there
/// ([`version_before`](Self::version_before)).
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
pub(super) struct FeedHead {
	/// The place of the last change.
	pub seq: u64,
	/// The bytes of every record there is and was ([`FeedEntry::bytes`]).
	pub bytes: u64,
	/// Each line of places there was, the last the one written now, none
	/// before anything is.
	#[serde(default)]
	pub lines: Vec<FeedLine>,
	/// What the partition is to its account's records, `None` for the first
	/// runtime a package names. Kept here, so a change landing as it closes
	/// is refused with it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub standing: Option<RuntimeStanding>,
	/// What waits to be woken once it opens.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub wakes: Vec<Wake>,
	/// How many times records began arriving from another, so only the last
	/// to begin goes on.
	#[serde(default)]
	pub loads: u32,
}

/// One line of a [`RecordFeed`]'s places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedLine {
	/// The place every one of the line is past.
	pub start: u64,
	/// The last place of it still known here, `None` while it is written.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub end: Option<u64>,
}

impl FeedLine {
	/// How many places a second has.
	const ROOM: u64 = 1 << 20;

	/// A line begun now, past `last`.
	///
	/// Its start is the second it was begun in, with [`ROOM`](Self::ROOM) for
	/// a million changes each second, under what a javascript number holds
	/// exactly, and past whatever the last came to unknown here.
	fn begin(last: u64) -> Self {
		let now = u64::try_from(Timestamp::now().secs()).unwrap_or_default();
		Self {
			start: (now * Self::ROOM).max(last + Self::ROOM),
			end: None,
		}
	}
}

impl FeedHead {
	/// Begin a new line, the one written until now cut where it came to.
	pub(super) fn begin_line(&mut self) {
		match self.lines.last_mut() {
			Some(line) => line.end = Some(self.seq),
			// whatever came before the partition was, came to nothing here
			None => self.lines.push(FeedLine {
				start: 0,
				end: Some(0),
			}),
		}
		let line = FeedLine::begin(self.seq);
		self.seq = line.start;
		self.lines.push(line);
	}

	/// The line written now, begun where there is none.
	fn line(&mut self) -> FeedLine {
		match self.lines.last() {
			Some(line) => *line,
			None => {
				let line = FeedLine::begin(self.seq);
				self.seq = line.start;
				self.lines.push(line);
				line
			}
		}
	}

	/// Where the line of `place` was cut, where that is before `place`.
	fn cut_before(&self, place: u64) -> Option<u64> {
		let line = self.lines.iter().rev().find(|line| line.start <= place);
		let end = match line {
			Some(line) => line.end.unwrap_or(self.seq),
			None => 0,
		};
		(place > end).then_some(end)
	}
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
	/// The device's call that changed it, `None` where no device did.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	call: Option<DeviceCall>,
}

/// One call of a device's making changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCall {
	/// The device.
	pub device: Uuid,
	/// Which of its calls it is.
	pub number: u64,
}

/// Who changed a record and when, where it is not whoever writes it and now.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(super) struct ChangeMark {
	/// When.
	pub written: Option<Timestamp>,
	/// The device's call.
	pub call: Option<DeviceCall>,
}

/// A record as it was at a place, kept once a later line changes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub(super) struct FeedVersion {
	/// The table.
	pub table: SmolStr,
	/// The record's key in it.
	pub record: TableKey,
	/// The place.
	pub place: u64,
	/// The device's call that left it so.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub call: Option<DeviceCall>,
	/// What it held, its row's wire form, `None` once removed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub row: Option<Value>,
}

/// What a partition last knew of a record in a line since cut.
pub(super) struct KnownVersion {
	/// The record then, `None` where the line had none this partition knew.
	pub version: Option<FeedVersion>,
	/// Whether no later line has changed it.
	pub is_now: bool,
	/// When it was last changed, in any line.
	pub written: Option<Timestamp>,
}

impl TableStoreRow for FeedVersion {
	fn table_name() -> SmolStr { "feed_versions".into() }
	fn key(&self) -> TableKey {
		let place = FeedEntry::place(&self.table, &self.record);
		format!("{place}/{:020}", self.place).into()
	}
}

impl FeedVersion {
	/// Every version of a record.
	fn scan(table: &str, record: &TableKey) -> Scan {
		let place = FeedEntry::place(table, record);
		// `0` being what follows `/`
		Scan::default()
			.after(format!("{place}/"))
			.before(format!("{place}0"))
	}

	/// What it held.
	pub fn stored(&self) -> Result<Option<StoredRow>> {
		self.row
			.clone()
			.map(|row| {
				StoredRow::new(self.record.clone(), Row::from_json_form(row)?)
			})
			.transpose()
	}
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
		match write {
			TableWrite::Put { row, .. } => RecordFeed::bytes_of(Some(row)),
			TableWrite::Remove { .. } => RecordFeed::bytes_of(None),
		}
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
	/// The place of its last change.
	pub place: u64,
	/// When it was last changed.
	pub written: Timestamp,
	/// The device's call that changed it, `None` where no device did.
	pub call: Option<DeviceCall>,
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

	/// The partition's own tables, a write of them fed to nobody.
	pub(super) fn tables(&self) -> &TableStore { &self.tables }

	/// The most bytes of records it holds.
	pub(super) fn limit(&self) -> u64 { self.limit }

	/// The bytes a record of `row` takes, `None` one removed.
	pub(super) fn bytes_of(row: Option<&StoredRow>) -> Result<u64> {
		let row = match row {
			Some(row) => MediaType::Json.serialize(row.row())?.len() as u64,
			None => 0,
		};
		(row + FeedEntry::PLACE_BYTES).xok()
	}

	/// The writes putting `record` here at the place it had elsewhere.
	pub(super) fn restored(
		&self,
		record: &RuntimeRecord,
	) -> Result<[TableWrite; 2]> {
		let table = SmolStr::from(record.collection.as_str());
		let key = TableKey::from(record.key.as_str());
		let row = record.stored()?;
		let entry = FeedEntry {
			seq: record.place,
			table: table.clone(),
			record: key.clone(),
			written: record.written,
			bytes: Self::bytes_of(row.as_ref())?,
			call: record.call,
		};
		let precondition = Precondition::Any;
		let table = table.into();
		let record = match row {
			Some(row) => TableWrite::Put {
				table,
				row,
				precondition,
			},
			None => TableWrite::Remove {
				table,
				key,
				precondition,
			},
		};
		[
			record,
			self.tables.table().put_write(entry, Precondition::Any)?,
		]
		.xok()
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

	/// Where the line of `place` was cut, for a place past that: what a device
	/// knows from there on this partition was never told, or has lost. A
	/// partition behind a place of the line it is writing came back older than
	/// it was, so that line is cut here.
	pub async fn cut_before(&self, place: u64) -> Result<Option<u64>> {
		let (head, _) = self.head().await?;
		let Some(cut) = head.cut_before(place) else {
			return Ok(None);
		};
		let is_lost_here = match head.lines.last() {
			Some(line) => line.start <= place,
			None => true,
		};
		if is_lost_here {
			self.begin_line().await?;
		}
		Ok(Some(cut))
	}

	/// Begin a new line, this partition brought back as it was at its last
	/// place.
	pub(super) async fn begin_line(&self) -> Result {
		let heads = self.tables.table::<FeedHead>();
		ConflictRetry::default()
			.run(|| async {
				let (mut head, precondition) = self.head().await?;
				head.begin_line();
				heads.put_if(head, precondition).await?;
				OK
			})
			.await
	}

	/// Whether an earlier line of this partition was cut.
	pub(super) async fn is_cut(&self) -> Result<bool> {
		self.head().await.map(|(head, _)| head.lines.len() > 1)
	}

	/// The record at `record` of `table` as this partition last knew it in the
	/// line of `place`, one since cut.
	pub(super) async fn known_in_line(
		&self,
		table: &SmolStr,
		record: &TableKey,
		place: u64,
	) -> Result<KnownVersion> {
		// the start of the line after it
		let end = self
			.head()
			.await?
			.0
			.lines
			.iter()
			.map(|line| line.start)
			.find(|start| *start > place)
			.unwrap_or(u64::MAX);
		let entry = self
			.tables
			.table::<FeedEntry>()
			.get(FeedEntry::place(table, record))
			.await?;
		let written = entry.as_ref().map(|entry| entry.written);
		if let Some(entry) = entry.filter(|entry| entry.seq <= end) {
			return KnownVersion {
				version: self.version(entry).await?.xsome(),
				is_now: true,
				written,
			}
			.xok();
		}
		KnownVersion {
			version: self
				.versions(table, record)
				.await?
				.into_iter()
				.filter(|version| version.place <= end)
				.max_by_key(|version| version.place),
			is_now: false,
			written,
		}
		.xok()
	}

	/// The record `entry` is of, as it is now.
	async fn version(&self, entry: FeedEntry) -> Result<FeedVersion> {
		FeedVersion {
			row: self
				.tables
				.get(entry.table.as_str(), entry.record.clone())
				.await?
				.map(|row| row.into_row().into_json_form()),
			place: entry.seq,
			call: entry.call,
			table: entry.table,
			record: entry.record,
		}
		.xok()
	}

	/// The write keeping `version`.
	pub(super) fn keep_version(
		&self,
		version: FeedVersion,
	) -> Result<TableWrite> {
		self.tables.table().put_write(version, Precondition::Any)
	}

	/// Every version kept of the record at `record` of `table`.
	pub(super) async fn versions(
		&self,
		table: &str,
		record: &TableKey,
	) -> Result<Vec<FeedVersion>> {
		self.tables
			.table::<FeedVersion>()
			.scan_all(FeedVersion::scan(table, record))
			.await
	}

	/// The device's calls that last changed the record at `record` of `table`,
	/// in any line.
	pub(super) async fn calls(
		&self,
		table: &str,
		record: &TableKey,
	) -> Result<Vec<DeviceCall>> {
		let now = self
			.tables
			.table::<FeedEntry>()
			.get(FeedEntry::place(table, record))
			.await?
			.and_then(|entry| entry.call);
		self.versions(table, record)
			.await?
			.into_iter()
			.filter_map(|version| version.call)
			.chain(now)
			.collect::<Vec<_>>()
			.xok()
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
				place: entry.seq,
				written: entry.written,
				call: entry.call,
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
	/// the feed, changed when and by whom `marks` says, now where it says
	/// nothing, and never earlier than it last was: a change made long ago and
	/// heard of now makes none after it older. An action asked to be woken
	/// moves the feed on too, so a copy of the partition has it.
	pub(super) async fn land_marked(
		&self,
		writes: Vec<TableWrite>,
		marks: HashMap<(SmolStr, TableKey), ChangeMark>,
	) -> Result {
		let is_waking =
			writes.iter().any(|write| write.table().name == Wake::TABLE);
		let changed = writes
			.iter()
			.filter(|write| self.fed.contains(&write.table().name))
			.map(|write| {
				let place = (write.table().name.clone(), write.key().clone());
				(place, FeedEntry::bytes_of(write)?).xok()
			})
			.collect::<Result<BTreeMap<_, _>>>()?;
		if changed.is_empty() && !is_waking {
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
				let standing = head.standing();
				if !standing.is_keeping() {
					return Ok(Err(RuntimeElsewhere { standing }.into()));
				}
				let mut writes = writes.clone();
				let before = head.bytes;
				let line = head.line();
				if changed.is_empty() {
					head.seq += 1;
				}
				for (place, bytes) in &changed {
					let (table, record) = place;
					head.seq += 1;
					let held =
						entries.get(FeedEntry::place(table, record)).await?;
					let mark = marks.get(place).copied().unwrap_or_default();
					// the end of an earlier line, which this one leaves
					if let Some(held) =
						held.clone().filter(|held| held.seq <= line.start)
					{
						let version = self.version(held).await?;
						writes.push(self.keep_version(version)?);
					}
					let entry = FeedEntry {
						seq: head.seq,
						table: table.clone(),
						record: record.clone(),
						written: match (mark.written, &held) {
							(Some(written), Some(held)) => {
								held.written.max(written)
							}
							(Some(written), None) => written,
							(None, _) => now,
						},
						bytes: *bytes,
						call: mark.call,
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
	pub(super) async fn head(&self) -> Result<(FeedHead, Precondition)> {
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
		Box::pin(async move { feed.land_marked(writes, default()).await })
	}
	fn hides(&self, name: &str) -> bool {
		[
			FeedHead::table_name(),
			FeedEntry::table_name(),
			FeedVersion::table_name(),
			RuntimeRecords::DEVICES.into(),
		]
		.iter()
		.any(|table| table == name)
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
		let page = feed.after(0, 10).await.unwrap();
		let first = page.changes[0].place;
		page.changes
			.iter()
			.map(|change| change.place - first)
			.collect::<Vec<_>>()
			.xpect_eq(vec![0, 1, 2, 3, 4]);
		let refused = feed
			.store()
			.put(NOTE, row("key1", "again"), Precondition::Absent)
			.await
			.unwrap_err();
		TableError::is_conflict(&refused).xpect_true();
		feed.seq().await.unwrap().xpect_eq(page.seq);
	}
}
