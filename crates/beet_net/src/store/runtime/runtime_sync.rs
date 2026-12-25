//! [`RuntimeSync`]: this device's copy of an account's records and the
//! runtime keeping them, brought together.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// This device's copy of the records an account's runtime keeps
/// ([`RuntimeRecords`]) brought together with them, over the
/// [`UserTableStore`] a page reads and writes at once, whether the runtime can
/// be reached or not.
///
/// Every write here leaves a mark saying when it was made ([`edits`]). A sync
/// sends each marked record as the verbs that change what both sides last had
/// into what this device has now, and lays over the device's copy everything
/// changed there since it last asked:
///
/// - a record only the runtime's side changed takes that;
/// - one both changed is merged field by field ([`RecordOp::merge`]), the
///   later write winning only where both changed one field, and every counter
///   moved by both, then sent again;
/// - one side removed and the other changed keeps the change.
///
/// What it is about to send is kept until it is answered, and sent again
/// exactly as it was where no answer came, so the runtime makes it once however
/// long that takes. Two tabs of one browser share the copy and may sync at
/// once: each step lands only over the state it was worked out from.
///
/// [`edits`]: Self::edits
#[derive(Debug, Clone)]
pub struct RuntimeSync {
	/// The device's copy, which also keeps what it last synced.
	local: TableStore,
	/// The runtime, as the account.
	client: RecordsClient,
	/// The collections the runtime keeps.
	collections: Collections,
	/// How a step another tab overtook is worked out again.
	retry: ConflictRetry,
}

/// What one [`RuntimeSync::sync`] did, each record by its table and key.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RuntimeSyncReport {
	/// Records the runtime had changed, written here.
	pub pulled: Vec<(SmolStr, TableKey)>,
	/// Records this device changed, made there.
	pub pushed: Vec<(SmolStr, TableKey)>,
	/// Records both changed, merged.
	pub merged: Vec<(SmolStr, TableKey)>,
	/// Records the runtime refuses as this device has them, with why: kept
	/// here as they are, and sent again once they change.
	pub refused: Vec<(SmolStr, TableKey, SmolStr)>,
	/// The place this device's copy came to, one on for each record changed
	/// there since it began.
	pub seq: u64,
}

impl RuntimeSyncReport {
	/// Whether neither side had anything the other lacked.
	pub fn is_quiet(&self) -> bool {
		self.is_unchanged_here()
			&& self.pushed.is_empty()
			&& self.refused.is_empty()
	}

	/// Whether nothing shown on this device changed.
	pub fn is_unchanged_here(&self) -> bool {
		self.pulled.is_empty() && self.merged.is_empty()
	}
}

/// A record changed here and not yet made by the runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct RuntimeEdit {
	/// The table.
	table: SmolStr,
	/// The record's key in it.
	record: TableKey,
	/// When it was last changed.
	written: Timestamp,
	/// The version that change left, so a mark says which change it is of.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	left: Option<Cid>,
	/// Why the runtime refuses it as it is.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	refused: Option<SmolStr>,
}

impl TableStoreRow for RuntimeEdit {
	fn table_name() -> SmolStr { "runtime-edits".into() }
	fn key(&self) -> TableKey { RuntimeSync::place(&self.table, &self.record) }
}

/// Where this device has come to with the runtime, the one row of its table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct RuntimeCursor {
	/// The name this copy goes by, made up with it.
	device: Uuid,
	/// The number of its last call making changes.
	number: u64,
	/// The place it last saw.
	since: u64,
	/// The collections it has asked after, so one a newer release declares is
	/// asked after from the start.
	collections: BTreeSet<Nsid>,
	/// What it sent under `number` and has had no answer to.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	sent: Vec<SentRecord>,
}

impl TableStoreRow for RuntimeCursor {
	fn table_name() -> SmolStr { "runtime-cursor".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl RuntimeCursor {
	const KEY: &'static str = "cursor";

	/// Whether the call `other` makes is this one's: one of a number, sent
	/// once from a place, however its records read back.
	fn is_call(&self, other: &Self) -> bool {
		(self.device, self.number, self.since, self.sent.len())
			== (other.device, other.number, other.since, other.sent.len())
	}
}

/// One record as it was sent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SentRecord {
	/// The change.
	change: DeviceChange,
	/// The record it makes, its row's wire form, `None` for a removal.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	row: Option<Value>,
}

/// One record of this device's copy while an answer is laid over it: each row
/// as it was read, and as it is to be.
struct LocalRecord {
	table: SmolStr,
	key: TableKey,
	read: LocalRows,
	next: LocalRows,
}

/// What this device keeps of one record.
#[derive(Clone)]
struct LocalRows {
	/// The record.
	record: Option<StoredRow>,
	/// The record as both sides last had it.
	base: Option<StoredRow>,
	/// The mark of its change.
	edit: Option<RuntimeEdit>,
}

impl RuntimeSync {
	/// The table of the device's copy keeping each record as both sides last
	/// had it, keyed `<table>/<key>`.
	pub const BASE: &'static str = "runtime-base";
	/// The most bytes of changes one call sends, so a call holding more than
	/// one record is never refused for its size.
	const SEND_BYTES: usize = RuntimeRecords::MAX_BYTES / 4;

	/// The sync of `local`, this device's copy, with the runtime `client`
	/// reaches as the account, for each of `collections` it keeps.
	pub fn new(
		local: TableStore,
		client: RecordsClient,
		collections: &Collections,
	) -> Self {
		Self {
			local,
			client,
			collections: collections.runtime_kept(),
			retry: default(),
		}
	}

	/// Tell `to` what `from`, another copy on this device, had yet to send of
	/// the record at `key` of `table`, which `to` was just given: a visitor's
	/// records go to whoever signs in, and so to their runtime.
	///
	/// ## Errors
	/// Errors where either copy cannot be written.
	pub async fn hand_over(
		from: &TableStore,
		to: &TableStore,
		table: &str,
		key: &TableKey,
	) -> Result {
		let place = Self::place(table, key);
		let (from, to) =
			(from.table::<RuntimeEdit>(), to.table::<RuntimeEdit>());
		if let Some(edit) = from.get(place.clone()).await? {
			to.put(edit).await?;
			from.remove(place).await?;
		}
		OK
	}

	/// The tables of the device's copy a sync keeps for itself.
	pub fn tables() -> [SmolStr; 3] {
		[
			Self::BASE.into(),
			RuntimeEdit::table_name(),
			RuntimeCursor::table_name(),
		]
	}

	/// The mark each of `writes` of a record the runtime keeps lands with, so
	/// the next sync sends it.
	pub(crate) fn edits(
		local: &TableStore,
		collections: &Collections,
		writes: &[TableWrite],
	) -> Result<Vec<TableWrite>> {
		let now = Timestamp::now();
		let edits = local.table::<RuntimeEdit>();
		writes
			.iter()
			.filter(|write| {
				Self::is_kept(collections, &write.table().name, write.key())
			})
			.map(|write| {
				edits.put_write(
					RuntimeEdit {
						table: write.table().name.clone(),
						record: write.key().clone(),
						written: now,
						left: match write {
							TableWrite::Put { row, .. } => {
								Some(row.cid().clone())
							}
							TableWrite::Remove { .. } => None,
						},
						refused: None,
					},
					Precondition::Any,
				)
			})
			.collect()
	}

	/// Whether the runtime keeps the record at `key` of `table`.
	fn is_kept(
		collections: &Collections,
		table: &SmolStr,
		key: &TableKey,
	) -> bool {
		Nsid::parse(table)
			.and_then(|collection| {
				RuntimeRecords::decl(
					collections,
					&collection,
					&Rkey::parse(key.as_str())?,
				)
			})
			.is_ok()
	}

	/// The key of the record at `key` of `table` in the sync's own tables.
	fn place(table: &str, key: &TableKey) -> TableKey {
		format!("{table}/{key}").into()
	}

	/// Send everything changed here, and lay everything changed there over
	/// this device's copy, until neither has anything the other lacks.
	///
	/// ## Errors
	/// Errors where the runtime cannot be reached or refuses the call, what it
	/// was sent kept to be sent again, and where the device's copy cannot be
	/// read or written.
	pub async fn sync(&self) -> Result<RuntimeSyncReport> {
		let mut report = RuntimeSyncReport::default();
		let mut more = false;
		loop {
			let cursor =
				self.retry.run(|| async { self.send(!more).await }).await?;
			let reply = self
				.client
				.sync_records(&RuntimeSyncRequest {
					device: cursor.device,
					number: cursor.number,
					changes: cursor
						.sent
						.iter()
						.map(|sent| sent.change.clone())
						.collect(),
					since: cursor.since,
				})
				.await?;
			self.retry
				.run(|| async { self.land(&cursor, &reply).await })
				.await?
				.xmap(|landed| report.extend(landed));
			more = reply.more;
			report.seq = reply.seq;
			if !more && !self.is_pending().await? {
				return report.xok();
			}
		}
	}

	/// Whether a change made here waits to be sent.
	async fn is_pending(&self) -> Result<bool> {
		self.edits_waiting()
			.await
			.map(|edits| edits.iter().any(|edit| edit.refused.is_none()))
	}

	async fn edits_waiting(&self) -> Result<Vec<RuntimeEdit>> {
		self.local.table::<RuntimeEdit>().scan_all(default()).await
	}

	/// The call to make now: the last again where no answer came to it, else
	/// one of what changed here since where `is_sending`, kept before it is
	/// made.
	async fn send(&self, is_sending: bool) -> Result<RuntimeCursor> {
		let cursors = self.local.table::<RuntimeCursor>();
		let held = cursors.get_with_cid(RuntimeCursor::KEY).await?;
		let precondition = match &held {
			Some((_, cid)) => Precondition::Matches(cid.clone()),
			None => Precondition::Absent,
		};
		let mut cursor = match held {
			Some((cursor, _)) => cursor,
			None => RuntimeCursor {
				device: uuid_ext::now_v7(),
				number: 0,
				since: 0,
				collections: default(),
				sent: default(),
			},
		};
		if !cursor.sent.is_empty() {
			return cursor.xok();
		}
		let mut writes = self.begin(&mut cursor).await?;
		if is_sending && writes.is_empty() {
			let (sent, settled) = self.changes().await?;
			if !sent.is_empty() {
				cursor.number += 1;
				cursor.sent = sent;
			}
			writes.extend(settled);
		}
		if writes.is_empty()
			&& cursor.sent.is_empty()
			&& precondition != Precondition::Absent
		{
			return cursor.xok();
		}
		writes.push(cursors.put_write(cursor.clone(), precondition)?);
		self.local.apply(writes).await?;
		cursor.xok()
	}

	/// Ask after each collection `cursor` has not before from the start, what
	/// this device already holds of it, ie from before the runtime kept it,
	/// marked to be sent.
	async fn begin(
		&self,
		cursor: &mut RuntimeCursor,
	) -> Result<Vec<TableWrite>> {
		let edits = self.local.table::<RuntimeEdit>();
		let mut writes = Vec::new();
		for decl in &self.collections.0 {
			if !cursor.collections.insert(decl.name.clone()) {
				continue;
			}
			cursor.since = 0;
			let table = SmolStr::from(decl.name.as_str());
			let mark = self
				.local
				.get(SeededMark::COLLECTION.as_str(), decl.name.as_str())
				.await?
				.map(|row| (SeededMark::COLLECTION.as_str().into(), row));
			let held = self
				.local
				.scan_all(table.as_str(), default())
				.await?
				.into_iter()
				.map(|row| (table.clone(), row));
			for (table, row) in held.chain(mark) {
				if edits.exists(Self::place(&table, row.key())).await? {
					continue;
				}
				writes.push(edits.put_write(
					RuntimeEdit {
						table,
						record: row.key().clone(),
						// written before anything here says when
						written: Timestamp::from_secs(0),
						left: Some(row.cid().clone()),
						refused: None,
					},
					Precondition::Absent,
				)?);
			}
		}
		writes.xok()
	}

	/// The next of what changed here to send, and the writes settling each
	/// mark of a record that says nothing new.
	async fn changes(&self) -> Result<(Vec<SentRecord>, Vec<TableWrite>)> {
		let edits = self.local.table::<RuntimeEdit>();
		let (mut sent, mut settled) = (Vec::new(), Vec::new());
		let mut bytes = 0;
		for edit in self.edits_waiting().await? {
			if edit.refused.is_some() {
				continue;
			}
			if sent.len() == RuntimeRecords::MAX_CHANGES {
				break;
			}
			let rows = self.rows(&edit.table, &edit.record).await?;
			let ops = self.ops(&edit.table, &edit.record, &rows)?;
			let mark = Precondition::Matches(
				edits.stored(edit.clone())?.cid().clone(),
			);
			if ops.is_empty() {
				settled.push(edits.remove_write(
					Self::place(&edit.table, &edit.record),
					mark,
				));
				continue;
			}
			let change = SentRecord {
				change: DeviceChange {
					collection: Nsid::parse(&edit.table)?,
					key: Rkey::parse(edit.record.as_str())?,
					ops,
					saw: rows.base.as_ref().map(|row| row.cid().clone()),
					written: edit.written,
				},
				row: rows.record.map(|row| row.into_row().into_json_form()),
			};
			let size = MediaType::Json.serialize(&change.change)?.len();
			if size > RuntimeRecords::MAX_BYTES - 1024 {
				let refused = format!(
					"it is {size} bytes, and one record is at most {}",
					RuntimeRecords::MAX_BYTES
				);
				settled.push(edits.put_write(
					RuntimeEdit {
						refused: Some(refused.into()),
						..edit
					},
					mark,
				)?);
				continue;
			}
			bytes += size;
			if !sent.is_empty() && bytes > Self::SEND_BYTES {
				break;
			}
			sent.push(change);
		}
		(sent, settled).xok()
	}

	/// The verbs making the record as both sides last had it the one here.
	fn ops(
		&self,
		table: &SmolStr,
		key: &TableKey,
		rows: &LocalRows,
	) -> Result<Vec<RecordOp>> {
		let (decl, rkey) = self.decl(table, key)?;
		let base = Self::value(&rkey, rows.base.as_ref())?;
		let record = Self::value(&rkey, rows.record.as_ref())?;
		let ops = RecordOp::diff(&decl, base.as_ref(), record.as_ref())?;
		match (ops.is_empty(), &rows.base, &rows.record) {
			// one kept as its default says nothing of its fields, and is
			// there all the same
			(true, None, Some(_)) => vec![RecordOp::Set {
				value: Value::Map(default()),
			}],
			_ => ops,
		}
		.xok()
	}

	fn decl(
		&self,
		table: &SmolStr,
		key: &TableKey,
	) -> Result<(CollectionDecl, Rkey)> {
		let key = Rkey::parse(key.as_str())?;
		let decl = RuntimeRecords::decl(
			&self.collections,
			&Nsid::parse(table)?,
			&key,
		)?;
		(decl, key).xok()
	}

	fn value(key: &Rkey, row: Option<&StoredRow>) -> Result<Option<Value>> {
		row.map(|row| RuntimeRecords::value_of(key, row.clone()))
			.transpose()
	}

	/// What this device keeps of the record at `key` of `table`.
	async fn rows(&self, table: &SmolStr, key: &TableKey) -> Result<LocalRows> {
		let place = Self::place(table, key);
		LocalRows {
			record: self.local.get(table.as_str(), key.clone()).await?,
			base: self
				.local
				.get(Self::BASE, place.clone())
				.await?
				.map(|row| StoredRow::new(key.clone(), row.into_row()))
				.transpose()?,
			edit: self.local.table::<RuntimeEdit>().get(place).await?,
		}
		.xok()
	}

	/// Lay `reply`, the answer to the call `sent`, over the device's copy,
	/// every record of it and the place it comes to as one.
	async fn land(
		&self,
		sent: &RuntimeCursor,
		reply: &RuntimeSyncReply,
	) -> Result<RuntimeSyncReport> {
		let mut report = RuntimeSyncReport::default();
		let cursors = self.local.table::<RuntimeCursor>();
		let held = cursors.get_with_cid(RuntimeCursor::KEY).await?;
		let Some((held, cid)) = held.filter(|(held, _)| held.is_call(sent))
		else {
			// another tab has landed this or a later one
			return report.xok();
		};
		if reply.outcomes.len() != sent.sent.len() {
			bevybail!(
				"the runtime was sent {} changes and answered for {}",
				sent.sent.len(),
				reply.outcomes.len()
			);
		}
		let mut records = Vec::<LocalRecord>::new();
		for (sent, outcome) in sent.sent.iter().zip(&reply.outcomes) {
			let change = &sent.change;
			let table = SmolStr::from(change.collection.as_str());
			let key = TableKey::from(change.key.as_str());
			let place = (table.clone(), key.clone());
			let mut record = self.read(table, key).await?;
			match outcome {
				ChangeOutcome::Made => {
					// the version both now have is among those answered
					record.next.base =
						Self::row_of(&change.key, sent.row.as_ref())?;
					if Self::cid(&record.next.base)
						== Self::cid(&record.next.record)
					{
						record.next.edit = None;
					}
					report.pushed.push(place);
				}
				ChangeOutcome::Overtaken => {}
				ChangeOutcome::Refused(reason) => {
					// unless it was changed since
					if let Some(edit) = &mut record.next.edit
						&& edit.written == change.written
					{
						edit.refused = Some(reason.clone());
					}
					report.refused.push((place.0, place.1, reason.clone()));
				}
			}
			records.push(record);
		}
		for upstream in &reply.records {
			let table = SmolStr::from(upstream.collection.as_str());
			let key = TableKey::from(upstream.key.as_str());
			// one a newer release declares, asked after once this one does
			if !Self::is_kept(&self.collections, &table, &key) {
				continue;
			}
			let row = Self::row_of(&upstream.key, upstream.record.as_ref())?;
			let idx = match records
				.iter()
				.position(|record| record.table == table && record.key == key)
			{
				Some(idx) => idx,
				None => {
					records.push(self.read(table.clone(), key.clone()).await?);
					records.len() - 1
				}
			};
			self.lay(&mut records[idx], row, upstream.written, &mut report)?;
		}
		let mut writes = Vec::new();
		for record in records {
			writes.extend(self.writes(record)?);
		}
		writes.push(cursors.put_write(
			RuntimeCursor {
				since: reply.seq,
				number: reply.number,
				sent: default(),
				..held
			},
			Precondition::Matches(cid),
		)?);
		self.local.apply(writes).await?;
		report.xok()
	}

	async fn read(&self, table: SmolStr, key: TableKey) -> Result<LocalRecord> {
		let read = self.rows(&table, &key).await?;
		LocalRecord {
			table,
			key,
			next: read.clone(),
			read,
		}
		.xok()
	}

	/// Lay `upstream`, the record as the runtime has it since `written`, over
	/// `record`.
	fn lay(
		&self,
		record: &mut LocalRecord,
		upstream: Option<StoredRow>,
		written: Timestamp,
		report: &mut RuntimeSyncReport,
	) -> Result {
		let place = (record.table.clone(), record.key.clone());
		let next = &mut record.next;
		let is_new = Self::cid(&upstream) != Self::cid(&next.base);
		let base = core::mem::replace(&mut next.base, upstream.clone());
		if Self::cid(&upstream) == Self::cid(&next.record) {
			next.edit = None;
			return OK;
		}
		let Some(edit) = &mut next.edit else {
			next.record = upstream;
			report.pulled.push(place);
			return OK;
		};
		if !is_new {
			return OK;
		}
		match (&next.record, &upstream) {
			// removed there and changed here, so made again
			(Some(_), None) => {}
			// changed there and removed here, so it stays
			(None, _) => {
				next.record = upstream;
				next.edit = None;
			}
			(Some(local), Some(there)) => {
				let (decl, key) = self.decl(&place.0, &place.1)?;
				let merged = RecordOp::merge(
					&decl,
					Self::value(&key, base.as_ref())?.as_ref(),
					&RuntimeRecords::value_of(&key, local.clone())?,
					&RuntimeRecords::value_of(&key, there.clone())?,
					edit.written > written,
				)?;
				let merged = StoredRecord {
					key,
					value: merged,
					author: None,
				}
				.into_row(&Nsid::parse(&place.0)?)?;
				// what it was refused for may be mended by the other's change
				edit.refused = None;
				edit.left = Some(merged.cid().clone());
				if merged.cid() == there.cid() {
					next.edit = None;
				}
				next.record = Some(merged);
			}
		}
		report.merged.push(place);
		OK
	}

	/// The writes making `record` what it is to be, each over what was read.
	fn writes(&self, record: LocalRecord) -> Result<Vec<TableWrite>> {
		let LocalRecord {
			table,
			key,
			read,
			next,
		} = record;
		let place = Self::place(&table, &key);
		let write = |table: SmolStr,
		             key: TableKey,
		             read: Option<StoredRow>,
		             next: Option<StoredRow>| {
			let precondition = match &read {
				Some(read) => Precondition::Matches(read.cid().clone()),
				None => Precondition::Absent,
			};
			match (Self::cid(&read) == Self::cid(&next), next) {
				(true, _) => None,
				(false, Some(row)) => Some(TableWrite::Put {
					table: table.into(),
					row,
					precondition,
				}),
				(false, None) => Some(TableWrite::Remove {
					table: table.into(),
					key,
					precondition,
				}),
			}
		};
		let based = |row: Option<StoredRow>| {
			row.map(|row| StoredRow::new(place.clone(), row.into_row()))
				.transpose()
		};
		let edits = self.local.table::<RuntimeEdit>();
		let marked = |edit: Option<RuntimeEdit>| {
			edit.map(|edit| edits.stored(edit)).transpose()
		};
		[
			write(table, key, read.record, next.record),
			write(
				Self::BASE.into(),
				place.clone(),
				based(read.base)?,
				based(next.base)?,
			),
			write(
				RuntimeEdit::table_name(),
				place.clone(),
				marked(read.edit)?,
				marked(next.edit)?,
			),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.xok()
	}

	fn cid(row: &Option<StoredRow>) -> Option<&Cid> {
		row.as_ref().map(StoredRow::cid)
	}

	fn row_of(key: &Rkey, row: Option<&Value>) -> Result<Option<StoredRow>> {
		row.map(|row| {
			StoredRow::new(key.as_str(), Row::from_json_form(row.clone())?)
		})
		.transpose()
	}
}

impl RuntimeSyncReport {
	/// This report with what the next call of the same sync did.
	fn extend(&mut self, next: Self) {
		self.pulled.extend(next.pulled);
		self.pushed.extend(next.pushed);
		self.merged.extend(next.merged);
		self.refused.extend(next.refused);
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use alloc::sync::Arc;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::AtomicU32;
	use core::sync::atomic::Ordering;

	const NOTE: Nsid = nsid!("org.beet.beetmania.note");
	const KEY: &str = "3lf2a7kq3xc2a";

	/// A note of a title and whether it is done, counting its visits.
	fn notes() -> CollectionDecl {
		let field = |name: &str, schema: ValueSchema| {
			NamedFieldSchema::new(name, schema).with_on_missing(OnMissing::Zero)
		};
		let mut decl = CollectionDecl::table(
			NOTE,
			RecordKeyKind::Tid,
			ValueSchema::Struct(StructSchema {
				fields: vec![
					field("title", ValueSchema::String(default())),
					field("done", ValueSchema::Bool(default())),
					field("visits", ValueSchema::I64(default())),
				],
				..default()
			}),
		);
		decl.owner = Owner::User;
		decl.kept = RecordsKept::Runtime;
		let nobody = || Some(vec![Grantee::Nobody]);
		decl.grants.fields.insert("visits".into(), FieldGrants {
			set: None,
			increment: nobody(),
			decrement: nobody(),
		});
		decl
	}

	const BEET: Nsid = nsid!("org.beet.beetmania.beet");

	/// A beet weighed and scanned, what json alone has no exact form for.
	fn beets() -> CollectionDecl {
		let mut decl = CollectionDecl::table(
			BEET,
			RecordKeyKind::Tid,
			ValueSchema::Struct(StructSchema {
				fields: vec![
					NamedFieldSchema::new(
						"weight",
						ValueSchema::F64(default()),
					),
					NamedFieldSchema::new(
						"scan",
						ValueSchema::Bytes(default()),
					),
				],
				..default()
			}),
		);
		decl.owner = Owner::User;
		decl.kept = RecordsKept::Runtime;
		decl
	}

	fn collections() -> Collections { Collections(vec![notes(), beets()]) }

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn id(key: &str) -> RecordId {
		RecordId::named(NOTE, Rkey::parse(key).unwrap())
	}

	/// An account's runtime, and how its answers fail to arrive.
	#[derive(Clone)]
	struct Runtime {
		records: RuntimeRecords,
		/// Whether the next answer is lost after the call was made.
		is_losing: Arc<AtomicBool>,
		calls: Arc<AtomicU32>,
	}

	impl Runtime {
		fn new() -> Self { Self::over(tables()) }

		fn over(tables: TableStore) -> Self {
			Self {
				records: RuntimeRecords::new(tables, &collections()),
				is_losing: default(),
				calls: default(),
			}
		}

		fn client(&self) -> RecordsClient {
			let runtime = self.clone();
			RecordsClient::new("runtime:test", move |request: Request| {
				let runtime = runtime.clone();
				Box::pin(async move {
					runtime.calls.fetch_add(1, Ordering::SeqCst);
					let bytes = request.into_parts().1.into_bytes().await?;
					let reply = runtime
						.records
						.sync(MediaType::Json.deserialize(&bytes)?)
						.await?;
					if runtime.is_losing.swap(false, Ordering::SeqCst) {
						bevybail!("the connection dropped");
					}
					Response::with_json(&reply)
				})
			})
		}

		/// A device of the account's, holding nothing yet.
		fn device(&self) -> Device {
			Device(
				Records::user(tables())
					.with_collections(&collections())
					.with_runtime(self.client()),
			)
		}

		/// The record at `key` here.
		async fn held(&self, key: &str) -> Option<Value> {
			let key = Rkey::parse(key).unwrap();
			self.records
				.store()
				.get(NOTE.as_str(), &key)
				.await
				.unwrap()
				.map(|row| RuntimeRecords::value_of(&key, row).unwrap())
		}
	}

	struct Device(Records);

	impl Device {
		async fn change(&self, op: RecordOp) {
			self.0.change(&id(KEY), vec![op]).await.unwrap();
		}
		async fn set(&self, value: Value) {
			self.change(RecordOp::Set { value }).await;
		}
		async fn sync(&self) -> RuntimeSyncReport {
			self.0.sync_runtime().await.unwrap()
		}
		async fn held(&self) -> Option<Value> {
			self.0.stored(&id(KEY)).await.unwrap()
		}
	}

	fn note(title: &str, done: bool, visits: i64) -> Value {
		value!({ "title": title, "done": done, "visits": visits })
	}

	/// A float and bytes are the same on both sides, a whole float a float
	/// still, so nothing moves again.
	#[beet_core::test]
	async fn carries_floats_and_bytes_exactly() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		let beet = RecordId::named(BEET, Rkey::parse(KEY).unwrap());
		let value = |weight: f64| {
			value!({
				"weight": weight,
				"scan": (Value::Bytes(vec![0, 159, 146, 150].into())),
			})
		};
		let change = async |device: &Device, op: RecordOp| {
			device.0.change(&beet, vec![op]).await.unwrap();
		};
		change(&laptop, RecordOp::Create { value: value(2.0) }).await;
		laptop.sync().await.pushed.len().xpect_eq(1);
		phone.sync().await.pulled.len().xpect_eq(1);
		phone
			.0
			.stored(&beet)
			.await
			.unwrap()
			.xpect_eq(Some(value(2.0)));
		let set = value!({ "weight": 0.1 });
		change(&phone, RecordOp::Set { value: set }).await;
		phone.sync().await.pushed.len().xpect_eq(1);
		laptop.sync().await.pulled.len().xpect_eq(1);
		laptop
			.0
			.stored(&beet)
			.await
			.unwrap()
			.xpect_eq(Some(value(0.1)));
		for device in [&laptop, &phone] {
			device.sync().await.is_quiet().xpect_true();
		}
	}

	/// Two devices change one record apart: a field each changed is kept, the
	/// later has a field both did, and a counter counts both.
	#[beet_core::test]
	async fn merges_two_devices() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await.pushed.len().xpect_eq(1);
		phone.sync().await.pulled.len().xpect_eq(1);
		phone.held().await.xpect_eq(Some(note("plant", false, 0)));

		phone.set(value!({ "done": true, "title": "water" })).await;
		phone.change(RecordOp::increment("visits")).await;
		time_ext::sleep_millis(5).await;
		laptop.set(value!({ "title": "plant the beans" })).await;
		laptop.change(RecordOp::increment("visits")).await;
		laptop.change(RecordOp::increment("visits")).await;

		phone.sync().await;
		laptop.sync().await.merged.len().xpect_eq(1);
		phone.sync().await;
		let merged = Some(note("plant the beans", true, 3));
		laptop.held().await.xpect_eq(merged.clone());
		phone.held().await.xpect_eq(merged.clone());
		runtime.held(KEY).await.xpect_eq(merged);
		// and nothing is left to say
		for device in [&laptop, &phone] {
			device.sync().await.is_quiet().xpect_true();
		}
	}

	/// The earlier write of a field both changed loses, though it is synced
	/// last.
	#[beet_core::test]
	async fn the_later_write_wins_whichever_syncs_last() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		laptop.set(value!({ "title": "earlier" })).await;
		time_ext::sleep_millis(5).await;
		phone.set(value!({ "title": "later" })).await;
		phone.sync().await;
		laptop.sync().await;
		laptop.held().await.xpect_eq(Some(note("later", false, 0)));
	}

	/// A removal is kept unless the other device changed the record.
	#[beet_core::test]
	async fn a_change_is_kept_over_a_removal() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.sync().await;
		phone.sync().await;
		// each way round
		for (removing, changing, title) in
			[(&laptop, &phone, "water"), (&phone, &laptop, "weed")]
		{
			removing.change(RecordOp::Delete).await;
			changing.set(value!({ "title": title })).await;
			removing.sync().await;
			changing.sync().await;
			removing.sync().await;
			for device in [removing, changing] {
				device.held().await.xpect_eq(Some(note(title, false, 0)));
			}
		}
		laptop.change(RecordOp::Delete).await;
		laptop.sync().await;
		phone.sync().await.pulled.len().xpect_eq(1);
		phone.held().await.xpect_none();
		runtime.held(KEY).await.xpect_none();
	}

	/// A call whose answer is lost is made once, however much later it is
	/// made again and whatever changed meanwhile.
	#[beet_core::test]
	async fn a_call_made_again_changes_nothing() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		laptop
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		laptop.change(RecordOp::increment("visits")).await;
		runtime.is_losing.store(true, Ordering::SeqCst);
		laptop.0.sync_runtime().await.unwrap_err();
		// a month of the other device's changes later
		phone.sync().await;
		for _ in 0..3 {
			phone.change(RecordOp::increment("visits")).await;
			phone.sync().await;
		}
		// this one's go on too, offline
		laptop.change(RecordOp::increment("visits")).await;
		laptop.sync().await;
		laptop.held().await.xpect_eq(Some(note("plant", false, 5)));
		runtime
			.held(KEY)
			.await
			.xpect_eq(Some(note("plant", false, 5)));
	}

	/// A record the runtime refuses stays as it is here, is said once and
	/// holds back no other, and goes once it is mended.
	#[beet_core::test]
	async fn a_refused_record_holds_back_no_other() {
		let runtime = Runtime::new();
		let device = runtime.device();
		// written around the fields' own check, ie by a release declaring them
		// otherwise
		let unchecked = Records::user(device.0.stores()[0].1.clone())
			.with_collections(&Collections(vec![CollectionDecl {
				fields: None,
				..notes()
			}]));
		unchecked
			.put(&id(KEY), value!({ "title": 3 }))
			.await
			.unwrap();
		let other = "3lf2a7kq3xc2b";
		device
			.0
			.put(&id(other), note("water", false, 0))
			.await
			.unwrap();
		let report = device.sync().await;
		report.pushed.len().xpect_eq(1);
		report.refused.len().xpect_eq(1);
		report.refused[0].2.as_str().xpect_contains("title");
		runtime.held(other).await.xpect_some();
		device.sync().await.is_quiet().xpect_true();
		device.0.put(&id(KEY), note("3", false, 0)).await.unwrap();
		device.sync().await.pushed.len().xpect_eq(1);
		runtime.held(KEY).await.xpect_some();
	}

	/// What a device held before the runtime kept it is sent, and a device
	/// that lets go of its copy takes the runtime's.
	#[beet_core::test]
	async fn takes_what_a_device_held_before() {
		let runtime = Runtime::new();
		let store = tables();
		Records::user(store.clone())
			.with_collections(&Collections(vec![CollectionDecl {
				kept: RecordsKept::Space,
				..notes()
			}]))
			.put(&id(KEY), note("plant", false, 0))
			.await
			.unwrap();
		let device = Device(
			Records::user(store)
				.with_collections(&collections())
				.with_runtime(runtime.client()),
		);
		device.sync().await.pushed.len().xpect_eq(1);
		runtime.held(KEY).await.xpect_some();
		device.0.reset().await.unwrap();
		device.held().await.xpect_none();
		device.sync().await.pulled.len().xpect_eq(1);
		device.held().await.xpect_some();
	}

	/// Two tabs of one copy syncing at once send each change once.
	#[beet_core::test]
	async fn two_tabs_send_each_change_once() {
		let runtime = Runtime::new();
		let device = runtime.device();
		device
			.change(RecordOp::Create {
				value: value!({ "title": "plant" }),
			})
			.await;
		device.sync().await;
		for _ in 0..4 {
			device.change(RecordOp::increment("visits")).await;
			let tabs = [&device, &device, &device]
				.map(|device| device.0.sync_runtime());
			async_ext::try_join_all(tabs).await.unwrap();
		}
		let held = Some(note("plant", false, 4));
		device.held().await.xpect_eq(held.clone());
		runtime.held(KEY).await.xpect_eq(held);
	}

	/// More records than one call or one page holds all go and all come.
	#[beet_core::test]
	async fn moves_more_than_a_page() {
		let runtime = Runtime::new();
		let (laptop, phone) = (runtime.device(), runtime.device());
		let count = RuntimeRecords::PAGE + 5;
		for idx in 0..count {
			let key: Rkey =
				Tid::from_parts(1_700_000_000_000_000 + idx as u64, 0).into();
			laptop
				.0
				.put(&RecordId::named(NOTE, key), note("plant", false, 0))
				.await
				.unwrap();
		}
		laptop.sync().await.pushed.len().xpect_eq(count);
		phone.sync().await.pulled.len().xpect_eq(count);
		phone.0.list(&NOTE).await.unwrap().len().xpect_eq(count);
	}
}
