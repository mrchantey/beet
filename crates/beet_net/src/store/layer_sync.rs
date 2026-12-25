//! [`LayerSync`]: a layer's records on this device synced with an upstream
//! copy of them.
use crate::prelude::*;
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
///   since nothing says which came later, but for each counter
///   ([`with_counters`](Self::with_counters)), which sums both sides' moves
///   since the base, so two devices' offline increments both count;
/// - one side removed and the other changed keeps the change, since a
///   removal leaves no time to say which came later;
/// - an [`AuthorizationRecord`] merges action by action, one either side
///   revoked staying revoked ([`AuthorizationRecord::merge`]).
///
/// Each write, here or upstream, is conditional on the row the sync read, so
/// another device's sync and what the user writes here meanwhile are never
/// lost: a record that moved is read and merged again ([`ConflictRetry`]). A
/// merge lands here first, with what it merged from upstream as its base, so
/// one cut off before it reached upstream merges nothing twice.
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
	/// Each table's counter fields, by path.
	counters: BTreeMap<SmolStr, Vec<SmolStr>>,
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
}

/// One record as a sync read it: on this device, upstream, and as it last
/// synced.
#[derive(Debug)]
struct ReadRecord {
	local: Option<StoredRow>,
	upstream: Option<StoredRow>,
	base: Option<StoredRow>,
}

/// Which way a record went.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordMove {
	/// Written here.
	Pulled,
	/// Written upstream.
	Pushed,
	/// Merged and written to both.
	Merged,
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
	}
}

impl LayerSync {
	/// The table of the local store keeping each record as it last synced,
	/// keyed `<table>/<key>`.
	pub const BASE: &'static str = "sync-base";

	/// The sync of `local`, this device's copy, with `upstream`.
	pub fn new(local: TableStore, upstream: TableStore) -> Self {
		Self {
			local,
			upstream,
			counters: default(),
		}
	}

	/// This sync summing the counter `fields` of each record of `table`
	/// both sides changed, rather than keeping this device's.
	pub fn with_counters(
		mut self,
		table: impl Into<SmolStr>,
		fields: impl IntoIterator<Item = SmolStr>,
	) -> Self {
		self.counters
			.entry(table.into())
			.or_default()
			.extend(fields);
		self
	}

	/// Sync every record of `tables` both ways.
	///
	/// ## Errors
	/// Errors when a store cannot be read or written, a record both changed
	/// does not read, or one keeps moving beneath the sync.
	pub async fn sync(&self, tables: &[SmolStr]) -> Result<LayerSyncReport> {
		let mut report = LayerSyncReport::default();
		for table in tables {
			let mut local =
				Self::rows(&self.local, table, Scan::default()).await?;
			let mut upstream =
				Self::rows(&self.upstream, table, Scan::default()).await?;
			let mut base = self.bases(table).await?;
			let keys = local
				.keys()
				.chain(upstream.keys())
				.chain(base.keys())
				.cloned()
				.collect::<BTreeSet<_>>();
			for key in keys {
				let read = ReadRecord {
					local: local.remove(&key),
					upstream: upstream.remove(&key),
					base: base.remove(&key),
				};
				let moved = match self.sync_record(table, &key, read).await? {
					Some(RecordMove::Pulled) => &mut report.pulled,
					Some(RecordMove::Pushed) => &mut report.pushed,
					Some(RecordMove::Merged) => &mut report.merged,
					None => continue,
				};
				moved.push((table.clone(), key));
			}
		}
		report.xok()
	}

	/// Sync every collection either copy holds a record of, both ways, a
	/// table named by no NSID staying on this device.
	///
	/// ## Errors
	/// Errors where either copy cannot list its tables, and as
	/// [`sync`](Self::sync) does.
	pub async fn sync_all(&self) -> Result<LayerSyncReport> {
		let tables = self
			.local
			.tables()
			.await?
			.into_iter()
			.chain(self.upstream.tables().await?)
			.filter(|table| Nsid::parse(table).is_ok())
			.collect::<BTreeSet<_>>();
		self.sync(&tables.into_iter().collect::<Vec<_>>()).await
	}

	/// Sync the record at `key` of `table`, `read` what the sync read of it,
	/// read again for as long as either side moves beneath it.
	async fn sync_record(
		&self,
		table: &str,
		key: &TableKey,
		read: ReadRecord,
	) -> Result<Option<RecordMove>> {
		let first = Mutex::new(Some(read));
		// a merge landed here before upstream refused it stays a merge
		let is_merged = AtomicBool::new(false);
		let moved = ConflictRetry::default()
			.run(|| async {
				let first = first.lock().unwrap().take();
				let read = match first {
					Some(read) => read,
					None => self.read_record(table, key).await?,
				};
				self.try_record(table, key, read, &is_merged).await
			})
			.await?;
		match is_merged.into_inner() {
			true => Some(RecordMove::Merged),
			false => moved,
		}
		.xok()
	}

	/// What each side holds of the record at `key` of `table`.
	async fn read_record(
		&self,
		table: &str,
		key: &TableKey,
	) -> Result<ReadRecord> {
		let base = self
			.local
			.get(Self::BASE, Self::base_key(table, key))
			.await?
			.map(|row| StoredRow::new(key.clone(), row.into_row()))
			.transpose()?;
		ReadRecord {
			local: self.local.get(table, key.clone()).await?,
			upstream: self.upstream.get(table, key.clone()).await?,
			base,
		}
		.xok()
	}

	/// Sync the record at `key` of `table` over `read`, refused where either
	/// side moved since.
	async fn try_record(
		&self,
		table: &str,
		key: &TableKey,
		read: ReadRecord,
		is_merged: &AtomicBool,
	) -> Result<Option<RecordMove>> {
		let (local, upstream, base) = (
			read.local.as_ref(),
			read.upstream.as_ref(),
			read.base.as_ref(),
		);
		if Self::cids(local) == Self::cids(upstream) {
			if Self::cids(local) != Self::cids(base) {
				self.write_base(table, key, local, base).await?;
			}
			return Ok(None);
		}
		if Self::cids(local) == Self::cids(base) {
			self.pull(table, key, &read, upstream).await?;
			return Ok(Some(RecordMove::Pulled));
		}
		if Self::cids(upstream) == Self::cids(base) {
			self.push(table, key, local, upstream, base).await?;
			return Ok(Some(RecordMove::Pushed));
		}
		let merged = self.merge(table, key, base, local, upstream)?;
		let merged = merged.as_ref();
		self.pull(table, key, &read, merged).await?;
		is_merged.store(true, Ordering::Relaxed);
		if Self::cids(merged) != Self::cids(upstream) {
			self.push(table, key, merged, upstream, upstream).await?;
		}
		Ok(Some(RecordMove::Merged))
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
		let prefix = format!("{table}/");
		let scan = Scan {
			start: Bound::Included(TableKey::from(prefix.as_str())),
			end: Bound::Excluded(TableKey::from(format!("{table}0").as_str())),
			..default()
		};
		Self::rows(&self.local, Self::BASE, scan)
			.await?
			.into_values()
			.map(|row| {
				let (key, _, fields) = row.into_parts();
				let key = TableKey::from(&key.as_str()[prefix.len()..]);
				(key.clone(), StoredRow::new(key, fields)?).xok()
			})
			.collect()
	}

	/// The cid of `row`, `None` where it is absent.
	fn cids(row: Option<&StoredRow>) -> Option<&Cid> { row.map(StoredRow::cid) }

	/// `local` and `upstream`, both changed since `base`, merged as the
	/// type's docs say, `None` where nothing is left of it.
	fn merge(
		&self,
		table: &str,
		key: &TableKey,
		base: Option<&StoredRow>,
		local: Option<&StoredRow>,
		upstream: Option<&StoredRow>,
	) -> Result<Option<StoredRow>> {
		if table == AuthorizationRecord::COLLECTION.as_str() {
			let read = |row: Option<&StoredRow>| {
				row.map(|row| {
					Self::decode(row)?.into_serde::<AuthorizationRecord>()
				})
				.transpose()
			};
			return AuthorizationRecord::merge(
				read(base)?.as_ref(),
				read(local)?.as_ref(),
				read(upstream)?.as_ref(),
			)?
			.map(|merged| Self::encode(table, key, Value::from_serde(&merged)?))
			.transpose();
		}
		let (Some(local), Some(upstream)) = (local, upstream) else {
			return local.or(upstream).cloned().xok();
		};
		if table == PatchRecord::COLLECTION.as_str() {
			let rkey = Rkey::parse(key.as_str())?;
			let patch =
				|row: &StoredRow| PatchRecord::read(&rkey, Self::decode(row)?);
			let merged = PatchRecord::merge(
				base.map(patch).transpose()?.as_ref(),
				&patch(local)?,
				&patch(upstream)?,
			);
			return Self::encode(table, key, Value::from_serde(&merged)?)
				.map(Some);
		}
		let base = base.map(Self::decode).transpose()?;
		let (local, upstream) = (Self::decode(local)?, Self::decode(upstream)?);
		let (Value::Map(ours), Value::Map(theirs)) = (&local, &upstream) else {
			bevybail!("a record of `{table}` is no map");
		};
		let mut merged = Value::Map(Map::merge_three_way(
			base.as_ref().and_then(|base| base.as_map().ok()),
			ours,
			theirs,
			true,
		));
		Self::sum_counters(
			table,
			self.counters.get(table).map_or(&[][..], Vec::as_slice),
			&mut merged,
			base.as_ref().unwrap_or(&Value::Null),
			&local,
			&upstream,
		)?;
		Self::encode(table, key, merged).map(Some)
	}

	/// The record `row` holds.
	fn decode(row: &StoredRow) -> Result<Value> {
		AtprotoValue::from_wire(row.row().clone().into_json_form())?
			.decode()
			.xok()
	}

	/// The row of `table` holding `record` at `key`.
	fn encode(table: &str, key: &TableKey, record: Value) -> Result<StoredRow> {
		let mut record = record;
		if let Value::Map(map) = &mut record {
			map.remove("$type");
		}
		AtprotoValue::try_from(record)?
			.into_record(&Nsid::parse(table)?)?
			.into_wire()
			.xmap(Row::from_value)?
			.xmap(|row| StoredRow::new(key.clone(), row))
	}

	/// Set each counter of `fields` in `merged` to what both sides moved it
	/// to since `base`, `local + upstream - base`, a counter absent from a
	/// record reading zero.
	fn sum_counters(
		table: &str,
		fields: &[SmolStr],
		merged: &mut Value,
		base: &Value,
		local: &Value,
		upstream: &Value,
	) -> Result {
		let count = |value: &Value, path: &FieldPath| -> Result<i64> {
			match value.get_path(path.as_slice()) {
				None | Some(Value::Null) => 0.xok(),
				Some(count) => count.as_i64(),
			}
		};
		for field in fields {
			let path = FieldPath::parse(field);
			let (moved_here, moved_there, synced) = (
				count(local, &path)?,
				count(upstream, &path)?,
				count(base, &path)?,
			);
			let sum = moved_here
				.checked_add(moved_there)
				.and_then(|sum| sum.checked_sub(synced))
				.ok_or_else(|| {
					bevyhow!("the counter `{field}` of `{table}` overflows")
				})?;
			merged.set_path(path.as_slice(), sum)?;
		}
		OK
	}

	/// Write `row` here at `key` over what this sync read here, removing what
	/// is there where it is `None`, with the row read upstream as what last
	/// synced, both or neither: refused where the user wrote it since.
	async fn pull(
		&self,
		table: &str,
		key: &TableKey,
		read: &ReadRecord,
		row: Option<&StoredRow>,
	) -> Result {
		self.local
			.apply(vec![
				Self::write(
					table,
					key.clone(),
					row,
					Self::unmoved(read.local.as_ref()),
				),
				Self::base_write(
					table,
					key,
					read.upstream.as_ref(),
					read.base.as_ref(),
				)?,
			])
			.await
	}

	/// Write `row` upstream at `key` over `read`, the row this sync read
	/// there, then keep it as what last synced over `base`: refused where
	/// upstream moved since.
	async fn push(
		&self,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
		base: Option<&StoredRow>,
	) -> Result {
		let precondition = Self::unmoved(read);
		match row {
			Some(row) => {
				self.upstream.put(table, row.clone(), precondition).await?
			}
			None => {
				self.upstream
					.remove(table, key.clone(), precondition)
					.await?
			}
		}
		self.write_base(table, key, row, base).await
	}

	/// Keep `synced` as what the record at `key` last synced as, over
	/// `base`: refused where another sync here, ie another tab's, moved it
	/// since.
	async fn write_base(
		&self,
		table: &str,
		key: &TableKey,
		synced: Option<&StoredRow>,
		base: Option<&StoredRow>,
	) -> Result {
		self.local
			.apply(vec![Self::base_write(table, key, synced, base)?])
			.await
	}

	/// The write of [`write_base`](Self::write_base).
	fn base_write(
		table: &str,
		key: &TableKey,
		synced: Option<&StoredRow>,
		base: Option<&StoredRow>,
	) -> Result<TableWrite> {
		Self::write(
			Self::BASE,
			Self::base_key(table, key),
			Self::base_row(table, key, synced)?.as_ref(),
			Self::unmoved(Self::base_row(table, key, base)?.as_ref()),
		)
		.xok()
	}

	/// The key [`BASE`](Self::BASE) keeps the record at `key` of `table` at.
	fn base_key(table: &str, key: &TableKey) -> TableKey {
		TableKey::from(format!("{table}/{key}").as_str())
	}

	/// `row` as [`BASE`](Self::BASE) keeps it.
	fn base_row(
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
	) -> Result<Option<StoredRow>> {
		row.map(|row| {
			StoredRow::new(Self::base_key(table, key), row.row().clone())
		})
		.transpose()
	}

	/// What a write over `read` requires: that nothing moved it since.
	fn unmoved(read: Option<&StoredRow>) -> Precondition {
		match read {
			Some(read) => Precondition::Matches(read.cid().clone()),
			None => Precondition::Absent,
		}
	}

	/// The write of `row` at `key` of `table`, its removal where `None`.
	fn write(
		table: &str,
		key: TableKey,
		row: Option<&StoredRow>,
		precondition: Precondition,
	) -> TableWrite {
		let table = TableSpec::new(table);
		match row {
			Some(row) => TableWrite::Put {
				table,
				row: row.clone(),
				precondition,
			},
			None => TableWrite::Remove {
				table,
				key,
				precondition,
			},
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;
	use beet_core::prelude::*;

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
				.with_counters(LIKES, ["count".into()])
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
		like(&phone, value!({ "count": 0 })).await;
		let tables = vec![SmolStr::from(LIKES)];
		let sync = |device: &TableStore, upstream: TableStore| {
			LayerSync::new(device.clone(), upstream)
				.with_counters(LIKES, ["count".into()])
		};
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();
		sync(&laptop, upstream.clone()).sync(&tables).await.unwrap();
		like(&phone, value!({ "count": 1 })).await;
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();

		// the laptop likes twice, and has read both before the phone's
		// second like lands upstream and a third of its own lands here
		like(&laptop, value!({ "count": 2 })).await;
		let running = sync(&laptop, upstream.clone());
		let key = TableKey::from(Rkey::SELF);
		let read = running.read_record(LIKES, &key).await.unwrap();
		like(&phone, value!({ "count": 2 })).await;
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();
		like(&laptop, value!({ "count": 3 })).await;
		running
			.sync_record(LIKES, &key, read)
			.await
			.unwrap()
			.xpect_eq(Some(RecordMove::Merged));
		sync(&phone, upstream.clone()).sync(&tables).await.unwrap();
		for device in [&laptop, &phone, &upstream] {
			likes(device).await.xpect_eq(value!({ "count": 5 }));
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
