//! [`RecordFeed`]: which of a partition's records changed, in order.
use super::runtime_part::PartRecord;
use super::runtime_records::DeviceCursor;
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
/// its devices were told of some of it. So it goes on in a line of places of
/// its own ([`FeedLines`]), and a record changed in a new line keeps the
/// version it had at the end of the last: what a device knew past the copy is
/// merged from the last version both came through.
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
	/// Each line of places there was.
	#[serde(default)]
	pub lines: FeedLines,
	/// The lines of other feeds, begun from a copy this one was too, which
	/// records brought back here came through.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub branches: Vec<FeedLines>,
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
	/// Each line of the records the account erased, whose devices remove
	/// what they have of them too.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub erased: Vec<Tid>,
	/// Whether what was erased is still being removed here.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	pub is_erasing: bool,
}

impl FeedHead {
	/// The most [`branches`](Self::branches) kept, the oldest forgotten.
	const BRANCHES: usize = 16;

	/// Begin a new line, the one written until now cut where it came to.
	pub(super) fn begin_line(&mut self) -> Result {
		self.begin_line_from(self.seq)
	}

	/// [`begin_line`](Self::begin_line), the one until now known no further
	/// than `end`.
	fn begin_line_from(&mut self, end: u64) -> Result {
		if self.lines.is_full() {
			bevybail!(
				"these records were brought back more often than they are kept \
				 track of"
			);
		}
		self.seq = self.lines.begin_from(self.seq, end);
		OK
	}

	/// The line written now, begun where there is none.
	fn line(&mut self) -> FeedLine {
		if self.lines.last().is_none() {
			self.seq = self.lines.begin(self.seq);
		}
		self.lines.last().copied().expect("one was begun")
	}

	/// Keep that records brought back came through `lines`.
	pub(super) fn add_branch(&mut self, lines: &FeedLines) {
		let Some(last) = lines.last() else { return };
		if self.lines.iter().any(|line| line.id == last.id) {
			return;
		}
		self.branches.retain(|branch| {
			branch.last().is_none_or(|line| line.id != last.id)
		});
		self.branches.push(lines.clone());
		let spare = self.branches.len().saturating_sub(Self::BRANCHES);
		self.branches.drain(..spare);
	}

	/// The last of the [`branches`](Self::branches), as many as are kept.
	pub(super) fn branches_kept(&self) -> Vec<FeedLines> {
		let spare = self.branches.len().saturating_sub(Self::BRANCHES);
		self.branches[spare..].to_vec()
	}

	/// Whether what is at `later` came through `place`.
	fn is_through(&self, later: &FeedPlace, place: &FeedPlace) -> bool {
		core::iter::once(&self.lines)
			.chain(&self.branches)
			.flat_map(|lines| lines.before(later))
			.any(|through| {
				through.line == place.line && through.seq >= place.seq
			})
	}
}

impl TableStoreRow for FeedHead {
	fn table_name() -> SmolStr { "feed_head".into() }
	fn key(&self) -> TableKey { "head".into() }
}

/// When one record last changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub(super) struct FeedEntry {
	/// The change's place, one no other has.
	seq: u64,
	/// The table.
	table: SmolStr,
	/// The record's key in it.
	record: TableKey,
	/// When it was changed, as whoever changed it says.
	pub written: Timestamp,
	/// The bytes it takes: its row, none once removed, its place here and
	/// what is [`kept`](Self::kept).
	bytes: u64,
	/// The bytes of what is kept of it from lines since cut.
	#[serde(default, skip_serializing_if = "FeedEntry::is_zero")]
	kept: u64,
	/// Whether some of that was dropped for being too much.
	#[serde(default, skip_serializing_if = "core::ops::Not::not")]
	is_trimmed: bool,
	/// The devices' calls it is made of.
	#[serde(default, skip_serializing_if = "DeviceCalls::is_empty")]
	calls: DeviceCalls,
}

/// One call of a device's making changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCall {
	/// The device.
	pub device: Uuid,
	/// Which of its calls it is.
	pub number: u64,
}

/// The last call of each device's that a record is made of, so two versions of
/// it are told apart by what each includes.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<DeviceCall>")]
pub struct DeviceCalls(Vec<DeviceCall>);

/// The calls another says a record is made of, no more kept than are here.
impl From<Vec<DeviceCall>> for DeviceCalls {
	fn from(calls: Vec<DeviceCall>) -> Self { calls.into_iter().collect() }
}

impl DeviceCalls {
	/// The most devices kept, whichever changed the record last.
	const MOST: usize = 16;

	/// Whether no device's is among them.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Whether `call`, or a later one of its device's, is among them.
	pub fn includes(&self, call: &DeviceCall) -> bool {
		self.0.iter().any(|held| {
			held.device == call.device && held.number >= call.number
		})
	}

	/// These with `call`.
	fn with(mut self, call: DeviceCall) -> Self {
		if !self.includes(&call) {
			self.0.retain(|held| held.device != call.device);
			self.0.push(call);
			let spare = self.0.len().saturating_sub(Self::MOST);
			self.0.drain(..spare);
		}
		self
	}

	/// These with every one of `calls`.
	fn joined(self, calls: &Self) -> Self {
		calls.0.iter().copied().fold(self, Self::with)
	}
}

impl FromIterator<DeviceCall> for DeviceCalls {
	fn from_iter<Iter: IntoIterator<Item = DeviceCall>>(calls: Iter) -> Self {
		calls.into_iter().fold(default(), Self::with)
	}
}

/// Who changed a record and when, where it is not whoever writes it and now.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct ChangeMark {
	/// When.
	pub written: Option<Timestamp>,
	/// The devices' calls it is made of beside those it was.
	pub calls: DeviceCalls,
	/// A version of it brought back from another line, kept beside it.
	pub version: Option<FeedVersion>,
	/// What a call that may have been made in a line since cut makes here.
	pub remade: Option<FeedRemade>,
}

/// How [`RecordFeed::land_marked`] lands writes.
#[derive(Debug, Default)]
pub(super) struct Landing {
	/// What is said of each record written, by its table and key.
	pub marks: HashMap<(SmolStr, TableKey), ChangeMark>,
	/// The device whose call it is.
	pub device: Option<DeviceLanding>,
	/// Whether each was found to have room already, so none is refused.
	pub is_measured: bool,
	/// The lines records brought back came through.
	pub branch: Option<FeedLines>,
}

/// The row of the device whose call lands ([`Landing`]), told the place the
/// call comes to.
#[derive(Debug)]
pub(super) struct DeviceLanding {
	/// The row.
	pub cursor: DeviceCursor,
	/// What it rests on.
	pub precondition: Precondition,
	/// The bytes of the one it replaces.
	pub before: i64,
}

/// A record as it was at a place, kept once a later line changes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub(super) struct FeedVersion {
	/// The table.
	pub table: SmolStr,
	/// The record's key in it.
	pub record: TableKey,
	/// The place, which may be of another feed's line.
	pub place: FeedPlace,
	/// The devices' calls it was made of.
	#[serde(default, skip_serializing_if = "DeviceCalls::is_empty")]
	pub calls: DeviceCalls,
	/// What it held, its row's wire form, `None` once removed.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub row: Option<Value>,
}

/// What the first call of a device's in a new line moved of a record. Its
/// answer may be one never heard, so the call may have been made in the line
/// before too, and is counted once where a version including it comes back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub(super) struct FeedRemade {
	/// The table.
	pub table: SmolStr,
	/// The record's key in it.
	pub record: TableKey,
	/// The call.
	pub call: DeviceCall,
	/// What it moved.
	pub ops: Vec<RecordOp>,
}

impl TableStoreRow for FeedRemade {
	fn table_name() -> SmolStr { "feed_remade".into() }
	fn key(&self) -> TableKey {
		let place = FeedEntry::place(&self.table, &self.record);
		let DeviceCall { device, number } = &self.call;
		format!("{place}/{device}/{number:020}").into()
	}
}

/// What a partition has of a record brought back to it.
pub(super) enum LostBase {
	/// All of it: what is here came through its place.
	Known,
	/// The last version both came through, `None` where there was none.
	Version(Option<FeedVersion>),
	/// Another than both came through, that one being kept no longer.
	Unknown,
}

impl TableStoreRow for FeedVersion {
	fn table_name() -> SmolStr { "feed_versions".into() }
	fn key(&self) -> TableKey {
		let place = FeedEntry::place(&self.table, &self.record);
		format!("{place}/{}/{:020}", self.place.line, self.place.seq).into()
	}
}

impl FeedVersion {
	/// The bytes keeping it takes.
	pub fn bytes(&self) -> Result<u64> {
		let row = match &self.row {
			Some(row) => MediaType::Json.serialize(row)?.len() as u64,
			None => 0,
		};
		let calls = MediaType::Json.serialize(&self.calls)?.len() as u64;
		(row + calls + FeedEntry::PLACE_BYTES).xok()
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
	/// The most bytes of versions kept of one record.
	const MOST_KEPT: u64 = 2 * 1024 * 1024;

	fn is_zero(bytes: &u64) -> bool { *bytes == 0 }

	fn place(table: &str, record: &TableKey) -> TableKey {
		format!("{table}/{record}").into()
	}

	/// What is kept beside a record in any table whose keys begin with its
	/// place.
	fn beside(table: &str, record: &TableKey) -> Scan {
		let place = Self::place(table, record);
		// `0` being what follows `/`
		Scan::default()
			.after(format!("{place}/"))
			.before(format!("{place}0"))
	}

	/// The bytes the row `write` leaves takes, with its place.
	fn bytes_of(write: &TableWrite) -> Result<u64> {
		match write {
			TableWrite::Put { row, .. } => RecordFeed::bytes_of(Some(row)),
			TableWrite::Remove { .. } => RecordFeed::bytes_of(None),
		}
	}

	/// The index of [`seq`](Self::seq).
	const SEQ: &'static str = "seq";
}

impl FeedEntry {
	/// The change it is, of a feed at `head`, to what `row` holds.
	fn change(self, head: &FeedHead, row: Option<StoredRow>) -> FeedChange {
		FeedChange {
			row,
			place: head.lines.place(self.seq),
			table: self.table,
			key: self.record,
			written: self.written,
			calls: self.calls,
		}
	}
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
	pub place: FeedPlace,
	/// When it was last changed.
	pub written: Timestamp,
	/// The devices' calls it is made of.
	pub calls: DeviceCalls,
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
	/// The lines the places are of.
	pub lines: FeedLines,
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

	/// The writes putting `part` here at the place it had elsewhere, and how
	/// many bytes more than now they take.
	pub(super) async fn restored(
		&self,
		part: &PartRecord,
	) -> Result<(Vec<TableWrite>, i64)> {
		let PartRecord {
			record,
			versions,
			remade,
			is_trimmed,
		} = part;
		let table = SmolStr::from(record.collection.as_str());
		let key = TableKey::from(record.key.as_str());
		let row = record.stored()?;
		let mut kept = 0;
		for version in versions {
			kept += version.bytes()?;
		}
		for remade in remade {
			kept += Self::bytes_of_remade(remade)?;
		}
		let bytes = Self::bytes_of(row.as_ref())? + kept;
		let held = self.entry(&table, &key).await?;
		let growth =
			bytes as i64 - held.as_ref().map_or(0, |held| held.bytes) as i64;
		// one that came before takes what was kept beside it along
		let mut spent = Vec::new();
		if held.is_some_and(|held| held.kept > 0) {
			for name in [FeedVersion::table_name(), FeedRemade::table_name()] {
				let beside = self
					.tables
					.scan_all(name.as_str(), FeedEntry::beside(&table, &key))
					.await?;
				spent.extend(
					beside
						.into_iter()
						.map(|row| (name.clone(), row.key().clone())),
				);
			}
		}
		let entry = FeedEntry {
			seq: record.place.seq,
			table: table.clone(),
			record: key.clone(),
			written: record.written,
			bytes,
			kept,
			is_trimmed: *is_trimmed,
			calls: record.calls.clone(),
		};
		let precondition = Precondition::Any;
		let mut writes = vec![
			match row {
				Some(row) => TableWrite::Put {
					table: table.into(),
					row,
					precondition,
				},
				None => TableWrite::Remove {
					table: table.into(),
					key,
					precondition,
				},
			},
			self.tables.table().put_write(entry, Precondition::Any)?,
		];
		for version in versions {
			writes.push(self.keep(version.clone())?);
		}
		for remade in remade {
			writes.push(self.keep(remade.clone())?);
		}
		spent.retain(|(name, key)| {
			!writes
				.iter()
				.any(|write| write.table().name == *name && write.key() == key)
		});
		writes.extend(spent.into_iter().map(|(name, key)| {
			TableWrite::Remove {
				table: name.into(),
				key,
				precondition: Precondition::Any,
			}
		}));
		(writes, growth).xok()
	}

	/// The write keeping `row` beside its record.
	fn keep(&self, row: impl TableStoreRow) -> Result<TableWrite> {
		self.tables.table().put_write(row, Precondition::Any)
	}

	fn bytes_of_remade(remade: &FeedRemade) -> Result<u64> {
		(MediaType::Json.serialize(remade)?.len() as u64).xok()
	}

	/// When the record at `record` of `table` last changed, `None` where it
	/// never was here.
	pub(super) async fn entry(
		&self,
		table: &str,
		record: &TableKey,
	) -> Result<Option<FeedEntry>> {
		self.tables
			.table::<FeedEntry>()
			.get(FeedEntry::place(table, record))
			.await
	}

	/// The bytes of records it may still take.
	pub async fn room(&self) -> Result<u64> {
		self.spare().await.map(|spare| spare.max(0) as u64)
	}

	/// The [`room`](Self::room), below zero where it holds more than it may.
	pub(super) async fn spare(&self) -> Result<i64> {
		let whole = |bytes: u64| i64::try_from(bytes).unwrap_or(i64::MAX);
		self.head()
			.await
			.map(|(head, _)| whole(self.limit) - whole(head.bytes))
	}

	/// How many bytes more than now `write`, landed as `mark` says, takes,
	/// fewer where negative.
	pub(super) async fn growth(
		&self,
		write: &TableWrite,
		mark: &ChangeMark,
	) -> Result<i64> {
		let (mut head, _) = self.head().await?;
		let held = self.entry(&write.table().name, write.key()).await?;
		let before = held.as_ref().map_or(0, |held| held.bytes);
		let place = (write.table().name.clone(), write.key().clone());
		let bytes = FeedEntry::bytes_of(write)?;
		let (entry, _) = self
			.entry_after(&mut head, &place, bytes, held, mark)
			.await?;
		(entry.bytes as i64 - before as i64).xok()
	}

	/// What says a record at `place`, said by `held` until now, is changed to
	/// one of `bytes` as `mark` says, at the next place of `head`, and the
	/// writes keeping what is kept beside it.
	async fn entry_after(
		&self,
		head: &mut FeedHead,
		(table, record): &(SmolStr, TableKey),
		bytes: u64,
		held: Option<FeedEntry>,
		mark: &ChangeMark,
	) -> Result<(FeedEntry, Vec<TableWrite>)> {
		let line = head.line();
		head.seq += 1;
		let mut added = Vec::new();
		// the end of an earlier line, which this one leaves
		if let Some(held) = held.clone().filter(|held| held.seq <= line.start) {
			added.push(self.version(head, held).await?);
		}
		added.extend(mark.version.clone());
		let mut kept = held.as_ref().map_or(0, |held| held.kept);
		let mut writes = Vec::new();
		for version in &added {
			kept += version.bytes()?;
			writes.push(self.keep(version.clone())?);
		}
		if let Some(remade) = &mark.remade {
			kept += Self::bytes_of_remade(remade)?;
			writes.push(self.keep(remade.clone())?);
		}
		let mut is_trimmed = held.as_ref().is_some_and(|held| held.is_trimmed);
		if kept > FeedEntry::MOST_KEPT {
			let mut versions = self.versions(table, record).await?;
			versions.sort_by_key(|version| version.place.seq);
			for version in versions {
				if kept <= FeedEntry::MOST_KEPT {
					break;
				}
				kept = kept.saturating_sub(version.bytes()?);
				is_trimmed = true;
				writes.push(
					self.tables
						.table::<FeedVersion>()
						.remove_write(version.key(), Precondition::Any),
				);
			}
		}
		let now = Timestamp::now();
		let entry = FeedEntry {
			seq: head.seq,
			table: table.clone(),
			record: record.clone(),
			written: match (mark.written, &held) {
				(Some(written), Some(held)) => held.written.max(written),
				(Some(written), None) => written,
				(None, _) => now,
			},
			bytes: bytes + kept,
			kept,
			is_trimmed,
			calls: held
				.map(|held| held.calls)
				.unwrap_or_default()
				.joined(&mark.calls),
		};
		(entry, writes).xok()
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

	/// The last place this has too of `lines`, come to `seen`, for a device
	/// told further: what it knows from there on this partition was never
	/// told, or has lost. A partition behind a place of the line it is writing
	/// came back older than it was, so that line is cut here.
	pub(super) async fn cut_before(
		&self,
		lines: &FeedLines,
		seen: u64,
	) -> Result<Option<u64>> {
		let (head, _) = self.head().await?;
		let shared = head.lines.shared(head.seq, lines, seen);
		if shared >= seen {
			return Ok(None);
		}
		let is_lost_here = head.lines.last().is_some_and(|written| {
			lines.iter().any(|line| {
				line.id == written.id && line.end.unwrap_or(seen) > head.seq
			})
		});
		if is_lost_here {
			self.begin_line().await?;
		}
		Ok(Some(shared))
	}

	/// Begin a new line, this partition brought back as it was at its last
	/// place.
	pub(super) async fn begin_line(&self) -> Result {
		self.begin_line_where(|head| Some(head.seq)).await
	}

	/// Begin a new line, this partition brought back as it was at `place` of
	/// the line `line` and gone on from there unlike it did before, unless
	/// another call did.
	pub(super) async fn begin_line_from(
		&self,
		line: Tid,
		place: u64,
	) -> Result {
		self.begin_line_where(|head| {
			head.lines
				.last()
				.is_some_and(|written| written.id == line)
				.then_some(place)
		})
		.await
	}

	/// Begin a new line, the one until now known up to where `end` says,
	/// `None` to begin none.
	async fn begin_line_where(
		&self,
		end: impl Send + Sync + Fn(&FeedHead) -> Option<u64>,
	) -> Result {
		let heads = self.tables.table::<FeedHead>();
		ConflictRetry::default()
			.run(|| async {
				let (mut head, precondition) = self.head().await?;
				let Some(end) = end(&head) else { return OK };
				head.begin_line_from(end)?;
				heads.put_if(head, precondition).await?;
				OK
			})
			.await
	}

	/// What this partition has of `lost`, a record a device knows which came
	/// through `lines`, `entry` saying when it last changed here.
	pub(super) async fn lost_base(
		&self,
		lost: &RuntimeRecord,
		lines: &FeedLines,
		entry: Option<&FeedEntry>,
	) -> Result<LostBase> {
		let Some(entry) = entry else {
			return LostBase::Version(None).xok();
		};
		let (head, _) = self.head().await?;
		let mut versions = self.versions(&entry.table, &entry.record).await?;
		let now = head.lines.place(entry.seq);
		if !versions.iter().any(|version| version.place == now) {
			versions.push(self.version(&head, entry.clone()).await?);
		}
		if versions
			.iter()
			.any(|version| head.is_through(&version.place, &lost.place))
		{
			return LostBase::Known.xok();
		}
		let through = lines.before(&lost.place);
		// nor is it known what was made of what, past where a line is known
		let is_apart = versions
			.iter()
			.any(|version| version.place.line == Tid::default());
		if through.is_empty() || is_apart {
			return LostBase::Unknown.xok();
		}
		for place in through {
			let mut is_beyond = false;
			let found = versions
				.iter()
				.filter(|version| version.place.line == place.line)
				.filter(|version| {
					let is_there = version.place.seq <= place.seq;
					is_beyond |= !is_there;
					is_there
				})
				.max_by_key(|version| version.place.seq);
			match (found, is_beyond) {
				(Some(version), _) => {
					return LostBase::Version(Some(version.clone())).xok();
				}
				// what it was there was not kept
				(None, true) => return LostBase::Unknown.xok(),
				(None, false) => {}
			}
		}
		match entry.is_trimmed {
			true => LostBase::Unknown,
			false => LostBase::Version(None),
		}
		.xok()
	}

	/// The record `entry` is of, as it is now.
	async fn version(
		&self,
		head: &FeedHead,
		entry: FeedEntry,
	) -> Result<FeedVersion> {
		FeedVersion {
			row: self
				.tables
				.get(entry.table.as_str(), entry.record.clone())
				.await?
				.map(|row| row.into_row().into_json_form()),
			place: head.lines.place(entry.seq),
			calls: entry.calls,
			table: entry.table,
			record: entry.record,
		}
		.xok()
	}

	/// Every version kept of the record at `record` of `table`.
	async fn versions(
		&self,
		table: &str,
		record: &TableKey,
	) -> Result<Vec<FeedVersion>> {
		self.tables
			.table::<FeedVersion>()
			.scan_all(FeedEntry::beside(table, record))
			.await
	}

	/// What each device's first call in a line moved of the record at
	/// `record` of `table`.
	pub(super) async fn remade(
		&self,
		table: &str,
		record: &TableKey,
	) -> Result<Vec<FeedRemade>> {
		self.tables
			.table::<FeedRemade>()
			.scan_all(FeedEntry::beside(table, record))
			.await
	}

	/// Whether `call` changed the record at `record` of `table`, in any line.
	pub(super) async fn is_made(
		&self,
		table: &str,
		record: &TableKey,
		call: &DeviceCall,
	) -> Result<bool> {
		self.entry(table, record)
			.await?
			.is_some_and(|entry| entry.calls.includes(call))
			.xok()
	}

	/// The record at `key` of `table` as it is, `None` where it never was
	/// here.
	pub(super) async fn record(
		&self,
		table: &str,
		key: &TableKey,
	) -> Result<Option<FeedChange>> {
		let Some(entry) = self.entry(table, key).await? else {
			return Ok(None);
		};
		let row = self.tables.get(entry.table.as_str(), key.clone()).await?;
		let (head, _) = self.head().await?;
		Ok(Some(entry.change(&head, row)))
	}

	/// `change` as it leaves for another feed, with what is kept beside it.
	pub(super) async fn part_record(
		&self,
		change: FeedChange,
	) -> Result<PartRecord> {
		let entry = self.entry(&change.table, &change.key).await?;
		let is_kept = entry.as_ref().is_some_and(|entry| entry.kept > 0);
		PartRecord {
			versions: match is_kept {
				true => self.versions(&change.table, &change.key).await?,
				false => Vec::new(),
			},
			remade: match is_kept {
				true => self.remade(&change.table, &change.key).await?,
				false => Vec::new(),
			},
			is_trimmed: entry.is_some_and(|entry| entry.is_trimmed),
			record: RuntimeRecord::of(change)?,
		}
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
		// read after them, so it says of each which line it is of
		let (head, _) = self.head().await?;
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
			changes.push(entry.change(&head, row));
		}
		FeedPage {
			changes,
			seq: last,
			lines: head.lines,
			more: is_full || page.cursor.is_some(),
		}
		.xok()
	}

	/// Land `writes`, every one or none, each of a record moved to the end of
	/// the feed, changed when and by whom `landing` says, now where it says
	/// nothing, and never earlier than it last was: a change made long ago and
	/// heard of now makes none after it older. An action asked to be woken
	/// moves the feed on too, so a copy of the partition has it.
	pub(super) async fn land_marked(
		&self,
		writes: Vec<TableWrite>,
		landing: Landing,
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
		if changed.is_empty() && !is_waking && landing.device.is_none() {
			return self.tables.apply(writes).await;
		}
		for write in writes
			.iter()
			.filter(|write| self.fed.contains(&write.table().name))
		{
			// past what one call of a device's holds it would reach none
			let found = FeedEntry::bytes_of(write)? as usize;
			let limit = RuntimeRecords::MAX_RECORD;
			if found > limit + FeedEntry::PLACE_BYTES as usize {
				return Err(TableError::Limit {
					backend: self.tables.describe().into(),
					what: "bytes of one record kept for an account".into(),
					limit,
					found,
				}
				.into());
			}
		}
		let is_put = writes
			.iter()
			.any(|write| matches!(write, TableWrite::Put { .. }));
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
				if changed.is_empty() && is_waking {
					head.line();
					head.seq += 1;
				}
				for (place, bytes) in &changed {
					let held = self.entry(&place.0, &place.1).await?;
					let held_bytes = held.as_ref().map_or(0, |held| held.bytes);
					let unmarked = ChangeMark::default();
					let mark = landing.marks.get(place).unwrap_or(&unmarked);
					let (entry, beside) = self
						.entry_after(&mut head, place, *bytes, held, mark)
						.await?;
					head.bytes =
						(head.bytes + entry.bytes).saturating_sub(held_bytes);
					writes.extend(beside);
					writes.push(entries.put_write(entry, Precondition::Any)?);
				}
				if let Some(device) = &landing.device {
					let cursor = device.cursor.landed(&head);
					let beside = cursor.bytes()? - device.before;
					head.bytes = head.bytes.saturating_add_signed(beside);
					writes.push(
						self.tables
							.table::<DeviceCursor>()
							.put_write(cursor, device.precondition.clone())?,
					);
				}
				if let Some(lines) = &landing.branch {
					head.add_branch(lines);
				}
				if is_put
					&& !landing.is_measured
					&& head.bytes > self.limit.max(before)
				{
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
			FeedRemade::table_name(),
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
		let first = page.changes[0].place.seq;
		page.changes
			.iter()
			.map(|change| change.place.seq - first)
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
