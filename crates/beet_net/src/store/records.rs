//! [`Records`]: the one way a record is read and written.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
use serde::Deserialize;
use serde::Serialize;

/// The one way a record is read and written: the layers an entity's records
/// live in, resolved for it ([`Records::of`], [`RecordsQuery`]), taking a
/// [`RecordId`] and completing every read from the default its declaration
/// gives.
///
/// One layer per [`Owner`], each a table store its package designates on the
/// store's own declaration: its users' records in the [`UserTableStore`],
/// the nearest designation above a subtree overriding the package's, and a
/// `package` collection's in the [`PackageTableStore`]. Neither is opted
/// into, so a package designating neither keeps every record in memory, and
/// one designating either keeps its users' in memory where none is theirs,
/// while a package record with no tables to live in is refused by name, as
/// shared state kept by one process would be lost to every other.
///
/// A table is a collection's name and a row's key its record key, so a
/// record table's checks hold, and an inline record is a row of
/// `org.beet.patch` keyed by the digest of its scoped address
/// ([`Rkey::digest`]), its body `{ target, set }`: what the user set over the
/// default its scene declares.
///
/// A seeded collection ([`CollectionDecl::seed`]) reads its seed's records
/// through while a layer holds none of its own and no mark that it was
/// seeded, so nothing is written by a read; the first write copies every
/// seed record it does not itself write and the mark ([`SeededMark`]) in the
/// same apply, and from then on the seed is never read there again.
///
/// ```html
/// <LocalStorageStore store_name="user" {(JsonTableStore, UserTableStore)}/>
/// <Router>..</Router>
/// ```
#[derive(Debug, Clone)]
pub struct Records {
	/// The user's records.
	user: Layer,
	/// The package's records.
	package: Layer,
	/// Each named collection's owner and seed, as its declaration says.
	collections: HashMap<Nsid, Declared>,
}

/// What [`Records`] knows of one declared collection.
#[derive(Debug, Clone)]
struct Declared {
	owner: Owner,
	seed: Option<Seed>,
}

/// A collection's first records, read from its seed file: read through
/// until a layer's first write copies them.
#[derive(Debug, Clone, PartialEq)]
pub struct Seed {
	/// Each record by key, in key order.
	records: Vec<(Rkey, Value)>,
	/// The seed file's content id, the mark's proof of what was copied.
	cid: SmolStr,
}

impl Seed {
	/// The seed `value` holds, a map of record key to record, from the file
	/// whose content id is `cid`.
	///
	/// ## Errors
	/// Errors when `value` is no map, or a key no record key.
	pub fn new(cid: impl Into<SmolStr>, value: Value) -> Result<Self> {
		let Value::Map(map) = value else {
			bevybail!("a seed is a map of record key to record");
		};
		let mut records = map
			.into_iter()
			.map(|(key, record)| Rkey::parse(&key).map(|key| (key, record)))
			.collect::<Result<Vec<_>>>()?;
		records.sort_by(|(a, _), (b, _)| a.cmp(b));
		Self {
			records,
			cid: cid.into(),
		}
		.xok()
	}

	/// Each record by key.
	pub fn records(&self) -> &[(Rkey, Value)] { &self.records }
}

/// Where one [`Owner`]'s records live.
#[derive(Debug, Clone)]
enum Layer {
	/// In this table store.
	Store(TableStore),
	/// On their entities alone, nothing designating a store for them.
	Memory,
	/// Nowhere, for this reason.
	Refused(SmolStr),
}

impl Records {
	/// The collection an inline record is stored in, a patch over its scene.
	pub const PATCH: Nsid = nsid!("org.beet.patch");

	/// The records `subject` reads and writes, `None` where its package
	/// designates no table store for any.
	pub async fn of(subject: &AsyncEntity) -> Result<Option<Self>> {
		subject
			.with_state::<RecordsQuery, _>(|entity, query| query.of(entity))
			.await
	}

	/// Records whose users' are kept in `store`, the package's refused.
	pub fn user(store: TableStore) -> Self {
		Self {
			user: Layer::Store(store),
			package: Layer::Refused("no package tables are given".into()),
			collections: default(),
		}
	}

	/// These records with the package's kept in `store`.
	pub fn with_package(mut self, store: TableStore) -> Self {
		self.package = Layer::Store(store);
		self
	}

	/// These records with the named `collection` declared `owner`'s.
	pub fn with_collection(mut self, collection: Nsid, owner: Owner) -> Self {
		self.collections
			.insert(collection, Declared { owner, seed: None });
		self
	}

	/// These records with the declared `collection` seeded by `seed`.
	///
	/// ## Errors
	/// Errors when nothing declares the collection.
	pub fn with_seed(mut self, collection: &Nsid, seed: Seed) -> Result<Self> {
		self.collections
			.get_mut(collection)
			.ok_or_else(|| {
				bevyhow!("`{collection}` is seeded, and nothing declares it")
			})?
			.seed = Some(seed);
		self.xok()
	}

	/// Whether `other` keeps the user's records in this very store.
	pub fn same_user(&self, other: &Self) -> bool {
		matches!(
			(&self.user, &other.user),
			(Layer::Store(a), Layer::Store(b)) if a.same(b)
		)
	}

	/// Who owns `id`: an inline record is its user's, a named one what its
	/// collection declares.
	pub fn owner(&self, id: &RecordId) -> Result<Owner> {
		match id {
			RecordId::Inline { .. } => Owner::User.xok(),
			RecordId::Named { collection, .. } => self
				.collections
				.get(collection)
				.map(|declared| declared.owner)
				.ok_or_else(|| {
					bevyhow!(
						"the record `{id}` is of `{collection}`, a collection \
						 nothing declares"
					)
				}),
		}
	}

	/// Whether `id` lives on its entity alone, nothing designating a store
	/// for its owner's records.
	pub fn in_memory(&self, id: &RecordId) -> bool {
		self.owner(id)
			.is_ok_and(|owner| matches!(self.layer(owner), Layer::Memory))
	}

	/// The value stored for `id`, `None` where nothing was ever written: for
	/// an inline record what was set over its default, for a named one the
	/// record itself.
	pub async fn stored(&self, id: &RecordId) -> Result<Option<Value>> {
		let (table, key) = Self::row(id);
		let Some(row) =
			self.store(id)?.get(table.as_str(), key.clone()).await?
		else {
			return match self.reading_seed(&table).await? {
				Some(seed) => seed
					.records
					.iter()
					.find(|(seeded, _)| *seeded == key)
					.map(|(_, record)| record.clone())
					.xok(),
				None => Ok(None),
			};
		};
		let value =
			AtprotoValue::from_wire(row.into_row().into_json_form())?.decode();
		match id.target() {
			Some(target) => PatchRow::read(&target, value)?.set,
			None => {
				let mut value = value;
				if let Value::Map(map) = &mut value {
					map.remove("$type");
				}
				value
			}
		}
		.xsome()
		.xok()
	}

	/// The record `id`, `default` completed by what is stored over it, so a
	/// record nothing wrote answers the default its declaration gives and a
	/// read writes nothing.
	pub async fn get(&self, id: &RecordId, default: Value) -> Result<Value> {
		let mut value = default;
		if let Some(stored) = self.stored(id).await? {
			value.merge(stored);
		}
		value.xok()
	}

	/// Write `value` as the record `id`, for an inline record what the user
	/// set over its default.
	pub async fn put(&self, id: &RecordId, value: Value) -> Result {
		self.apply(vec![LayerWrite::Put(id.clone(), value)]).await
	}

	/// Remove the record `id`, its reads answering the default again.
	pub async fn remove(&self, id: &RecordId) -> Result {
		self.apply(vec![LayerWrite::Remove(id.clone())]).await
	}

	/// Every record of `collection`, by key.
	pub async fn list(&self, collection: &Nsid) -> Result<Vec<(Rkey, Value)>> {
		let store =
			self.store(&RecordId::named(collection.clone(), Rkey::SELF))?;
		let mut records = Vec::new();
		let mut scan = Scan::default();
		loop {
			let page = store.scan(collection.as_str(), scan.clone()).await?;
			for row in page.rows {
				let (key, _, row) = row.into_parts();
				let mut value =
					AtprotoValue::from_wire(row.into_json_form())?.decode();
				if let Value::Map(map) = &mut value {
					map.remove("$type");
				}
				records.push((Rkey::parse(key.as_str())?, value));
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => break,
			}
		}
		if records.is_empty()
			&& let Some(seed) = self.reading_seed(collection).await?
		{
			return seed.records.clone().xok();
		}
		records.xok()
	}

	/// The seed of `collection` where its layer still reads it through:
	/// declared, the layer holding no record of the collection and no mark.
	async fn reading_seed(&self, collection: &Nsid) -> Result<Option<&Seed>> {
		let Some(seed) = self
			.collections
			.get(collection)
			.and_then(|declared| declared.seed.as_ref())
		else {
			return Ok(None);
		};
		let store =
			self.store(&RecordId::named(collection.clone(), Rkey::SELF))?;
		match Self::is_seeded(store, collection).await? {
			true => Ok(None),
			false => Ok(Some(seed)),
		}
	}

	/// Whether `store` holds a record of `collection` or its seed's mark, so
	/// the seed is never read there.
	async fn is_seeded(store: &TableStore, collection: &Nsid) -> Result<bool> {
		if store
			.get(SeededMark::COLLECTION.as_str(), Self::mark_key(collection)?)
			.await?
			.is_some()
		{
			return Ok(true);
		}
		let first = store
			.scan(collection.as_str(), Scan {
				limit: Some(1),
				..default()
			})
			.await?;
		Ok(!first.rows.is_empty())
	}

	/// The key of `collection`'s mark, its name, an NSID being a legal
	/// record key.
	fn mark_key(collection: &Nsid) -> Result<Rkey> {
		Rkey::parse(collection.as_str())
	}

	/// Every inline record stored in the user's layer, by its name.
	pub async fn list_inline(&self) -> Result<Vec<RecordId>> {
		let store = match &self.user {
			Layer::Store(store) => store,
			Layer::Memory => bevybail!(
				"no inline record is stored: nothing designates a \
				 `UserTableStore`"
			),
			Layer::Refused(reason) => {
				bevybail!("no inline record has a store to live in: {reason}")
			}
		};
		let mut ids = Vec::new();
		let mut scan = Scan::default();
		loop {
			let page = store.scan(Self::PATCH.as_str(), scan.clone()).await?;
			for row in page.rows {
				let target = row
					.into_row()
					.field("target")
					.and_then(|target| target.as_str().ok())
					.map(SmolStr::from)
					.ok_or_else(|| {
						bevyhow!("an `org.beet.patch` row names no target")
					})?;
				ids.push(RecordId::parse(&target)?);
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return ids.xok(),
			}
		}
	}

	/// Apply every write or none, all in one layer: writes spanning two are
	/// refused, since no store applies across another.
	pub async fn apply(&self, writes: Vec<LayerWrite>) -> Result {
		let Some(first) = writes.first().map(|write| write.id().clone()) else {
			return OK;
		};
		let owner = self.owner(&first)?;
		let mut table_writes = Vec::with_capacity(writes.len());
		for write in writes {
			if self.owner(write.id())? != owner {
				bevybail!(
					"one apply writes one layer, and `{}` is not {owner:?}'s \
					 as `{}` is",
					write.id(),
					first
				);
			}
			table_writes.push(Self::table_write(write)?);
		}
		let store = self.store(&first)?;
		let written = table_writes
			.iter()
			.map(|write| {
				(
					write.table().name.clone(),
					SmolStr::from(write.key().as_str()),
				)
			})
			.collect::<Vec<_>>();
		table_writes.extend(self.seed_writes(store, &written).await?);
		store.apply(table_writes).await
	}

	/// The writes copying each seed whose collection `written` writes for
	/// the first time in `store`: every seed record it does not itself
	/// write, and the mark.
	async fn seed_writes(
		&self,
		store: &TableStore,
		written: &[(SmolStr, SmolStr)],
	) -> Result<Vec<TableWrite>> {
		let mut writes = Vec::new();
		let tables = written
			.iter()
			.map(|(table, _)| table.clone())
			.collect::<BTreeSet<_>>();
		for table in tables {
			let Ok(collection) = Nsid::parse(&table) else {
				continue;
			};
			let Some(seed) = self
				.collections
				.get(&collection)
				.and_then(|declared| declared.seed.as_ref())
			else {
				continue;
			};
			if Self::is_seeded(store, &collection).await? {
				continue;
			}
			for (key, record) in seed.records.iter().filter(|(key, _)| {
				!written.iter().any(|(written_table, written_key)| {
					*written_table == table && written_key == key.as_str()
				})
			}) {
				writes.push(Self::table_write(LayerWrite::Put(
					RecordId::named(collection.clone(), key.clone()),
					record.clone(),
				))?);
			}
			let mark =
				AtprotoValue::try_from(Value::from_serde(&SeededMark {
					seed: seed.cid.clone(),
				})?)?
				.into_record(&SeededMark::COLLECTION)?
				.into_wire()
				.xmap(Row::from_value)?;
			writes.push(TableWrite::Put {
				table: SeededMark::COLLECTION.as_str().into(),
				row: StoredRow::new(Self::mark_key(&collection)?, mark)?,
				precondition: Precondition::Any,
			});
		}
		writes.xok()
	}

	/// The table and key `id` is a row at.
	fn row(id: &RecordId) -> (Nsid, Rkey) {
		match id {
			RecordId::Named { collection, key } => {
				(collection.clone(), key.clone())
			}
			RecordId::Inline { .. } => {
				(Self::PATCH, Rkey::digest(&id.to_string()))
			}
		}
	}

	/// The table write `write` is.
	fn table_write(write: LayerWrite) -> Result<TableWrite> {
		let (table, key) = Self::row(write.id());
		match write {
			LayerWrite::Remove(_) => TableWrite::Remove {
				table: table.as_str().into(),
				key: key.into(),
				precondition: Precondition::Any,
			},
			LayerWrite::Put(id, value) => {
				let body = match id.target() {
					Some(target) => PatchRow {
						target: target.to_string().into(),
						set: value,
					}
					.into_value(),
					None => value,
				};
				let row = AtprotoValue::try_from(body)?
					.into_record(&table)?
					.into_wire()
					.xmap(Row::from_value)?;
				TableWrite::Put {
					table: table.as_str().into(),
					row: StoredRow::new(key, row)?,
					precondition: Precondition::Any,
				}
			}
		}
		.xok()
	}

	/// The layer `owner`'s records live in.
	fn layer(&self, owner: Owner) -> &Layer {
		match owner {
			Owner::User => &self.user,
			Owner::Package => &self.package,
		}
	}

	/// The store `id` lives in, refused by name when it has none.
	fn store(&self, id: &RecordId) -> Result<&TableStore> {
		let owner = self.owner(id)?;
		match self.layer(owner) {
			Layer::Store(store) => store.xok(),
			Layer::Memory => bevybail!(
				"the record `{id}` is kept in memory: nothing designates a \
				 `UserTableStore` for it"
			),
			Layer::Refused(reason) => {
				bevybail!("the record `{id}` has no store to live in: {reason}")
			}
		}
	}
}

/// One write of a [`Records::apply`], every one landing or none.
#[derive(Debug, Clone)]
pub enum LayerWrite {
	/// Write the record's value.
	Put(RecordId, Value),
	/// Remove the record, its reads answering the default again.
	Remove(RecordId),
}

impl LayerWrite {
	/// The record written.
	pub fn id(&self) -> &RecordId {
		match self {
			Self::Put(id, _) | Self::Remove(id) => id,
		}
	}
}

/// An inline record as stored, a row of `org.beet.patch`: the least of a
/// patch record, its target and the fields set over the default its scene
/// declares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct PatchRow {
	/// The scoped address, the key being its digest.
	target: SmolStr,
	/// What was set over the default.
	set: Value,
}

impl PatchRow {
	/// The row's body.
	fn into_value(self) -> Value {
		value!({ "target": self.target.as_str(), "set": self.set })
	}

	/// The row stored for `target`, refusing one keyed alike that names
	/// another, a digest collision never silent.
	fn read(target: &SceneAddress, value: Value) -> Result<Self> {
		let mut value = value;
		if let Value::Map(map) = &mut value {
			map.remove("$type");
		}
		let row = value.into_serde::<Self>()?;
		let target = target.to_string();
		if row.target != target {
			bevybail!(
				"the inline records `{target}` and `{}` share one key",
				row.target
			);
		}
		row.xok()
	}
}

/// Resolves the [`Records`] an entity reads and writes: its user tables
/// ([`UserTableStoreQuery`]) and its package's ([`PackageTableStoreQuery`]).
#[derive(SystemParam)]
pub struct RecordsQuery<'w, 's> {
	user: UserTableStoreQuery<'w, 's>,
	package: PackageTableStoreQuery<'w, 's>,
}

impl RecordsQuery<'_, '_> {
	/// The records `subject` reads and writes, `None` where its package
	/// designates no table store for any.
	pub fn of(&self, subject: Entity) -> Option<Records> {
		let layer = |designated: Option<Result<TableStore>>, none: Layer| {
			match designated {
				Some(Ok(store)) => Layer::Store(store),
				Some(Err(err)) => Layer::Refused(err.to_string().into()),
				None => none,
			}
		};
		let (user, package) = (
			self.user.designated(subject),
			self.package.designated(subject),
		);
		if user.is_none() && package.is_none() {
			return None;
		}
		Records {
			user: layer(user, Layer::Memory),
			package: layer(
				package,
				Layer::Refused(
					"nothing designates a `PackageTableStore` for it".into(),
				),
			),
			collections: default(),
		}
		.xsome()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn counter() -> RecordId {
		RecordId::inline(DocPath::parse("routes/index.md").unwrap(), vec![
			EntityKey::parse("0/Instance.0").unwrap(),
			EntityKey::ROOT,
		])
	}

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn records() -> Records { Records::user(tables()) }

	/// A read with nothing stored answers the default and writes nothing;
	/// a write stores what was set over it, a float included.
	#[beet_core::test]
	async fn completes_a_read_from_its_default() {
		let records = records();
		let default = value!({ "count": 0, "label": "beets" });
		records
			.get(&counter(), default.clone())
			.await
			.unwrap()
			.xpect_eq(default.clone());
		records.stored(&counter()).await.unwrap().xpect_none();
		records
			.put(&counter(), value!({ "count": 3, "scale": 0.5 }))
			.await
			.unwrap();
		records
			.get(&counter(), default)
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 3, "label": "beets", "scale": 0.5 }));
		records.remove(&counter()).await.unwrap();
		records.stored(&counter()).await.unwrap().xpect_none();
	}

	/// A row of `org.beet.patch`, keyed by the digest of its target and
	/// carrying the target itself.
	#[beet_core::test]
	async fn stores_a_patch_row() {
		let store = tables();
		Records::user(store.clone())
			.put(&counter(), value!({ "count": 3 }))
			.await
			.unwrap();
		let row = store
			.get("org.beet.patch", Rkey::digest(&counter().to_string()))
			.await
			.unwrap()
			.unwrap()
			.into_row();
		row.field("target")
			.unwrap()
			.clone()
			.xpect_eq(Value::str(counter().to_string()));
		row.field("$type")
			.unwrap()
			.clone()
			.xpect_eq(Value::str("org.beet.patch"));
	}

	/// A named record lives in its collection's layer, listed by key, and
	/// a collection nothing declares, or a layer with no store, is refused
	/// by name.
	#[beet_core::test]
	async fn routes_a_named_record_by_owner() {
		let visits = Nsid::parse("org.beet.beetmania.visits").unwrap();
		let todos = Nsid::parse("org.beet.beetmania.todo").unwrap();
		let records = records()
			.with_collection(visits.clone(), Owner::Package)
			.with_collection(todos.clone(), Owner::User);
		let todo = RecordId::named(
			todos.clone(),
			Rkey::parse("3lf2a7kq3xc2a").unwrap(),
		);
		records
			.put(&todo, value!({ "title": "plant", "done": false }))
			.await
			.unwrap();
		records.list(&todos).await.unwrap().xpect_eq(vec![(
			Rkey::parse("3lf2a7kq3xc2a").unwrap(),
			value!({ "title": "plant", "done": false }),
		)]);
		records
			.get(&RecordId::named(visits, Rkey::SELF), value!({ "count": 0 }))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.beetmania.visits/self")
			.xpect_contains("no store");
		records
			.put(
				&RecordId::named(
					Nsid::parse("org.beet.chat.post").unwrap(),
					Rkey::SELF,
				),
				value!({}),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("nothing declares");
	}

	/// A user record lives in its package's `UserTableStore`, in memory
	/// under a subtree overriding it over memory alone and in a package
	/// designating none, while a package record is refused by name where
	/// no `PackageTableStore` is designated.
	#[beet_core::test]
	async fn resolves_a_layer_per_owner() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let page = world.spawn(ChildOf(root)).id();
		let of = |world: &mut World, subject| {
			world.with_state::<RecordsQuery, _>(|query| query.of(subject))
		};
		of(&mut world, page).xpect_none();

		let user = tables();
		world.spawn((ChildOf(root), user.clone(), UserTableStore));
		let session = tables();
		let section = world
			.spawn((ChildOf(page), session.clone(), UserTableStore))
			.id();
		let inside = world.spawn(ChildOf(section)).id();
		let records = of(&mut world, page).unwrap();
		records.in_memory(&counter()).xpect_false();
		records
			.put(&counter(), value!({ "count": 1 }))
			.await
			.unwrap();
		Records::user(user)
			.stored(&counter())
			.await
			.unwrap()
			.xpect_some();
		of(&mut world, inside)
			.unwrap()
			.put(&counter(), value!({ "count": 2 }))
			.await
			.unwrap();
		Records::user(session)
			.get(&counter(), value!({}))
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 2 }));

		let visits = Nsid::parse("org.beet.beetmania.visits").unwrap();
		records
			.with_collection(visits.clone(), Owner::Package)
			.get(&RecordId::named(visits, Rkey::SELF), value!({}))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.beetmania.visits/self")
			.xpect_contains("`PackageTableStore`");
	}

	fn todos() -> Nsid { Nsid::parse("org.beet.beetmania.todo").unwrap() }

	fn seed(title: &str) -> Seed {
		Seed::new(
			"bafyseed",
			value!({ "3lf2a7kq3xc2a": { "title": title, "done": false } }),
		)
		.unwrap()
	}

	fn seeded(store: &TableStore, title: &str) -> Records {
		Records::user(store.clone())
			.with_collection(todos(), Owner::User)
			.with_seed(&todos(), seed(title))
			.unwrap()
	}

	fn todo(key: &str) -> RecordId {
		RecordId::named(todos(), Rkey::parse(key).unwrap())
	}

	/// A seed is read through before any write, writing nothing; the first
	/// write copies it once with the mark, after which an author's changed
	/// seed reaches a layer never written and not one written, and a
	/// collection emptied stays empty.
	#[beet_core::test]
	async fn reads_a_seed_through_until_the_first_write() {
		let (written, never) = (tables(), tables());
		let records = seeded(&written, "plant");
		records.list(&todos()).await.unwrap().len().xpect_eq(1);
		records
			.stored(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "plant", "done": false })));
		written
			.scan("org.beet.beetmania.todo", default())
			.await
			.unwrap()
			.rows
			.xpect_empty();

		records
			.put(
				&todo("3lf2a7kq3xd3b"),
				value!({ "title": "water", "done": false }),
			)
			.await
			.unwrap();
		written
			.get(
				"org.beet.core.seeded",
				Rkey::parse("org.beet.beetmania.todo").unwrap(),
			)
			.await
			.unwrap()
			.xpect_some();
		records.list(&todos()).await.unwrap().len().xpect_eq(2);

		// the author renames the seed's todo
		seeded(&written, "harvest")
			.stored(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "plant", "done": false })));
		seeded(&never, "harvest")
			.stored(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "harvest", "done": false })));

		for (key, _) in records.list(&todos()).await.unwrap() {
			records
				.remove(&RecordId::named(todos(), key))
				.await
				.unwrap();
		}
		records.list(&todos()).await.unwrap().xpect_empty();
	}

	/// A user's layer kept in their own repo in a package's space, as a
	/// launch keeps it ([`PdsStore`]'s table half): a patch row, a seed
	/// copied with its mark and a named record are each a record there.
	#[cfg(feature = "dag_cbor")]
	#[beet_core::test]
	async fn keeps_a_layer_in_a_repo() {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let store = TableStore::new(PdsStore::new(
			space.clone(),
			PackageName::parse("todos").unwrap(),
			PackageVariant::Branch(BranchName::MAIN),
		));
		let records = seeded(&store, "plant");
		records
			.put(&counter(), value!({ "count": 3 }))
			.await
			.unwrap();
		records
			.put(&todo("3lf2a7kq3xd3b"), value!({ "title": "water" }))
			.await
			.unwrap();
		records
			.get(&counter(), value!({ "count": 0 }))
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 3 }));
		records.list(&todos()).await.unwrap().len().xpect_eq(2);
		for (collection, count) in [
			(Records::PATCH, 1),
			(SeededMark::COLLECTION, 1),
			(todos(), 2),
		] {
			space
				.list_records(&collection)
				.await
				.unwrap()
				.len()
				.xpect_eq(count);
		}
	}

	/// A first write removing a seed record copies the others alone.
	#[beet_core::test]
	async fn a_first_remove_copies_the_rest() {
		let store = tables();
		let records = Records::user(store.clone())
			.with_collection(todos(), Owner::User)
			.with_seed(
				&todos(),
				Seed::new(
					"bafyseed",
					value!({
						"3lf2a7kq3xc2a": { "title": "plant" },
						"3lf2a7kq3xd3b": { "title": "water" }
					}),
				)
				.unwrap(),
			)
			.unwrap();
		records.remove(&todo("3lf2a7kq3xc2a")).await.unwrap();
		records
			.list(&todos())
			.await
			.unwrap()
			.into_iter()
			.map(|(key, _)| key.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["3lf2a7kq3xd3b".to_string()]);
	}

	/// A package designating its own tables alone keeps its users' records
	/// in memory.
	#[beet_core::test]
	fn keeps_a_users_records_in_memory() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		let page = world.spawn(ChildOf(root)).id();
		world
			.with_state::<RecordsQuery, _>(|query| query.of(page))
			.unwrap()
			.in_memory(&counter())
			.xpect_true();
	}
}
