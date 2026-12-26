//! [`PaintReplica`]: the user's rows a page shows before any runtime boots,
//! and [`PaintedTableStore`], which keeps it as they are written.
use super::layer_races::ReplacedMark;
use super::layer_races::WriteReceipt;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::reflect::TypeRegistry;

/// A browser's copy of the user's rows its pages can show with no world: one
/// `localStorage` item a row, read by a page's head before anything paints.
/// Only what [`PaintClaims`] claims is copied, the store staying where each is
/// kept, so a lost copy costs one late paint and no data.
pub struct PaintReplica;

impl PaintReplica {
	/// What every item's key starts with.
	pub const PREFIX: &'static str = "beet:replica:";

	/// What the key of the item naming the partition of a database its user's
	/// records are in starts with, the database's name after it. There while
	/// an account is signed in, a visitor's records being in none.
	pub const PARTITION: &'static str = "beet:partition:";

	/// The longest row copied, `localStorage` being read whole and before the
	/// page paints. A longer one shows once the store itself is read.
	pub const MAX_BYTES: usize = 4096;

	/// The place of the row at `key` in `table` of `database`, naming it here
	/// and in a [`RecordsMark`].
	pub fn place(database: &str, table: &str, key: &TableKey) -> SmolStr {
		format!("{database}/{table}/{key}").into()
	}

	/// Whether a script holds `value` whole: it has one number, exact to 53
	/// bits and finite, and no bytes.
	pub fn is_portable(value: &Value) -> bool {
		const MAX_SAFE: u64 = (1 << 53) - 1;
		match value {
			Value::Int(value) => value.unsigned_abs() <= MAX_SAFE,
			Value::Uint(value) => *value <= MAX_SAFE,
			Value::Float(value) => value.is_finite(),
			Value::Bytes(_) => false,
			Value::List(items) => items.iter().all(Self::is_portable),
			Value::Map(map) => {
				map.iter().all(|(_, value)| Self::is_portable(value))
			}
			_ => true,
		}
	}

	/// The item holding the row at `place`.
	pub fn item(place: &str) -> String { format!("{}{place}", Self::PREFIX) }

	/// This origin's `localStorage`, `None` where there is none or the browser
	/// refuses it.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	fn storage() -> Option<web_sys::Storage> {
		web_sys::window()?.local_storage().ok().flatten()
	}

	/// Name `partition` as where `database` keeps its user's records, telling
	/// every page of the origin where it was another.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	fn open(database: &str, partition: Option<&PartitionId>) {
		let Some(storage) = Self::storage() else {
			return;
		};
		let item = format!("{}{database}", Self::PARTITION);
		let partition = partition.map(PartitionId::as_str);
		if storage.get_item(&item).ok().flatten().as_deref() == partition {
			return;
		}
		match partition {
			Some(partition) => storage.set_item(&item, partition).ok(),
			None => storage.remove_item(&item).ok(),
		};
		RecordsChannel::announce();
	}

	/// Keep `row` at `place`, or nothing for `None`. An item that cannot be
	/// written is removed, a missing one being read again where a stale one
	/// would be shown.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	fn write(place: &str, row: Option<&str>) {
		let Some(storage) = Self::storage() else {
			return;
		};
		let item = Self::item(place);
		let is_kept =
			row.is_some_and(|row| storage.set_item(&item, row).is_ok());
		if !is_kept {
			storage.remove_item(&item).ok();
		}
	}

	/// The places held whose place starts with `prefix`.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	fn places(prefix: &str) -> Vec<SmolStr> {
		let Some(storage) = Self::storage() else {
			return default();
		};
		(0..storage.length().unwrap_or_default())
			.filter_map(|i| storage.key(i).ok().flatten())
			.filter_map(|item| {
				item.strip_prefix(Self::PREFIX)
					.filter(|place| place.starts_with(prefix))
					.map(SmolStr::from)
			})
			.collect()
	}
}

/// The user's rows a page cannot show with no world, listed by their place in
/// [`StoreReplica::MARK_DB`] so the origin's service worker, which boots a
/// runtime for whoever holds one, reads a single key to know: it is there
/// while any row is, and gone with the last. Each change is announced on the
/// `BroadcastChannel` of the same name, `written` or `reset`, as a
/// [`StoreReplica`]'s own mark is.
pub struct RecordsMark;

impl RecordsMark {
	/// The mark's key, and its channel's name.
	pub const NAME: &'static str = "beet-replica:beet:records";

	/// Make `edit` to the places listed, one runtime of the origin at a time.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	async fn update(edit: impl FnOnce(&mut BTreeSet<SmolStr>)) -> Result {
		let _lock = match WebLock::is_supported() {
			true => Some(WebLock::acquire(Self::NAME).await?),
			false => None,
		};
		let before = Self::read().await?;
		let mut places = before.clone();
		edit(&mut places);
		if places == before {
			return OK;
		}
		let body = (!places.is_empty())
			.then(|| json_ext::to_string(&places))
			.transpose()?;
		IndexedDbStore::write(
			StoreReplica::MARK_DB,
			Self::NAME,
			body.as_deref().map(str::as_bytes),
		)
		.await?;
		WebChannel::announce(Self::NAME, match body {
			Some(_) => WebChannel::WRITTEN,
			None => WebChannel::RESET,
		});
		OK
	}

	/// The places listed.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	pub async fn read() -> Result<BTreeSet<SmolStr>> {
		match IndexedDbStore::read(StoreReplica::MARK_DB, Self::NAME).await? {
			Some(body) => json_ext::from_slice(&body),
			None => BTreeSet::default().xok(),
		}
	}
}

/// Which of the user's rows the page a runtime is on shows with no world, each
/// other row one its [`RecordsMark`] lists.
///
/// A component's fields are claimed by its type ([`PaintFields`]), an inline
/// record by the page, whose own table lists it where nothing but texts and
/// attributes follow it. Anything else is never claimed: a patch adding,
/// moving or removing, a named record, a record the page does not hold.
#[derive(Debug, Default, Clone, Resource)]
pub struct PaintClaims {
	/// The claimed fields of each component by its def id.
	components: HashMap<DefId, &'static [&'static str]>,
	/// The targets of the inline records the page shows.
	records: HashSet<SmolStr>,
}

/// Where one of the user's rows is copied to: at most one of the two.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RowCopy {
	/// Its text in the [`PaintReplica`].
	pub replica: Option<String>,
	/// Whether the [`RecordsMark`] lists it.
	pub is_marked: bool,
}

impl PaintClaims {
	/// These claims and the inline record at the scoped address `target`, one
	/// the page shows by texts and attributes alone.
	pub fn with_record(mut self, target: impl Into<SmolStr>) -> Self {
		self.records.insert(target.into());
		self
	}

	/// Whether the inline record at the scoped address `target` is claimed.
	pub fn claims_record(&self, target: &str) -> bool {
		self.records.contains(target)
	}

	/// These claims and those of every type of `registry`.
	pub fn with_registry(
		mut self,
		registry: &TypeRegistry,
		def_ids: &DefIds,
	) -> Result<Self> {
		for registration in registry.iter() {
			if let Some(painted) = registration.data::<ReflectPaintFields>() {
				self.components.insert(
					def_ids.of(registry, registration.type_id())?,
					painted.painted(),
				);
			}
		}
		self.xok()
	}

	/// Where the row at `key` in `table` is copied to, `None` for no row
	/// there. A row beet keeps for its own bookkeeping is copied nowhere, no
	/// page showing one.
	pub fn copy_of(
		&self,
		table: &str,
		key: &TableKey,
		row: Option<&StoredRow>,
	) -> RowCopy {
		let Some(row) = row.filter(|_| !Self::is_bookkeeping(table)) else {
			return default();
		};
		match self.claims(table, key, row.row()).unwrap_or(false) {
			true => RowCopy {
				replica: row
					.row()
					.to_json_string()
					.xsome()
					.filter(|text| text.len() <= PaintReplica::MAX_BYTES),
				is_marked: false,
			},
			false => RowCopy {
				replica: None,
				is_marked: true,
			},
		}
	}

	/// Whether `table` is one beet keeps about the records rather than one of
	/// them, as every table named by no NSID is.
	fn is_bookkeeping(table: &str) -> bool {
		Nsid::parse(table).is_err()
			|| [
				UpstreamRecord::COLLECTION,
				SeededMark::COLLECTION,
				AuthorizationRecord::COLLECTION,
			]
			.iter()
			.any(|collection| collection.as_str() == table)
			|| [ReplacedMark::table_name(), WriteReceipt::table_name()]
				.iter()
				.any(|name| name == table)
	}

	/// Whether the page shows everything `row` sets.
	fn claims(&self, table: &str, key: &TableKey, row: &Row) -> Result<bool> {
		let value =
			AtprotoValue::from_wire(row.clone().into_json_form())?.decode();
		if !PaintReplica::is_portable(&value) {
			return Ok(false);
		}
		if table != PatchRecord::COLLECTION.as_str() {
			// my home's record of a component's fields
			return self
				.components
				.iter()
				.find(|(def, _)| {
					key.as_str() == Rkey::SELF.as_str()
						&& def.collection().as_str() == table
				})
				.is_some_and(|(_, painted)| Self::within(&value, painted))
				.xok();
		}
		let patch = PatchRecord::read(&Rkey::parse(key.as_str())?, value)?;
		let PatchOp::Set(set) = patch.op() else {
			return Ok(false);
		};
		match patch.target().component() {
			Some(AddressComponent::Def(def)) => {
				self.components
					.get(def)
					.is_some_and(|painted| Self::within(set, painted))
					|| self
						.records
						.contains(patch.target().to_string().as_str())
			}
			_ => false,
		}
		.xok()
	}

	/// Whether every field `value` sets is one of `painted`.
	fn within(value: &Value, painted: &[&str]) -> bool {
		value.as_map().is_ok_and(|map| {
			map.keys()
				.filter(|field| field.as_str() != "$type")
				.all(|field| painted.contains(&field.as_str()))
		})
	}
}

/// A browser's tables of its user's, their package's space or their home, each
/// write that lands bringing the [`PaintReplica`] and the [`RecordsMark`] up to
/// date and then told to every runtime of the origin ([`RecordsChannel`]).
/// Wrapped around a declaration's store as it lands, so nothing that writes
/// those tables can forget to.
#[derive(Clone)]
pub struct PaintedTableStore {
	/// The tables themselves.
	inner: TableStore,
	/// What the page claims.
	claims: Arc<PaintClaims>,
	/// The partition of the declared tables these are, ie a signed-in
	/// account's.
	partition: Option<PartitionId>,
}

/// On an entity holding a [`PaintedTableStore`]: the
/// [identity](TableStore::identity) of the store landed there, so one landing
/// in its place is told from it.
#[cfg(all(target_arch = "wasm32", feature = "std"))]
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub(crate) struct PaintedTables(usize);

impl PaintedTableStore {
	/// `inner`, copied by `claims`, or by none where it is no
	/// [database of the browser](StoreBackend::browser_database), ie a space:
	/// no page reads one of those with no runtime, so its every row is
	/// marked for a runtime to show.
	pub fn new(inner: TableStore, claims: PaintClaims) -> Self {
		let claims = match inner.provider().browser_database() {
			Some(_) => claims,
			None => default(),
		};
		Self {
			inner,
			claims: Arc::new(claims),
			partition: None,
		}
	}

	/// Whether `store`, designated a user's in `world`, is yet to be landed as
	/// one of these, which lands it again. Never in a world holding no
	/// [`PaintClaims`], which lands none.
	pub fn is_due(world: &World, store: &TableStore) -> bool {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				// a worker writes none of them, and has no page's storage to
				// tell what one copied
				web_sys::window().is_some()
					&& world.contains_resource::<PaintClaims>()
					&& store.provider().painted().is_none()
			} else {
				let _ = (world, store);
				false
			}
		}
	}

	/// Land the tables on `entity` as these, or where they are already, name
	/// them as the ones the origin's pages show and bring their copies up to
	/// date.
	///
	/// A database of the browser's is [reconciled](Self::reconcile) as it
	/// lands. Any other has its rows judged as they are written, since it may
	/// be far away, and an account's space lists no tables to go through.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	fn land(mut entity: EntityWorldMut, claims: PaintClaims) {
		let Some(store) = entity.get::<TableStore>().cloned() else {
			return;
		};
		if Self::is_due(entity.world(), &store) {
			entity.insert(TableStore::new(Self::new(store, claims)));
			return;
		}
		let landed = PaintedTables(store.identity());
		let Some(painted) = store.provider().painted() else {
			return;
		};
		if entity.get::<PaintedTables>() == Some(&landed) {
			return;
		}
		entity.insert(landed);
		let Some(database) = painted.browser_database() else {
			return;
		};
		if entity.contains::<UserTableStore>() {
			PaintReplica::open(&database, painted.partition.as_ref());
		}
		entity
			.run_async(async move |_| -> Result { painted.reconcile().await });
	}

	/// The name its rows' places start with: the browser's database keeping
	/// them, `<database>@<partition>` in one, or where they are kept otherwise.
	fn database(&self) -> SmolStr {
		match (self.browser_database(), &self.partition) {
			(Some(database), Some(partition)) => {
				format!("{database}@{partition}").into()
			}
			(Some(database), None) => database,
			(None, _) => self.inner.describe().into(),
		}
	}

	/// Every row of these tables copied where it belongs as the page is
	/// reached: one the page claims is shown by the next from the replica
	/// where a mark listed it, one nobody has judged is listed, and a copy of
	/// a row no longer there goes. A row another page judged stays as it did.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "std")),
		allow(dead_code)
	)]
	async fn reconcile(&self) -> Result {
		let mut copies = Vec::new();
		let database = self.database();
		for table in self.inner.tables().await? {
			for row in
				self.inner.scan_all(table.as_str(), Scan::default()).await?
			{
				copies.push((
					PaintReplica::place(&database, &table, row.key()),
					self.claims.copy_of(&table, row.key(), Some(&row)),
				));
			}
		}
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		send_wrapper::SendWrapper::new(async {
			let prefix = format!("{database}/");
			let held = PaintReplica::places(&prefix)
				.into_iter()
				.collect::<HashSet<_>>();
			let places = copies
				.iter()
				.map(|(place, _)| place.clone())
				.collect::<HashSet<_>>();
			for gone in held.difference(&places) {
				PaintReplica::write(gone, None);
			}
			for (place, copy) in &copies {
				if let Some(text) = &copy.replica {
					PaintReplica::write(place, Some(text));
				}
			}
			RecordsMark::update(|marked| {
				marked.retain(|place| {
					!place.starts_with(&prefix) || places.contains(place)
				});
				for (place, copy) in copies {
					match copy.is_marked {
						true if !held.contains(&place) => {
							marked.insert(place);
						}
						true => {}
						false => {
							marked.remove(&place);
						}
					}
				}
			})
			.await
		})
		.await?;
		#[cfg(not(all(target_arch = "wasm32", feature = "std")))]
		let _ = copies;
		OK
	}

	/// Copy each of `writes`, now landed, a row or its removal by its place,
	/// then tell every runtime of the origin. Failing to copy fails no write:
	/// what is shown late is still kept.
	async fn written(
		&self,
		writes: Vec<(SmolStr, TableKey, Option<StoredRow>)>,
	) {
		// no page shows them, so there is nothing to copy or tell
		if writes
			.iter()
			.all(|(table, ..)| PaintClaims::is_bookkeeping(table))
		{
			return;
		}
		let database = self.database();
		let copies = writes
			.into_iter()
			.map(|(table, key, row)| {
				(
					PaintReplica::place(&database, &table, &key),
					self.claims.copy_of(&table, &key, row.as_ref()),
				)
			})
			.collect::<Vec<_>>();
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		send_wrapper::SendWrapper::new(async {
			for (place, copy) in &copies {
				PaintReplica::write(place, copy.replica.as_deref());
			}
			let marked = RecordsMark::update(|marked| {
				for (place, copy) in copies {
					match copy.is_marked {
						true => marked.insert(place),
						false => marked.remove(&place),
					};
				}
			})
			.await;
			if let Err(err) = marked {
				warn!("the user's records could not be marked: {err}");
			}
		})
		.await;
		#[cfg(not(all(target_arch = "wasm32", feature = "std")))]
		let _ = copies;
		RecordsChannel::announce();
	}
}

/// Land the tables of an entity designated its user's or their home as a
/// [`PaintedTableStore`], whichever of the two lands last. Installed in a
/// browser alone, where a page outlives its runtime and another tab may show
/// what this one writes.
#[cfg(all(target_arch = "wasm32", feature = "std"))]
pub(crate) fn paint_user_tables<T: Component>(
	ev: On<Insert<T>>,
	mut commands: Commands,
	stores: Query<
		(),
		(
			With<TableStore>,
			Or<(With<UserTableStore>, With<HomeTableStore>)>,
		),
	>,
	claims: Res<PaintClaims>,
	registry: Res<AppTypeRegistry>,
	def_ids: Res<DefIds>,
) -> Result {
	if !stores.contains(ev.entity) {
		return OK;
	}
	let claims = claims.clone().with_registry(&registry.read(), &def_ids)?;
	commands
		.entity(ev.entity)
		.queue_silenced(move |entity: EntityWorldMut| {
			PaintedTableStore::land(entity, claims)
		});
	OK
}

impl StoreBackend for PaintedTableStore {
	fn id(&self) -> &'static str { self.inner.provider().id() }
	fn describe(&self) -> String { self.inner.describe() }
	fn region(&self) -> Option<String> { self.inner.provider().region() }
	fn browser_database(&self) -> Option<SmolStr> {
		self.inner.provider().browser_database()
	}
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.inner.provider().store_exists()
	}
	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.inner.provider().store_create()
	}
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.inner.store_remove().await?;
			this.reconcile().await?;
			RecordsChannel::announce();
			OK
		})
	}
}

impl TableProvider for PaintedTableStore {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		Self {
			inner: self.inner.partition(id)?,
			claims: self.claims.clone(),
			partition: Some(match &self.partition {
				Some(parent) => parent.join(id),
				None => id.clone(),
			}),
		}
		.xmap(|painted| Box::new(painted) as Box<dyn TableProvider>)
		.xok()
	}

	fn painted(&self) -> Option<PaintedTableStore> { Some(self.clone()) }

	fn supports(&self, capability: Capability) -> bool {
		self.inner.supports(capability)
	}

	fn holds_blob(&self, event: &BlobEvent) -> bool {
		self.inner.holds_blob(event)
	}

	fn is_records_only(&self) -> bool { self.inner.is_records_only() }

	fn write_log(&self) -> Option<Box<dyn TableWriteLog>> {
		self.inner.write_log()
	}

	fn kept(&self) -> SendBoxedFuture<Result> { self.inner.provider().kept() }

	fn compact(&self) -> SendBoxedFuture<Result> {
		self.inner.provider().compact()
	}

	fn take(&self) -> SendBoxedFuture<Result> { self.inner.provider().take() }

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		self.inner.provider().get_row(table, key)
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let table = table.clone();
		Box::pin(async move {
			this.inner
				.provider()
				.put_row(&table, row.clone(), precondition)
				.await?;
			this.written(vec![(table.name, row.key().clone(), Some(row))])
				.await;
			OK
		})
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let (table, key) = (table.clone(), key.clone());
		Box::pin(async move {
			this.inner
				.provider()
				.remove_row(&table, &key, precondition)
				.await?;
			this.written(vec![(table.name, key, None)]).await;
			OK
		})
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		self.inner.provider().tables()
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		self.inner.provider().scan_rows(table, scan)
	}

	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			if writes.is_empty() {
				return OK;
			}
			let written = writes
				.iter()
				.map(|write| {
					let row = match write {
						TableWrite::Put { row, .. } => Some(row.clone()),
						TableWrite::Remove { .. } => None,
					};
					(write.table().name.clone(), write.key().clone(), row)
				})
				.collect();
			this.inner.provider().apply(writes).await?;
			this.written(written).await;
			OK
		})
	}

	fn expire_rows(
		&self,
		table: &TableSpec,
		keys: Vec<TableKey>,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let table = table.clone();
		Box::pin(async move {
			this.inner
				.provider()
				.expire_rows(&table, keys.clone())
				.await?;
			let written = keys
				.into_iter()
				.map(|key| (table.name.clone(), key, None))
				.collect();
			this.written(written).await;
			OK
		})
	}

	fn call(&self, request: Request) -> SendBoxedFuture<Result<Response>> {
		self.inner.provider().call(request)
	}

	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		self.inner.provider().scan_index(table, index, scan)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The theme claims its scheme, and the page the counter it shows.
	fn claims() -> PaintClaims {
		PaintClaims {
			components: [(
				DefId::parse("org.beet.beetmania#theme").unwrap(),
				&["scheme"][..],
			)]
			.into_iter()
			.collect(),
			..default()
		}
		.with_record(COUNTER)
	}

	const COUNTER: &str = "routes/index.md#0/org.beet.core#value";
	const THEME: &str = "main.bsx#0/org.beet.beetmania#theme";

	/// Where the patch making `op` at `target` is copied to.
	fn copy_of(target: &str, op: PatchOp) -> RowCopy {
		let patch = PatchRecord::parse(target, op).unwrap();
		let key = TableKey::from(patch.rkey().as_str());
		let row = patch
			.to_record_value()
			.unwrap()
			.into_wire()
			.xmap(Row::from_value)
			.unwrap();
		claims().copy_of(
			PatchRecord::COLLECTION.as_str(),
			&key,
			Some(&StoredRow::new(key.clone(), row).unwrap()),
		)
	}

	/// REGRESSION: a browser's tables over a user's space passed for ones that
	/// keep more than records, so what each device notes beside them was sent
	/// to the space, which refused it and the user's edit with it.
	#[cfg(feature = "dag_cbor")]
	#[beet_core::test]
	async fn a_space_beneath_keeps_an_edit() {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let tables = TableStore::new(PaintedTableStore::new(
			TableStore::new(PdsTableStore::new(space.clone())),
			claims(),
		));
		tables.write_log().is_some().xpect_true();
		Records::user(tables)
			.change_from(
				&RecordId::inline(
					DocPath::parse("routes/index.md").unwrap(),
					vec![EntityKey::ROOT],
				),
				None,
				value!({ "count": 3 }).xsome(),
			)
			.await
			.unwrap();
		space
			.list_records(&PatchRecord::COLLECTION)
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// A layer over tables that copy is one, a signed-in user's home told of
	/// each write to sync it, or it would be landed as another over them.
	#[beet_core::test]
	fn a_layer_over_them_copies() {
		let tables = TableStore::new(PaintedTableStore::new(
			TableStore::new(InMemoryTableStore::new()),
			claims(),
		));
		TableWrites::of(tables)
			.0
			.provider()
			.painted()
			.is_some()
			.xpect_true();
	}

	/// REGRESSION: tables landing where others were dropped were often taken
	/// for the ones before, known by an address given again, so a tab whose
	/// user became another account never brought their copies up to date.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	#[beet_core::test]
	fn tables_landing_in_anothers_place_are_told_apart() {
		let mut world = World::new();
		let entity = world.spawn_empty().id();
		let landed = (0..64)
			.map(|_| {
				let mut entity = world.entity_mut(entity);
				entity.remove::<TableStore>();
				entity.insert(TableStore::new(PaintedTableStore::new(
					TableStore::new(InMemoryTableStore::new()),
					claims(),
				)));
				PaintedTableStore::land(entity, claims());
				world.query_once::<&PaintedTables>()[0].0
			})
			.collect::<HashSet<_>>();
		landed.len().xpect_eq(64);
	}

	/// A row is copied or marked and never both, by whether the page shows
	/// all it sets.
	#[beet_core::test]
	fn copies_what_a_page_shows() {
		for (target, set) in [
			(COUNTER, value!({ "count": 3 })),
			(THEME, value!({ "scheme": "dark" })),
		] {
			let copy = copy_of(target, PatchOp::Set(set));
			copy.is_marked.xpect_false();
			copy.replica.unwrap().xpect_contains(target);
		}
	}

	#[beet_core::test]
	fn marks_what_only_a_runtime_shows() {
		let marked = RowCopy {
			replica: None,
			is_marked: true,
		};
		for (target, op) in [
			(THEME, PatchOp::Set(value!({ "scheme": "dark", "hue": 3 }))),
			(THEME, PatchOp::Remove),
			// a number a script would lose digits of
			(COUNTER, PatchOp::Set(value!({ "count": (i64::MAX) }))),
			// a record another page shows
			(
				"routes/other.md#0/org.beet.core#value",
				PatchOp::Set(value!({ "count": 3 })),
			),
		] {
			copy_of(target, op).xpect_eq(marked.clone());
		}
		// a named record
		let row = Row::from_value(value!({
			"$type": "org.beet.beetmania.settings",
			"motto": "beets"
		}))
		.unwrap();
		let row = StoredRow::new(Rkey::SELF, row).unwrap();
		claims()
			.copy_of("org.beet.beetmania.settings", row.key(), Some(&row))
			.xpect_eq(marked);
	}

	/// My home's record of a claimed field is copied, the rows kept about
	/// records nowhere, nor a row that is gone, and one too long to be read
	/// before a paint is left for the store to show.
	#[beet_core::test]
	fn leaves_the_rest_uncopied() {
		let home = Row::from_value(value!({
			"$type": "org.beet.beetmania.theme",
			"scheme": "dark"
		}))
		.unwrap();
		let home = StoredRow::new(Rkey::SELF, home).unwrap();
		claims()
			.copy_of("org.beet.beetmania.theme", home.key(), Some(&home))
			.replica
			.is_some()
			.xpect_true();
		for (table, row) in [
			(LayerSync::BASE, Some(&home)),
			("home-offer-answered", Some(&home)),
			(UpstreamRecord::COLLECTION.as_str(), Some(&home)),
			("org.beet.beetmania.theme", None),
		] {
			claims()
				.copy_of(table, home.key(), row)
				.xpect_eq(RowCopy::default());
		}
		copy_of(
			COUNTER,
			PatchOp::Set(
				value!({ "note": ("beet ".repeat(PaintReplica::MAX_BYTES)) }),
			),
		)
		.xpect_eq(RowCopy::default());
	}

	/// A store no page reads with no runtime copies nothing and marks it all,
	/// a row its page claims included.
	///
	/// REGRESSION: a space's claimed row was copied where nothing reads it and
	/// left unmarked, so its user came back to a page without it.
	#[beet_core::test]
	fn marks_all_of_a_store_no_page_reads() {
		let home = Row::from_value(value!({
			"$type": "org.beet.beetmania.theme",
			"scheme": "dark"
		}))
		.unwrap();
		let home = StoredRow::new(Rkey::SELF, home).unwrap();
		PaintedTableStore::new(
			TableStore::new(InMemoryTableStore::new()),
			claims(),
		)
		.claims
		.copy_of("org.beet.beetmania.theme", home.key(), Some(&home))
		.xpect_eq(RowCopy {
			replica: None,
			is_marked: true,
		});
	}
}

/// The copies in a real browser, which alone has the places they are kept.
#[cfg(all(test, target_arch = "wasm32", feature = "std"))]
mod browser_test {
	use super::*;

	const COUNTER: &str = "routes/index.md#0/org.beet.core#value";
	const OTHER: &str = "routes/other.md#0/org.beet.core#value";
	const PATCHES: Nsid = PatchRecord::COLLECTION;

	/// The patch counting `count` at `target`.
	fn patch(target: &str, count: i64) -> StoredRow {
		let patch = PatchRecord::parse(
			target,
			PatchOp::Set(value!({ "count": count })),
		)
		.unwrap();
		let row = patch
			.to_record_value()
			.unwrap()
			.into_wire()
			.xmap(Row::from_value)
			.unwrap();
		StoredRow::new(patch.rkey(), row).unwrap()
	}

	/// The tables of the database `name`, on a page showing `records`.
	fn painted(name: &str, records: &[&str]) -> PaintedTableStore {
		PaintedTableStore::new(
			JsonTableStore::over(BlobStore::new(IndexedDbStore::new(name)))
				.unwrap(),
			records
				.iter()
				.fold(PaintClaims::default(), |claims, record| {
					claims.with_record(*record)
				}),
		)
	}

	/// The rows of `name` the replica holds and the mark lists, by key.
	async fn copies(name: &str) -> (Vec<SmolStr>, Vec<SmolStr>) {
		let prefix = format!("{name}/{PATCHES}/");
		let keys = |places: Vec<SmolStr>| {
			let mut keys = places
				.iter()
				.filter_map(|place| place.strip_prefix(&prefix))
				.map(SmolStr::from)
				.collect::<Vec<_>>();
			keys.sort();
			keys
		};
		(
			keys(PaintReplica::places("")),
			keys(RecordsMark::read().await.unwrap().into_iter().collect()),
		)
	}

	fn keys(rows: &[&StoredRow]) -> Vec<SmolStr> {
		rows.iter().map(|row| row.key().as_str().into()).collect()
	}

	/// Each write lands in one of the two places, each removal leaves both,
	/// and every one is told.
	#[beet_core::test(browser)]
	async fn follows_each_write() {
		let name = "beet-test-painted-writes";
		let tables = TableStore::new(painted(name, &[COUNTER]));
		let mut told = RecordsChannel::listen().unwrap().unwrap();
		let (shown, hidden) = (patch(COUNTER, 1), patch(OTHER, 1));
		for row in [&shown, &hidden] {
			tables
				.put(PATCHES.as_str(), row.clone(), Precondition::Any)
				.await
				.unwrap();
			told.next().await.unwrap();
		}
		copies(name)
			.await
			.xpect_eq((keys(&[&shown]), keys(&[&hidden])));
		tables
			.apply(
				[&shown, &hidden]
					.map(|row| TableWrite::Remove {
						table: PATCHES.as_str().into(),
						key: row.key().clone(),
						precondition: Precondition::Any,
					})
					.into(),
			)
			.await
			.unwrap();
		copies(name).await.xpect_eq(default());
		tables.store_remove().await.unwrap();
	}

	/// What a page shows moves to the replica as it is reached, a row nobody
	/// has judged is listed, and one another page judged stays as it was.
	#[beet_core::test(browser)]
	async fn a_page_reached_claims_its_rows() {
		let name = "beet-test-painted-reached";
		let (counter, other) = (patch(COUNTER, 1), patch(OTHER, 1));
		// written with nothing following, as a sync onto a new device was
		let page = painted(name, &[COUNTER]);
		for row in [&counter, &other] {
			page.inner
				.put(PATCHES.as_str(), row.clone(), Precondition::Any)
				.await
				.unwrap();
		}
		page.reconcile().await.unwrap();
		copies(name)
			.await
			.xpect_eq((keys(&[&counter]), keys(&[&other])));
		// the other page's own, and then one showing neither
		for records in [&[OTHER][..], &[]] {
			painted(name, records).reconcile().await.unwrap();
			let (shown, listed) = copies(name).await;
			shown.len().xpect_eq(2);
			listed.is_empty().xpect_true();
		}
		page.store_remove().await.unwrap();
		copies(name).await.xpect_eq(default());
	}

	/// A partition is copied under a name of its own, by what the tables it is
	/// of are, so neither brings the other's copies up to date as its own.
	#[beet_core::test(browser)]
	async fn a_partition_is_copied_apart() {
		let name = "beet-test-painted-partition";
		let account = "did:plc:xfhml5eyathkdgloyiresv4d";
		let row = patch(COUNTER, 1);
		let visitor = TableStore::new(painted(name, &[COUNTER]));
		let tables = visitor.partition(account).unwrap();
		tables
			.put(PATCHES.as_str(), row.clone(), Precondition::Any)
			.await
			.unwrap();
		copies(name).await.xpect_eq(default());
		let within = format!("{name}@{account}");
		copies(&within).await.xpect_eq((keys(&[&row]), default()));
		visitor
			.provider()
			.painted()
			.unwrap()
			.reconcile()
			.await
			.unwrap();
		copies(&within).await.xpect_eq((keys(&[&row]), default()));
		tables.store_remove().await.unwrap();
		copies(&within).await.xpect_eq(default());
	}
}
