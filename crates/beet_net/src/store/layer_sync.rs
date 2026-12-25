//! [`LayerSync`]: a layer's records on this device synced with an upstream
//! copy of them.
use crate::prelude::*;
use beet_core::prelude::*;
use core::ops::Bound;

/// A layer's records on this device synced with an upstream copy of them,
/// ie the user's space for a package kept in this device's [`UserTableStore`] with
/// the user's space on their PDS, record by record against the version both last
/// synced, which the local store keeps beside them ([`BASE`](Self::BASE)):
///
/// - a record only one side changed since takes that side's, a removal
///   being a change like any other;
/// - one both changed merges: a patch record field by field
///   ([`PatchRecord::merge`]), the later write only where both changed one
///   field, and every other record is replaced whole by this device's, since
///   atproto replaces a record whole and nothing finer is kept of it, but
///   for each counter ([`with_counters`](Self::with_counters)), which sums
///   both sides' moves since the base, so two devices' offline increments
///   both count;
/// - one side removed and the other changed keeps the change, since a
///   removal leaves no time to say which came later.
///
/// Each upstream write is conditional on the row the sync read, so a sync
/// racing another device's is refused ([`RecordConflict`]) rather than lose
/// a write, and the next sync merges it.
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
	/// Records of the tables synced that are no part of the layer, by table
	/// and key.
	left: BTreeSet<(SmolStr, TableKey)>,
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

impl LayerSyncReport {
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
			left: default(),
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
	/// Errors when a store cannot be read or written, a patch record does
	/// not read, or upstream moved since this sync read it
	/// ([`RecordConflict`]).
	pub async fn sync(&self, tables: &[SmolStr]) -> Result<LayerSyncReport> {
		let mut report = LayerSyncReport::default();
		for table in tables {
			let local = Self::rows(&self.local, table, Scan::default()).await?;
			let upstream =
				Self::rows(&self.upstream, table, Scan::default()).await?;
			let base = self.bases(table).await?;
			let keys = local
				.keys()
				.chain(upstream.keys())
				.chain(base.keys())
				.cloned()
				.collect::<BTreeSet<_>>();
			for key in keys {
				if self.left.contains(&(table.clone(), key.clone())) {
					continue;
				}
				let (local, upstream, base) =
					(local.get(&key), upstream.get(&key), base.get(&key));
				let synced = match Self::cids(local) == Self::cids(upstream) {
					true => local.cloned(),
					false if Self::cids(local) == Self::cids(base) => {
						self.write_local(table, &key, upstream).await?;
						report.pulled.push((table.clone(), key.clone()));
						upstream.cloned()
					}
					false if Self::cids(upstream) == Self::cids(base) => {
						self.write_upstream(table, &key, local, upstream)
							.await?;
						report.pushed.push((table.clone(), key.clone()));
						local.cloned()
					}
					false => {
						let merged =
							self.merge(table, &key, base, local, upstream)?;
						self.write_local(table, &key, merged.as_ref()).await?;
						self.write_upstream(
							table,
							&key,
							merged.as_ref(),
							upstream,
						)
						.await?;
						report.merged.push((table.clone(), key.clone()));
						merged
					}
				};
				self.write_base(table, &key, synced.as_ref(), base).await?;
			}
		}
		report.xok()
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

	/// `local` and `upstream`, both changed since `base`, merged: a patch
	/// record field by field, any other record this device's whole but for
	/// its counters, each summing both sides' moves, a change kept over a
	/// removal.
	fn merge(
		&self,
		table: &str,
		key: &TableKey,
		base: Option<&StoredRow>,
		local: Option<&StoredRow>,
		upstream: Option<&StoredRow>,
	) -> Result<Option<StoredRow>> {
		let (Some(local), Some(upstream)) = (local, upstream) else {
			return local.or(upstream).cloned().xok();
		};
		if table != PatchRecord::COLLECTION.as_str() {
			return Self::sum_counters(
				table,
				self.counters.get(table).map_or(&[][..], Vec::as_slice),
				base,
				local,
				upstream,
			)
			.map(Some);
		}
		let rkey = Rkey::parse(key.as_str())?;
		let patch = |row: &StoredRow| {
			AtprotoValue::from_wire(row.row().clone().into_json_form())?
				.decode()
				.xmap(|value| PatchRecord::read(&rkey, value))
		};
		let merged = PatchRecord::merge(
			base.map(patch).transpose()?.as_ref(),
			&patch(local)?,
			&patch(upstream)?,
		);
		AtprotoValue::try_from(Value::from_serde(&merged)?)?
			.into_record(&PatchRecord::COLLECTION)?
			.into_wire()
			.xmap(Row::from_value)?
			.xmap(|row| StoredRow::new(key.clone(), row))?
			.xsome()
			.xok()
	}

	/// `local` with each counter of `fields` moved by both sides since
	/// `base`, `local + upstream - base`, a counter absent from a row
	/// reading zero.
	fn sum_counters(
		table: &str,
		fields: &[SmolStr],
		base: Option<&StoredRow>,
		local: &StoredRow,
		upstream: &StoredRow,
	) -> Result<StoredRow> {
		if fields.is_empty() {
			return local.clone().xok();
		}
		let decode = |row: &StoredRow| -> Result<Value> {
			AtprotoValue::from_wire(row.row().clone().into_json_form())?
				.decode()
				.xok()
		};
		let count = |value: &Value, path: &FieldPath| -> Result<i64> {
			match value.get_path(path.as_slice()) {
				None | Some(Value::Null) => 0.xok(),
				Some(count) => count.as_i64(),
			}
		};
		let base = base.map(decode).transpose()?.unwrap_or(Value::Null);
		let upstream = decode(upstream)?;
		let mut merged = decode(local)?;
		for field in fields {
			let path = FieldPath::parse(field);
			let (moved_here, moved_there, synced) = (
				count(&merged, &path)?,
				count(&upstream, &path)?,
				count(&base, &path)?,
			);
			let sum = moved_here
				.checked_add(moved_there)
				.and_then(|sum| sum.checked_sub(synced))
				.ok_or_else(|| {
					bevyhow!("the counter `{field}` of `{table}` overflows")
				})?;
			merged.set_path(path.as_slice(), sum)?;
		}
		if let Value::Map(map) = &mut merged {
			map.remove("$type");
		}
		AtprotoValue::try_from(merged)?
			.into_record(&Nsid::parse(table)?)?
			.into_wire()
			.xmap(Row::from_value)?
			.xmap(|row| StoredRow::new(local.key().clone(), row))
	}

	/// Write `row` here at `key`, removing what is there where it is `None`.
	async fn write_local(
		&self,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
	) -> Result {
		match row {
			Some(row) => {
				self.local.put(table, row.clone(), Precondition::Any).await
			}
			None => {
				self.local
					.remove(table, key.clone(), Precondition::Any)
					.await
			}
		}
	}

	/// Write `row` upstream at `key` over `read`, the row this sync read
	/// there, refused where upstream moved since.
	async fn write_upstream(
		&self,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
	) -> Result {
		let precondition = match read {
			Some(read) => Precondition::Matches(read.cid().clone()),
			None => Precondition::Absent,
		};
		match row {
			Some(row) => {
				self.upstream.put(table, row.clone(), precondition).await
			}
			None => {
				self.upstream.remove(table, key.clone(), precondition).await
			}
		}
	}

	/// Keep `synced` as the record at `key` last synced, over `base`.
	async fn write_base(
		&self,
		table: &str,
		key: &TableKey,
		synced: Option<&StoredRow>,
		base: Option<&StoredRow>,
	) -> Result {
		if Self::cids(synced) == Self::cids(base) {
			return OK;
		}
		let base_key = TableKey::from(format!("{table}/{key}").as_str());
		match synced {
			Some(row) => {
				self.local
					.put(
						Self::BASE,
						StoredRow::new(base_key, row.row().clone())?,
						Precondition::Any,
					)
					.await
			}
			None => {
				self.local
					.remove(Self::BASE, base_key, Precondition::Any)
					.await
			}
		}
	}
}

#[cfg(test)]
mod test {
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
}
