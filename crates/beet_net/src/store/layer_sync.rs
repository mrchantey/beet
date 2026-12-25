//! [`LayerSync`]: a layer's records on this device synced with an upstream
//! copy of them.
use super::layer_races::LayerRaces;
use super::layer_races::ReplacedMark;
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
/// - one both changed merges field by field: a patch record
///   ([`PatchRecord::merge`]), the later write only where both changed one
///   field, and one of a declared collection
///   ([`with_collection`](Self::with_collection)), this device's where both
///   changed one field and each counter moved by both, so two devices'
///   offline increments both count ([`RecordOp::merge`]). Any other is
///   replaced whole by this device's;
/// - one side removed and the other changed keeps the change, since a
///   removal leaves no time to say which came later.
///
/// Each upstream write is conditional on the row the sync read, so a sync
/// racing another device's is refused ([`TableError::Conflict`]) rather than
/// lose a write, and the next sync merges it. A space at a host that ignores
/// `swapRecord` cannot refuse one arriving between the read and the write
/// ([`XrpcPds`]), so there the race is repaired: the sync reads the space's
/// log ([`TableProvider::write_log`]) after it writes, leaves a mark for each
/// version it replaced without reading, and a device still holding that
/// version merges it back at its next sync.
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
			collections: default(),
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
			.chain([Self::BASE.into()])
			.collect()
	}

	/// How often a sync begins again where a record moved under it, past
	/// which something writes faster than it reads.
	const ATTEMPTS: usize = 8;

	/// Sync every record of `tables` both ways, beginning again where one was
	/// changed on either side since it was read.
	///
	/// ## Errors
	/// Errors when a store cannot be read or written, a record does not read,
	/// or one never stands still ([`TableError::Conflict`]).
	pub async fn sync(&self, tables: &[SmolStr]) -> Result<LayerSyncReport> {
		let mut report = LayerSyncReport::default();
		let mut attempt = 1;
		loop {
			match self.sync_once(tables, &mut report).await {
				Err(err)
					if TableError::is_conflict(&err)
						&& attempt < Self::ATTEMPTS =>
				{
					attempt += 1;
				}
				synced => return synced.map(|_| report),
			}
		}
	}

	/// Sync every record of `tables` as each reads now, into `report`.
	async fn sync_once(
		&self,
		tables: &[SmolStr],
		report: &mut LayerSyncReport,
	) -> Result {
		let races = LayerRaces::new(&self.local, &self.upstream);
		let mut marks = Vec::new();
		if let Some(races) = &races {
			// what a sync that stopped short wrote
			races.settle(self).await?;
			marks = races.marks().await?;
		}
		let races = races.as_ref();
		for table in tables {
			let local = Self::rows(&self.local, table, Scan::default()).await?;
			let mut upstream =
				Self::rows(&self.upstream, table, Scan::default()).await?;
			let base = self.bases(table).await?;
			let mut repaired = BTreeSet::new();
			if let Some(races) = races {
				let marks = marks
					.extract_if(.., |(_, mark)| {
						mark.collection.as_str() == table.as_str()
					})
					.collect();
				repaired = self
					.repair(races, table, marks, &local, &base, &mut upstream)
					.await?;
			}
			let keys = local
				.keys()
				.chain(upstream.keys())
				.chain(base.keys())
				.cloned()
				.collect::<BTreeSet<_>>();
			for key in keys {
				if self.is_left(table, &key) {
					continue;
				}
				let (local, upstream, base) =
					(local.get(&key), upstream.get(&key), base.get(&key));
				let (synced, base, moved) = match Self::cids(local)
					== Self::cids(upstream)
				{
					true => (local.cloned(), base, None),
					false if Self::cids(local) == Self::cids(base) => {
						self.write_local(table, &key, upstream, local).await?;
						(upstream.cloned(), base, Some(&mut report.pulled))
					}
					false if Self::cids(upstream) == Self::cids(base) => {
						self.write_upstream(
							races, table, &key, local, upstream,
						)
						.await?;
						(local.cloned(), base, Some(&mut report.pushed))
					}
					false => {
						let merged = self.merge(
							table, &key, base, local, upstream, true,
						)?;
						// theirs is in it, so a sync stopping here merges
						// it no second time
						self.write_merged(
							races,
							table,
							&key,
							merged.as_ref(),
							[local, upstream, base],
						)
						.await?;
						if Self::cids(merged.as_ref()) != Self::cids(upstream) {
							self.write_upstream(
								races,
								table,
								&key,
								merged.as_ref(),
								upstream,
							)
							.await?;
						}
						(merged, upstream, Some(&mut report.merged))
					}
				};
				match repaired.contains(&key) {
					true => report.merged.push((table.clone(), key.clone())),
					false => {
						if let Some(moved) = moved {
							moved.push((table.clone(), key.clone()));
						}
					}
				}
				self.write_base(races, table, &key, synced.as_ref(), base)
					.await?;
			}
		}
		if let Some(races) = races {
			races.settle(self).await?;
			races.release().await?;
		}
		OK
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
			let there = upstream.get(key);
			let Some(merged) = self.merge(
				table,
				key,
				mark.base()?.as_ref(),
				Some(&held),
				there,
				false,
			)?
			else {
				continue;
			};
			if races.answer(&named, &merged, there).await? {
				upstream.insert(key.clone(), merged);
				repaired.insert(key.clone());
			}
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

	/// `local` and `upstream`, both changed since `base`, merged field by
	/// field: a patch record by [`PatchRecord::merge`], one of a collection
	/// this sync was given by [`RecordOp::merge`], the local value of a field
	/// both set where `is_local_later`. Any other is the later's whole, and a
	/// change is kept over a removal.
	fn merge(
		&self,
		table: &str,
		key: &TableKey,
		base: Option<&StoredRow>,
		local: Option<&StoredRow>,
		upstream: Option<&StoredRow>,
		is_local_later: bool,
	) -> Result<Option<StoredRow>> {
		let (Some(local), Some(upstream)) = (local, upstream) else {
			return local.or(upstream).cloned().xok();
		};
		let rkey = Rkey::parse(key.as_str())?;
		let value = |row: &StoredRow| {
			StoredRecord::from_row(
				rkey.clone(),
				row.row().clone().into_json_form(),
			)
			.map(|record| record.value)
		};
		let value = if table == PatchRecord::COLLECTION.as_str() {
			let patch =
				|row: &StoredRow| PatchRecord::read(&rkey, value(row)?);
			PatchRecord::merge(
				base.map(patch).transpose()?.as_ref(),
				&patch(local)?,
				&patch(upstream)?,
			)
			.xmap(|patch| Value::from_serde(&patch))?
		} else if let Some(decl) = self.collections.get(table) {
			RecordOp::merge(
				decl,
				base.map(value).transpose()?.as_ref(),
				&value(local)?,
				&value(upstream)?,
				is_local_later,
			)?
		} else {
			return match is_local_later {
				true => local,
				false => upstream,
			}
			.clone()
			.xsome()
			.xok();
		};
		StoredRecord {
			key: rkey.clone(),
			value,
			author: None,
		}
		.into_row(&Nsid::parse(table)?)?
		.xsome()
		.xok()
	}

	/// Write `row` here at `key` over `read`, removing what is there where it
	/// is `None`, refused where it was changed here since.
	async fn write_local(
		&self,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
	) -> Result {
		self.local
			.apply(vec![Self::write(table, key, row, read)])
			.await
	}

	/// Write `merged` here at `key` over `local`, with `upstream`, now part
	/// of it, as the record last synced over `base`, both or neither.
	async fn write_merged(
		&self,
		races: Option<&LayerRaces>,
		table: &str,
		key: &TableKey,
		merged: Option<&StoredRow>,
		[local, upstream, base]: [Option<&StoredRow>; 3],
	) -> Result {
		if let (Some(races), Some(base)) = (races, base) {
			races.hold(table, base).await?;
		}
		self.local
			.apply(vec![
				Self::write(table, key, merged, local),
				Self::base_write(table, key, upstream)?,
			])
			.await
	}

	/// The write leaving `row` at `key` of `table` over `read`.
	fn write(
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
	) -> TableWrite {
		let precondition = match read {
			Some(read) => Precondition::Matches(read.cid().clone()),
			None => Precondition::Absent,
		};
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

	/// The write keeping `synced` as the record at `key` last synced.
	fn base_write(
		table: &str,
		key: &TableKey,
		synced: Option<&StoredRow>,
	) -> Result<TableWrite> {
		let key = TableKey::from(format!("{table}/{key}").as_str());
		let table = SmolStr::from(Self::BASE);
		match synced {
			Some(row) => TableWrite::Put {
				table: table.into(),
				row: StoredRow::new(key, row.row().clone())?,
				precondition: Precondition::Any,
			},
			None => TableWrite::Remove {
				table: table.into(),
				key,
				precondition: Precondition::Any,
			},
		}
		.xok()
	}

	/// Write `row` upstream at `key` over `read`, the row this sync read
	/// there, refused where upstream moved since.
	async fn write_upstream(
		&self,
		races: Option<&LayerRaces>,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
		read: Option<&StoredRow>,
	) -> Result {
		if let Some(races) = races {
			races.note(table, key, row, read, true).await?;
		}
		match Self::write(table, key, row, read) {
			TableWrite::Put {
				row, precondition, ..
			} => self.upstream.put(table, row, precondition).await,
			TableWrite::Remove {
				key, precondition, ..
			} => self.upstream.remove(table, key, precondition).await,
		}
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
		let base = self
			.local
			.get(Self::BASE, format!("{table}/{key}"))
			.await?
			.map(|row| StoredRow::new(key.clone(), row.into_row()))
			.transpose()?;
		self.write_base(Some(races), table, key, wrote, base.as_ref())
			.await
	}

	/// Keep `synced` as the record at `key` last synced, over `base`, which is
	/// held a while where a race may have replaced it.
	async fn write_base(
		&self,
		races: Option<&LayerRaces>,
		table: &str,
		key: &TableKey,
		synced: Option<&StoredRow>,
		base: Option<&StoredRow>,
	) -> Result {
		if Self::cids(synced) == Self::cids(base) {
			return OK;
		}
		if let (Some(races), Some(base)) = (races, base) {
			races.hold(table, base).await?;
		}
		self.local
			.apply(vec![Self::base_write(table, key, synced)?])
			.await
	}
}

#[cfg(test)]
mod test {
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
		decl.grants
			.fields
			.insert("count".into(), FieldGrants {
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
					.scan_all("sync-written", default())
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
		likes(phone).await.xpect_eq(
			value!({ "count": 3, "note": "phone", "title": "" }),
		);
		racing.sync(laptop).await.merged.len().xpect_eq(1);
		racing.sync(phone).await.pulled.len().xpect_eq(1);
		racing.settled().await.xpect_eq(
			value!({ "count": 5, "note": "phone", "title": "beets" }),
		);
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
		let stopping = FaultyTableStore::over(phone.clone()).stop_after(1);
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
			.with_fault(TableOp::Put, TableFault::Conflict);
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
			let (is_written, is_checked) =
				(Arc::new(AtomicBool::default()), Arc::new(AtomicBool::default()));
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
				let next = value!({ "count": 3, "note": "", "title": "beets!" });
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
}
