//! [`Records`]: the one way a record is read and written.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
use serde::Deserialize;
use serde::Serialize;

/// The one way a record is read and written, declared on a scope and found by
/// every entity below it ([`AncestorQuery`]), as a [`TableStore`] is. It takes
/// a [`RecordId`] and answers through [`RecordLayers`], every read completed
/// from the default its declaration gives.
///
/// Behind it one layer per [`Whose`]: the records of mine in the table store
/// [`mine`](Self::mine) names, the one declared beside it when it names none,
/// and a `package` collection's in the [`PackageTableStore`]. Neither is
/// implied, so a record asked of a layer the runtime declares no store for is
/// refused by name, and a scope declaring no `Records` keeps its records in
/// memory. A table is a collection's name and a row's key its record key, so
/// a record table's checks hold, and an inline record is a row of
/// `org.beet.patch` keyed by the digest of its scoped address
/// ([`Rkey::digest`]), its body `{ target, set }`: what the viewer set over
/// the default its scene declares.
///
/// ```html
/// <LocalStorageStore bx:ref="mine" store_name="mine" {JsonTableStore}/>
/// <Router {Records{mine: $mine}}>..</Router>
/// ```
///
/// State that is never stored is a subtree declaring its own over memory,
/// the nearest declaration winning, so every inline record beneath it lives
/// and dies with the session:
///
/// ```html
/// <section {(Records, InMemoryTableStore)}>..</section>
/// ```
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect, MapEntities,
)]
#[reflect(Component, Default, MapEntities)]
pub struct Records {
	/// The declaration whose table store keeps the records of mine, ie a
	/// `bx:ref`'d `<SqliteStore/>`, this entity when absent.
	#[entities]
	pub mine: Option<Entity>,
}

impl Records {
	/// The layers `asker` reads and writes records through, `None` where no
	/// `Records` is declared above it.
	pub async fn of(asker: &AsyncEntity) -> Result<Option<RecordLayers>> {
		asker
			.with_state::<RecordsQuery, _>(|entity, query| query.layers(entity))
			.await
	}
}

/// Which record: a named one by collection and key, or an inline one by its
/// place in a scene.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RecordId {
	/// A record of a collection, `org.beet.site.visits/self`.
	Named {
		/// The collection.
		collection: Nsid,
		/// The record key.
		key: Rkey,
	},
	/// A record with no collection of its own, named by where its scene puts
	/// it: `routes/index.md#0/Instance.0>0/org.beet.core#value`.
	Inline {
		/// The document whose scene the address starts in.
		scene: DocPath,
		/// The place in it, ending in the record's type.
		at: SceneAddress,
	},
}

impl RecordId {
	/// The collection an inline record is stored in, a patch over its scene.
	pub const PATCH: Nsid = nsid!("org.beet.patch");

	/// The inline record at `place` of `scene`, the place a chain of keys
	/// each entering the document an instance shows.
	pub fn inline(scene: DocPath, place: Vec<EntityKey>) -> Self {
		Self::Inline {
			scene,
			at: SceneAddress::of_component(Record::inline_def())
				.with_place(place),
		}
	}

	/// The inline record a scoped address names, as [`Display`] writes it.
	///
	/// ## Errors
	/// Errors when `text` is no scoped address.
	pub fn parse_inline(text: &str) -> Result<Self> {
		let address = SceneAddress::parse(text, AddressRoot::Scene)?;
		let scene = address.scene().clone().ok_or_else(|| {
			bevyhow!("the inline record `{text}` names no scene")
		})?;
		Self::Inline {
			scene,
			at: address.without_scene(),
		}
		.xok()
	}

	/// The document an inline record's scene is, `None` for a named one.
	pub fn scene(&self) -> Option<&DocPath> {
		match self {
			Self::Named { .. } => None,
			Self::Inline { scene, .. } => Some(scene),
		}
	}

	/// The scoped address an inline record is stored under, `None` for a
	/// named one, whose address is its collection and key.
	pub fn target(&self) -> Option<SceneAddress> {
		match self {
			Self::Named { .. } => None,
			Self::Inline { scene, at } => {
				at.clone().with_scene(scene.clone()).xsome()
			}
		}
	}

	/// The table and key the record is a row at.
	fn row(&self) -> (Nsid, Rkey) {
		match self {
			Self::Named { collection, key } => {
				(collection.clone(), key.clone())
			}
			Self::Inline { .. } => {
				(Self::PATCH, Rkey::digest(&self.to_string()))
			}
		}
	}
}

impl core::fmt::Display for RecordId {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Named { collection, key } => write!(f, "{collection}/{key}"),
			Self::Inline { scene, at } => write!(f, "{scene}#{at}"),
		}
	}
}

/// One write of an [`RecordLayers::apply`], every one landing or none.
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

/// The layers behind the [`Records`] an entity asked for, one per [`Whose`],
/// each answering by name when the runtime declares no store for it.
#[derive(Debug, Clone)]
pub struct RecordLayers {
	/// The records of mine, or why there are none.
	mine: core::result::Result<TableStore, SmolStr>,
	/// The package's records, or why there are none.
	package: core::result::Result<TableStore, SmolStr>,
	/// Whose each named collection is, as its declaration says.
	collections: HashMap<Nsid, Whose>,
}

impl RecordLayers {
	/// Layers over the store of mine alone, the package's refused.
	pub fn mine(store: TableStore) -> Self {
		Self {
			mine: Ok(store),
			package: Err("no package tables are given".into()),
			collections: default(),
		}
	}

	/// These layers with the package's records in `store`.
	pub fn with_package(mut self, store: TableStore) -> Self {
		self.package = Ok(store);
		self
	}

	/// These layers with the named `collection` declared `whose`.
	pub fn with_collection(mut self, collection: Nsid, whose: Whose) -> Self {
		self.collections.insert(collection, whose);
		self
	}

	/// Whether `other` keeps the records of mine in this very store.
	pub fn same_mine(&self, other: &Self) -> bool {
		matches!((&self.mine, &other.mine), (Ok(a), Ok(b)) if a.same(b))
	}

	/// Whose `id` is: an inline record is a viewer's, a named one what its
	/// collection declares.
	pub fn whose(&self, id: &RecordId) -> Result<Whose> {
		match id {
			RecordId::Inline { .. } => Whose::Mine.xok(),
			RecordId::Named { collection, .. } => {
				self.collections.get(collection).copied().ok_or_else(|| {
					bevyhow!(
						"the record `{id}` is of `{collection}`, a collection \
						 nothing declares"
					)
				})
			}
		}
	}

	/// The value stored for `id`, `None` where nothing was ever written: for
	/// an inline record what was set over its default, for a named one the
	/// record itself.
	pub async fn stored(&self, id: &RecordId) -> Result<Option<Value>> {
		let (table, key) = id.row();
		let Some(row) = self.layer(id)?.get(table.as_str(), key).await? else {
			return Ok(None);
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

	/// Write `value` as the record `id`, for an inline record what the
	/// viewer set over its default.
	pub async fn put(&self, id: &RecordId, value: Value) -> Result {
		self.apply(vec![LayerWrite::Put(id.clone(), value)]).await
	}

	/// Remove the record `id`, its reads answering the default again.
	pub async fn remove(&self, id: &RecordId) -> Result {
		self.apply(vec![LayerWrite::Remove(id.clone())]).await
	}

	/// Every record of `collection`, by key.
	pub async fn list(&self, collection: &Nsid) -> Result<Vec<(Rkey, Value)>> {
		let id = RecordId::Named {
			collection: collection.clone(),
			key: Rkey::SELF,
		};
		let mut records = Vec::new();
		let mut scan = Scan::default();
		loop {
			let page = self
				.layer(&id)?
				.scan(collection.as_str(), scan.clone())
				.await?;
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
				None => return records.xok(),
			}
		}
	}

	/// Every inline record stored in the layer of mine, by its name.
	pub async fn list_inline(&self) -> Result<Vec<RecordId>> {
		let store = self.mine.as_ref().map_err(|reason| {
			bevyhow!("no inline record has a store to live in: {reason}")
		})?;
		let mut ids = Vec::new();
		let mut scan = Scan::default();
		loop {
			let page =
				store.scan(RecordId::PATCH.as_str(), scan.clone()).await?;
			for row in page.rows {
				let target = row
					.into_row()
					.field("target")
					.and_then(|target| target.as_str().ok())
					.map(SmolStr::from)
					.ok_or_else(|| {
						bevyhow!("an `org.beet.patch` row names no target")
					})?;
				ids.push(RecordId::parse_inline(&target)?);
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
		let whose = self.whose(&first)?;
		let mut table_writes = Vec::with_capacity(writes.len());
		for write in writes {
			if self.whose(write.id())? != whose {
				bevybail!(
					"one apply writes one layer, and `{}` is not {whose:?} \
					 as `{}` is",
					write.id(),
					first
				);
			}
			table_writes.push(Self::table_write(write)?);
		}
		self.layer(&first)?.apply(table_writes).await
	}

	/// The table write `write` is.
	fn table_write(write: LayerWrite) -> Result<TableWrite> {
		let (table, key) = write.id().row();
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

	/// The store of the layer `id` lives in, refused by name when the runtime
	/// declares none.
	fn layer(&self, id: &RecordId) -> Result<&TableStore> {
		let layer = match self.whose(id)? {
			Whose::Mine => &self.mine,
			Whose::Package => &self.package,
		};
		layer.as_ref().map_err(|reason| {
			bevyhow!("the record `{id}` has no store to live in: {reason}")
		})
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

/// Resolves the [`RecordLayers`] an entity reads and writes records through:
/// the [`Records`] nearest it, the table store declared beside that as mine,
/// and its package's tables ([`PackageTableStoreQuery`]).
#[derive(SystemParam)]
pub struct RecordsQuery<'w, 's> {
	declared: AncestorQuery<'w, 's, (Entity, &'static Records)>,
	stores: Query<'w, 's, &'static TableStore>,
	package: PackageTableStoreQuery<'w, 's>,
}

impl RecordsQuery<'_, '_> {
	/// The layers `asker` reads and writes records through, `None` where no
	/// [`Records`] is declared above it.
	pub fn layers(&self, asker: Entity) -> Option<RecordLayers> {
		let (scope, records) = self.declared.get(asker).ok()?;
		let target = records.mine.unwrap_or(scope);
		let mine = match self.stores.get(target) {
			Ok(store) => Ok(store.clone()),
			Err(_) => Err(format!(
				"the `Records` declared on {scope} keeps no store for mine at \
				 {target}: declare a table store beside it, ie \
				 `{{(Records, InMemoryTableStore)}}`, or name one, \
				 `{{Records{{mine: $mine}}}}`"
			)
			.into()),
		};
		let package = match self.package.find(asker) {
			Ok(Some(store)) => Ok(store),
			Ok(None) => Err("its package's tables are still attaching".into()),
			Err(err) => Err(err.to_string().into()),
		};
		RecordLayers {
			mine,
			package,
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

	fn layers() -> RecordLayers {
		RecordLayers::mine(TableStore::new(InMemoryTableStore::new()))
	}

	#[beet_core::test]
	fn an_inline_record_is_named_by_its_place() {
		counter()
			.to_string()
			.xpect_eq("routes/index.md#0/Instance.0>0/org.beet.core#value");
	}

	/// A read with nothing stored answers the default and writes nothing;
	/// a write stores what was set over it, a float included.
	#[beet_core::test]
	async fn completes_a_read_from_its_default() {
		let layers = layers();
		let default = value!({ "count": 0, "label": "beets" });
		layers
			.get(&counter(), default.clone())
			.await
			.unwrap()
			.xpect_eq(default.clone());
		layers.stored(&counter()).await.unwrap().xpect_none();
		layers
			.put(&counter(), value!({ "count": 3, "scale": 0.5 }))
			.await
			.unwrap();
		layers
			.get(&counter(), default)
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 3, "label": "beets", "scale": 0.5 }));
		layers.remove(&counter()).await.unwrap();
		layers.stored(&counter()).await.unwrap().xpect_none();
	}

	/// A row of `org.beet.patch`, keyed by the digest of its target and
	/// carrying the target itself.
	#[beet_core::test]
	async fn stores_a_patch_row() {
		let store = TableStore::new(InMemoryTableStore::new());
		let layers = RecordLayers::mine(store.clone());
		layers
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
	async fn routes_a_named_record_by_whose() {
		let visits = Nsid::parse("org.beet.site.visits").unwrap();
		let todos = Nsid::parse("org.beet.todos.item").unwrap();
		let layers = layers()
			.with_collection(visits.clone(), Whose::Package)
			.with_collection(todos.clone(), Whose::Mine);
		let todo = RecordId::Named {
			collection: todos.clone(),
			key: Rkey::parse("3lf2a7kq3xc2a").unwrap(),
		};
		layers
			.put(&todo, value!({ "title": "plant", "done": false }))
			.await
			.unwrap();
		layers.list(&todos).await.unwrap().xpect_eq(vec![(
			Rkey::parse("3lf2a7kq3xc2a").unwrap(),
			value!({ "title": "plant", "done": false }),
		)]);
		let visit = RecordId::Named {
			collection: visits,
			key: Rkey::SELF,
		};
		layers
			.get(&visit, value!({ "count": 0 }))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.site.visits/self")
			.xpect_contains("no store");
		layers
			.put(
				&RecordId::Named {
					collection: Nsid::parse("org.beet.chat.post").unwrap(),
					key: Rkey::SELF,
				},
				value!({}),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("nothing declares");
	}

	/// A scope declaring `Records` with no table store beside it is refused
	/// by name, one naming a declaration reads that one's, and one declaring
	/// none keeps no layers.
	#[beet_core::test]
	fn resolves_by_ancestry() {
		let mut world = StorePlugin.into_world();
		let bare = world.spawn((Records::default(), children![()])).id();
		let child = world.entity(bare).get::<Children>().unwrap()[0];
		let stranger = world.spawn_empty().id();
		world.with_state::<RecordsQuery, _>(|query| {
			query.layers(stranger).is_none().xpect_true();
			query
				.layers(child)
				.unwrap()
				.layer(&counter())
				.unwrap_err()
				.to_string()
				.xpect_contains("keeps no store for mine");
		});
		let mine = world.spawn(InMemoryTableStore::new()).id();
		let named = world.spawn(Records { mine: Some(mine) }).id();
		world.with_state::<RecordsQuery, _>(|query| {
			query.layers(named).unwrap().layer(&counter()).unwrap();
		});
	}
}
