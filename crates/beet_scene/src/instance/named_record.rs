//! Named records: a [`Record`] of a collection its package declares
//! ([`Collections`]), kept through [`Records`] by collection and key,
//! [`CollectionRows`], a collection listed one row per record, and the
//! answers to [`CreateRecord`] and [`DeleteRecord`].
use super::inline_record::LayeredRecord;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::query::Allow;

/// A collection listed one row per record, each row a clone of its
/// `<template>` holding its own named [`Record`], so a binding in the row
/// reads and writes that record: `bx:for="$collection:org.beet.beetmania.todo"`.
/// Rows are [`Derived`], listed again as the element is built and after a
/// [`CreateRecord`] or a [`DeleteRecord`] of its collection, in record key
/// order, so a collection keyed by TID lists oldest first.
///
/// ```html
/// <ul bx:for="$collection:org.beet.beetmania.todo">
/// 	<li>
/// 		{$record:title}
/// 		<button bx:onclick="target.delete_record()">Remove</button>
/// 	</li>
/// </ul>
/// <button bx:onclick="target.create_record('org.beet.beetmania.todo', {title: 'water'})">Add</button>
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component)]
pub struct CollectionRows {
	/// The collection listed, which the entry declares.
	pub collection: Nsid,
}

/// The record key of a [`CollectionRows`] row.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct CollectionRow(pub Rkey);

/// The collections an entity's package declares, resolved onto the records
/// it reads and writes: each collection's owner, grants, seed and fields.
pub struct PackageCollections {
	/// The records the package's entity reads and writes, each collection
	/// declared with its fields, grants and seed.
	pub records: Records,
	/// The collections the package declares.
	pub collections: Collections,
	/// The package declaring them, by account and name.
	package: PackageAddress,
}

/// The records a package keeps for its users where it designates no table
/// store: in memory, lost with the process, as an inline record kept on its
/// entity is.
#[derive(Debug, Clone, Resource)]
struct MemoryRecords(TableStore);

impl Default for MemoryRecords {
	fn default() -> Self { Self(TableStore::new(InMemoryTableStore::new())) }
}

/// Each seed read, by the content id of its file.
#[derive(Debug, Default, Clone, Resource)]
struct SeedCache(HashMap<SmolStr, Seed>);

impl PackageCollections {
	/// The collections `entity`'s package declares and the records it reads
	/// and writes, in memory where nothing designates a store for them.
	///
	/// ## Errors
	/// Errors when no package is linked above it, or a seed does not read.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		let (records, linked) = entity
			.with_state::<(RecordsQuery, LinkedPackageQuery), _>(
				|entity, (records, linked)| {
					(records.of(entity), linked.get(entity))
				},
			)
			.await?;
		let linked = linked?;
		let records = match records {
			Some(records) => records,
			None => entity
				.world()
				.with(|world: &mut World| {
					world.get_resource_or_init::<MemoryRecords>().0.clone()
				})
				.await
				.xmap(Records::user),
		};
		let collections = linked
			.package()
			.body()
			.try_get::<Collections>()?
			.unwrap_or_default();
		let package = linked.address()?;
		let mut records = records
			.with_package_address(&package)
			.with_collections(&collections);
		for decl in &collections.0 {
			if let Some(seed) = &decl.seed {
				let seed = Self::seed(entity, &linked, seed).await?;
				records = records.with_seed(&decl.name, seed)?;
			}
		}
		Self {
			records,
			collections,
			package,
		}
		.xok()
	}

	/// The permissions the package requests for `collection`, the user's
	/// and defined by another, `None` for one of its own; `fields` the
	/// record's, whose description says what the collection is.
	fn request(
		&self,
		collection: &Nsid,
		fields: Option<&ValueSchema>,
	) -> Option<PermissionRequest> {
		let decl = self.collections.get(collection)?;
		PermissionRequest {
			package: self.package.clone(),
			collection: collection.clone(),
			from: decl.from?,
			permissions: decl.permissions.clone(),
			description: match fields {
				Some(ValueSchema::Struct(schema)) => schema.description.clone(),
				_ => None,
			},
			answer: PermissionAnswer::Refuse,
		}
		.xsome()
	}

	/// The seed at `path` of `linked`, read once per content id.
	async fn seed(
		entity: &AsyncEntity,
		linked: &LinkedPackage,
		path: &DocPath,
	) -> Result<Seed> {
		let path = path.resolve(linked.package().entry())?;
		let cid = linked
			.package()
			.files()
			.0
			.get(&path)
			.ok_or_else(|| {
				bevyhow!("the seed `{path}` is no file of its package")
			})?
			.cid
			.to_string()
			.xmap(SmolStr::from);
		let world = entity.world();
		let cached = world
			.with({
				let cid = cid.clone();
				move |world: &mut World| {
					world
						.get_resource_or_init::<SeedCache>()
						.0
						.get(&cid)
						.cloned()
				}
			})
			.await;
		if let Some(seed) = cached {
			return seed.xok();
		}
		let bytes = linked.store().get(&path).await?;
		let media = path.media_type().unwrap_or(MediaType::Json);
		let seed = Seed::new(
			cid.clone(),
			MediaBytes::new(media, bytes).deserialize::<Value>()?,
		)?;
		world
			.with({
				let seed = seed.clone();
				move |world: &mut World| {
					world
						.get_resource_or_init::<SeedCache>()
						.0
						.insert(cid, seed);
				}
			})
			.await;
		seed.xok()
	}

	/// The declaration of `collection`, refused by name where nothing
	/// declares it.
	fn decl(&self, collection: &Nsid) -> Result<&CollectionDecl> {
		self.collections.get(collection).ok_or_else(|| {
			bevyhow!(
				"`{collection}` is a collection the package's entry does not \
				 declare: add a `<Collection name=\"{collection}\">`"
			)
		})
	}

	/// The fields a record of `collection` is read by, each declared one's
	/// own or, for a collection another defined, its fetched lexicon's, given
	/// to the records so they validate it: a record of a collection whose
	/// fields cannot be resolved is `unresolved`.
	pub(super) async fn fields(
		&mut self,
		entity: &AsyncEntity,
		id: &RecordId,
		collection: &Nsid,
	) -> Result<ValueSchema, RecordFailure> {
		let owner = self
			.collections
			.get(collection)
			.map(|decl| decl.owner)
			.unwrap_or_default();
		let unresolved = |err: BevyError| {
			RecordFailure::new(
				id.clone(),
				owner,
				RecordFailureKind::Unresolved,
				err,
			)
		};
		let decl = self.decl(collection).map_err(unresolved)?;
		if let Some(fields) = &decl.fields {
			return fields.clone().xok();
		}
		let lexicons = entity
			.world()
			.with(|world: &mut World| {
				world.get_resource_or_init::<CollectionLexicons>().clone()
			})
			.await;
		let fields = lexicons
			.record_schema(collection)
			.await
			.map_err(unresolved)?;
		self.records = self
			.records
			.clone()
			.with_fields(collection, fields.clone())
			.map_err(unresolved)?;
		fields.xok()
	}
}

/// Places each named [`Record`] that lands: completed from its collection's
/// defaults, laid over what is stored of it, and kept through [`Records`]
/// as it is edited ([`LayeredRecord`]).
pub(crate) struct NamedRecords;

impl NamedRecords {
	/// Place every named record that landed since the last run.
	pub(crate) fn place_added(
		added: Populated<
			(Entity, &Record),
			(Added<Record>, Without<LayeredRecord>),
		>,
		mut commands: Commands,
	) {
		for (entity, id) in
			added
				.iter()
				.filter_map(|(entity, record)| match &record.id {
					Some(id @ RecordId::Named { .. }) => {
						Some((entity, id.clone()))
					}
					_ => None,
				}) {
			commands.queue(move |world: &mut World| {
				let Ok(mut entity) = world.get_entity_mut(entity) else {
					return;
				};
				entity.run_async_local(
					async move |entity: AsyncEntity| -> Result {
						Self::place(&entity, id).await
					},
				);
			});
		}
	}

	/// Resolve the record `id` on `entity` and land it, or mark it failed.
	pub(super) async fn place(entity: &AsyncEntity, id: RecordId) -> Result {
		let RecordId::Named { collection, key } = &id else {
			return OK;
		};
		let mut resolved = PackageCollections::of(entity).await?;
		resolved.decl(collection)?.check_key(key)?;
		let fields = resolved.fields(entity, &id, collection).await;
		if let Ok(fields) = &fields {
			super::record_params::RecordParamsBinder::seed(
				entity,
				&resolved.records,
				&id,
				fields,
			)
			.await?;
		}
		// its first paint holds its fields' defaults while the store answers,
		// shown to its bindings, where `land` lays its read over them silently
		if let Ok(fields) = &fields {
			let default = fields.default_value();
			entity
				.with_world(move |world, entity| {
					Self::keep_default(world, entity, default);
					if let Some(mut record) = world.get_mut::<Record>(entity) {
						record.set_changed();
					}
				})
				.await?;
		}
		let read = async {
			let default = fields.clone()?.default_value();
			let stored = resolved.records.stored(&id).await?;
			let read = resolved
				.records
				.complete(&id, default.clone(), stored.clone())
				.await?;
			let drafted = resolved.records.is_drafted(&id).await?;
			Ok::<_, RecordFailure>((default, stored, read, drafted))
		}
		.await;
		let request = match &read {
			Err(failure) if failure.kind == RecordFailureKind::Unauthorized => {
				resolved.request(collection, fields.as_ref().ok())
			}
			_ => None,
		};
		// a failed record reads its default where its fields give one
		let failed_default =
			fields.as_ref().ok().map(ValueSchema::default_value);
		let records = resolved.records;
		entity
			.with_world(move |world, entity| match read {
				Ok((default, stored, read, drafted)) => {
					if let Ok(mut entity_mut) = world.get_entity_mut(entity) {
						entity_mut.remove::<PermissionRequest>();
					}
					Self::land(
						world, entity, id, records, default, stored, read,
					);
					LayeredRecord::mark_unsaved(world, entity, drafted);
				}
				Err(failure) => {
					if let Some(default) = failed_default {
						Self::keep_default(world, entity, default);
					}
					if let Some(request) = request {
						Self::ask(world, entity, request);
					}
					LayeredRecord::fail(world, entity, failure)
				}
			})
			.await
	}

	/// Ask for `request` on `entity`: prompted for where the user has a home
	/// to keep the answer in, else refused.
	fn ask(world: &mut World, entity: Entity, mut request: PermissionRequest) {
		request.answer = match world
			.with_state::<NearestTablesQuery<HomeTableStore>, _>(|homes| {
				homes.designated(entity)
			})
			.is_some_and(|home| home.is_ok())
		{
			true => PermissionAnswer::Prompt,
			false => PermissionAnswer::Refuse,
		};
		if let Ok(mut entity_mut) = world.get_entity_mut(entity) {
			entity_mut.insert(request);
		}
	}

	/// Keep the fields' `default` as the record on `entity` reads where
	/// nobody wrote, over what it held before its first read, its scene's
	/// value and each binding's `=init`, which are defaults too and never its
	/// user's edit: an init fills a field its fields leave absent, whichever
	/// lands first, and the record reads the whole, as a failed or absent
	/// record does.
	fn keep_default(world: &mut World, entity: Entity, default: Value) {
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};
		let prior = match entity_mut.get::<RecordDefault>() {
			Some(prior) => Some(prior.0.clone()),
			None => entity_mut
				.get::<Record>()
				.map(|record| record.value.clone()),
		}
		.filter(|prior| !prior.is_null());
		let kept = match prior.clone() {
			Some(mut prior) => {
				prior.merge(default);
				prior
			}
			None => default,
		};
		if let Some(mut record) = entity_mut.get_mut::<Record>() {
			// only what was set over the prior default stays set
			let set = match &prior {
				Some(prior) => record.value.diff(prior),
				None => None,
			};
			let mut value = kept.clone();
			if let Some(set) = set {
				value.merge(set);
			}
			record.bypass_change_detection().value = value;
		}
		entity_mut.insert(RecordDefault(kept));
	}

	/// Lay `read` over `default` on `entity`'s record, and keep it through
	/// `records` from now on, `stored` its row as written.
	fn land(
		world: &mut World,
		entity: Entity,
		id: RecordId,
		records: Records,
		default: Value,
		stored: Option<Value>,
		read: Value,
	) {
		// what it held before its read is its default, no edit of it
		Self::keep_default(world, entity, default);
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};
		entity_mut.insert(LayeredRecord::named(records, stored));
		LayeredRecord::load(world, entity, &id, Some(read));
	}
}

impl CollectionRows {
	/// List every [`CollectionRows`] that landed since the last run.
	pub(crate) fn list_added(
		added: Populated<Entity, Added<CollectionRows>>,
		mut commands: Commands,
	) {
		for entity in added.iter() {
			commands.queue(move |world: &mut World| Self::list(world, entity));
		}
	}

	/// List the collection `entity` holds again, reconciling its rows.
	pub(super) fn list(world: &mut World, entity: Entity) {
		let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
			return;
		};
		entity_mut.run_async_local(
			async move |entity: AsyncEntity| -> Result {
				let collection = entity
					.get(|rows: &CollectionRows| rows.collection.clone())
					.await?;
				let mut resolved = PackageCollections::of(&entity).await?;
				let all = RecordId::named(collection.clone(), Rkey::SELF);
				let fields =
					resolved.fields(&entity, &all, &collection).await?;
				let listed = match resolved.records.list(&collection).await {
					Ok(listed) => listed,
					// a collection the user has not shared asks, never raises
					Err(failure)
						if failure.kind == RecordFailureKind::Unauthorized =>
					{
						let request =
							resolved.request(&collection, Some(&fields));
						return entity
							.with_world(move |world, entity| {
								if let Some(request) = request {
									NamedRecords::ask(world, entity, request);
								}
								LayeredRecord::fail(world, entity, failure);
							})
							.await;
					}
					Err(failure) => return Err(failure.into()),
				};
				let default = fields.default_value();
				entity
					.with_world(move |world, entity| {
						RecordFailures::clear(world, entity, &all);
						if let Ok(mut entity_mut) = world.get_entity_mut(entity)
						{
							entity_mut.remove::<PermissionRequest>();
						}
						Self::reconcile(
							world,
							entity,
							&collection,
							default,
							listed,
						)
					})
					.await?
			},
		);
	}

	/// Keep the rows whose key is still listed, despawn the rest, and clone
	/// a row for each key new to the list, its record its default laid under
	/// what is listed, the default alone for a record that failed, which its
	/// placement marks.
	fn reconcile(
		world: &mut World,
		entity: Entity,
		collection: &Nsid,
		default: Value,
		listed: Vec<(Rkey, Result<Value, RecordFailure>)>,
	) -> Result {
		let children = world
			.get::<Children>(entity)
			.map(|children| children.iter().collect::<Vec<_>>())
			.unwrap_or_default();
		let prefab = world
			.query_filtered::<(), (With<Prefab>, Allow<Held>)>()
			.xmap(|mut prefabs| {
				children
					.iter()
					.copied()
					.find(|child| prefabs.get(world, *child).is_ok())
			})
			.ok_or_else(|| {
				bevyhow!(
					"the list of `{collection}` holds no `<template>` for its \
					 rows"
				)
			})?;
		let existing = children
			.iter()
			.filter_map(|child| {
				world
					.get::<CollectionRow>(*child)
					.map(|row| (row.0.clone(), *child))
			})
			.collect::<Vec<_>>();
		for (key, row) in &existing {
			if !listed.iter().any(|(listed, _)| listed == key) {
				world.entity_mut(*row).despawn();
			}
		}
		for (key, value) in listed {
			if existing.iter().any(|(existing, _)| *existing == key) {
				continue;
			}
			let mut record = default.clone();
			if let Ok(value) = value {
				record.merge(value);
			}
			Prefab::clone_content_under(
				world,
				prefab,
				entity,
				(
					ReactiveChild,
					Derived,
					CollectionRow(key.clone()),
					Record {
						id: Some(RecordId::named(collection.clone(), key)),
						value: record,
						author: None,
					},
					// what it reads where nobody wrote, never what is listed
					RecordDefault(default.clone()),
				),
			)?;
		}
		OK
	}

	/// List again every [`CollectionRows`] of `collection`.
	pub(super) fn list_all(world: &mut World, collection: &Nsid) {
		let lists = world
			.query_once::<(Entity, &CollectionRows)>()
			.into_iter()
			.filter(|(_, rows)| rows.collection == *collection)
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		for list in lists {
			Self::list(world, list);
		}
	}

	/// Create the record a [`CreateRecord`] asks for, then list its
	/// collection again.
	pub(crate) fn create(ev: On<CreateRecord>, mut commands: Commands) {
		let CreateRecord {
			entity,
			collection,
			value,
		} = ev.event().clone();
		commands.queue(move |world: &mut World| {
			let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
				return;
			};
			entity_mut.run_async_local(
				async move |entity: AsyncEntity| -> Result {
					let mut resolved = PackageCollections::of(&entity).await?;
					let id = RecordId::named(
						collection.clone(),
						resolved.decl(&collection)?.mint_key(),
					);
					let fields =
						resolved.fields(&entity, &id, &collection).await?;
					Self::assert_required(&collection, &fields, &value)?;
					let mut record = fields.default_value();
					record.merge(value);
					resolved.records.put(&id, record).await?;
					entity
						.world()
						.with(move |world: &mut World| {
							Self::list_all(world, &collection)
						})
						.await;
					OK
				},
			);
		});
	}

	/// Refuse a create of `collection` whose `value` omits a field its
	/// `fields` require, naming it: a required field is never stored as its
	/// kind's zero.
	fn assert_required(
		collection: &Nsid,
		fields: &ValueSchema,
		value: &Value,
	) -> Result {
		let ValueSchema::Struct(schema) = fields else {
			return OK;
		};
		match schema
			.fields
			.iter()
			.find(|field| field.required && value.get(&field.key).is_none())
		{
			Some(field) => bevybail!(
				"a record of `{collection}` is created without its required \
				 field `{}`",
				field.key
			),
			None => OK,
		}
	}

	/// Delete the named record a [`DeleteRecord`] reaches, then list its
	/// collection again, which despawns its row.
	pub(crate) fn delete(
		ev: On<DeleteRecord>,
		records: AncestorQuery<&Record>,
		mut commands: Commands,
	) -> Result {
		let id = records.get(ev.entity)?.id.clone();
		let Some(id @ RecordId::Named { .. }) = id else {
			bevybail!(
				"entity {} is bound to no named record, the only kind \
				 `delete_record` removes",
				ev.entity
			);
		};
		let entity = ev.entity;
		commands.queue(move |world: &mut World| {
			let Ok(mut entity_mut) = world.get_entity_mut(entity) else {
				return;
			};
			entity_mut.run_async_local(
				async move |entity: AsyncEntity| -> Result {
					let resolved = PackageCollections::of(&entity).await?;
					resolved.records.remove(&id).await?;
					let RecordId::Named { collection, .. } = id else {
						return OK;
					};
					entity
						.world()
						.with(move |world: &mut World| {
							Self::list_all(world, &collection)
						})
						.await;
					OK
				},
			);
		});
		OK
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use super::super::inline_record::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The todos collection declared, seeded and listed.
	const ENTRY: &str = r#"<main>
	<Collection name="org.beet.beetmania.todo" key="tid" seed="seeds/todos.json">
		<StringField name="title"/>
		<BoolField name="done"/>
	</Collection>
	<ul bx:for="$collection:org.beet.beetmania.todo"><li>{$record:title}</li></ul>
</main>"#;

	/// The todos collection.
	const TODO: &str = "org.beet.beetmania.todo";

	/// The one todo every user starts with.
	const PLANT: &str = "3lf2a7kq3xc2a";

	fn documents(seed: &str) -> [(&'static str, String); 2] {
		[
			("main.bsx", ENTRY.to_string()),
			(
				"seeds/todos.json",
				format!(
					r#"{{"{PLANT}": {{"title": "{seed}", "done": false}}}}"#
				),
			),
		]
	}

	async fn boot_todos(seed: &str, device: &Device) -> World {
		let documents = documents(seed);
		let documents = documents
			.iter()
			.map(|(path, text)| (*path, text.as_str()))
			.collect::<Vec<_>>();
		boot(&documents, device).await
	}

	/// Each row's key and record, in key order.
	fn rows(world: &mut World) -> Vec<(String, Value)> {
		let mut rows = world
			.query_once::<(&CollectionRow, &Record)>()
			.into_iter()
			.map(|(row, record)| (row.0.to_string(), record.value.clone()))
			.collect::<Vec<_>>();
		rows.sort_by(|(a, _), (b, _)| a.cmp(b));
		rows
	}

	fn list(world: &mut World) -> Entity {
		world.query_once::<(Entity, &CollectionRows)>()[0].0
	}

	/// Every todo stored on the device, by key.
	async fn stored(device: &Device) -> Vec<String> {
		TableStore::new(device.0.clone())
			.scan(TODO, default())
			.await
			.unwrap()
			.rows
			.into_iter()
			.map(|row| row.into_parts().0.to_string())
			.collect()
	}

	/// The seed shows before any write and nothing is stored by it; a
	/// created todo copies it once, a tick is stored, and both are listed
	/// across a reload.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn todos_are_created_ticked_and_listed_across_a_reload() {
		let device = Device::default();
		let mut world = boot_todos("plant", &device).await;
		rows(&mut world).xpect_eq(vec![(
			PLANT.into(),
			value!({ "title": "plant", "done": false }),
		)]);
		stored(&device).await.xpect_empty();

		let list = list(&mut world);
		world.entity_mut(list).trigger(|entity| CreateRecord {
			entity,
			collection: Nsid::parse(TODO).unwrap(),
			value: value!({ "title": "water" }),
		});
		settle(&mut world).await;
		let listed = rows(&mut world);
		listed.len().xpect_eq(2);
		listed[1]
			.1
			.clone()
			.xpect_eq(value!({ "title": "water", "done": false }));
		stored(&device).await.len().xpect_eq(2);

		// tick the seed's todo
		let plant = world
			.query_once::<(Entity, &CollectionRow)>()
			.into_iter()
			.find(|(_, row)| row.0.as_str() == PLANT)
			.unwrap()
			.0;
		world
			.get_mut::<Record>(plant)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("done")], true)
			.unwrap();
		settle(&mut world).await;

		let mut world = boot_todos("plant", &device).await;
		let listed = rows(&mut world);
		listed[0]
			.1
			.clone()
			.xpect_eq(value!({ "title": "plant", "done": true }));
		listed[1]
			.1
			.clone()
			.xpect_eq(value!({ "title": "water", "done": false }));
	}

	/// The todo `key` of `device`'s store.
	fn todo(key: &str) -> RecordId {
		RecordId::named(Nsid::parse(TODO).unwrap(), Rkey::parse(key).unwrap())
	}

	/// Store `value` as the record `id` on `device` with no fields to check
	/// it, as an older release or a hand edit wrote it.
	async fn plant(device: &Device, id: &RecordId, value: Value) {
		user_records(device, id).put(id, value).await.unwrap();
	}

	/// The record `id` as `device` stores it, its wire form.
	async fn row(device: &Device, id: &RecordId) -> Option<Value> {
		user_records(device, id).row(id).await.unwrap()
	}

	/// The user's records of `device`, declaring the collection of `id`.
	fn user_records(device: &Device, id: &RecordId) -> Records {
		let RecordId::Named { collection, .. } = id else {
			panic!("{id} names no collection");
		};
		Records::user(TableStore::new(device.0.clone()))
			.with_collection(collection.clone(), Owner::User)
	}

	/// The entity of the row keyed `key`.
	fn row_entity(world: &mut World, key: &str) -> Entity {
		world
			.query_once::<(Entity, &CollectionRow)>()
			.into_iter()
			.find(|(_, row)| row.0.as_str() == key)
			.unwrap()
			.0
	}

	/// A stored todo its fields refuse is shown as its default and marked,
	/// its bytes exported as written and untouched across a reload, and gone
	/// by its reset.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_invalid_todo_is_marked_kept_and_reset() {
		let device = Device::default();
		plant(
			&device,
			&todo(PLANT),
			value!({ "title": "plant", "done": "yes" }),
		)
		.await;
		let planted = row(&device, &todo(PLANT)).await;
		let mut world = boot_todos("plant", &device).await;
		rows(&mut world).xpect_eq(vec![(
			PLANT.into(),
			value!({ "title": "", "done": false }),
		)]);
		let entity = row_entity(&mut world, PLANT);
		let failure = world.get::<RecordFailure>(entity).unwrap().clone();
		failure.kind.xpect_eq(RecordFailureKind::Invalid);
		failure.message.as_str().xpect_contains("done");
		RaisedErrors::take();

		let (reply, exported) = EventReply::new();
		world.entity_mut(entity).trigger(|entity| ExportRecord {
			entity,
			reply: reply.clone(),
		});
		settle(&mut world).await;
		let exported = exported.wait().await.unwrap();
		exported.get("row").cloned().xpect_eq(planted.clone());
		exported
			.get("failure")
			.and_then(|failure| failure.get("kind"))
			.cloned()
			.xpect_eq(Some(Value::str("invalid")));

		let mut world = boot_todos("plant", &device).await;
		let entity = row_entity(&mut world, PLANT);
		world.get::<RecordFailure>(entity).xpect_some();
		row(&device, &todo(PLANT)).await.xpect_eq(planted);
		RaisedErrors::take();

		world
			.entity_mut(entity)
			.trigger(|entity| ResetRecord { entity });
		settle(&mut world).await;
		rows(&mut world).xpect_empty();
		stored(&device).await.xpect_empty();
	}

	/// A logo design stored by an older release, its reach a length where
	/// the fields now choose, is marked, never rewritten across a reload.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_older_releases_design_is_marked_and_kept() {
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.logo" key="tid" fields="design/Logo.bsx"/>
	<ul bx:for="$collection:org.beet.beetmania.logo"><li>{$record:beets.chamfer}</li></ul>
</main>"#;
		let documents = [
			("main.bsx", entry),
			(
				"design/Logo.bsx",
				include_str!("../../../../site/design/Logo.bsx"),
			),
			(
				"design/LogoPart.bsx",
				include_str!("../../../../site/design/LogoPart.bsx"),
			),
		];
		let design = RecordId::named(
			Nsid::parse("org.beet.beetmania.logo").unwrap(),
			Rkey::parse(PLANT).unwrap(),
		);
		let device = Device::default();
		plant(
			&device,
			&design,
			value!({ "beets": { "chamfer": 0.3, "identical": false, "reach": 0.39 } }),
		)
		.await;
		let planted = row(&device, &design).await;
		for _ in 0..2 {
			let mut world = boot(&documents, &device).await;
			let entity = row_entity(&mut world, PLANT);
			let failure = world.get::<RecordFailure>(entity).unwrap().clone();
			failure.kind.xpect_eq(RecordFailureKind::Invalid);
			failure.message.as_str().xpect_contains("reach");
			RaisedErrors::take();
			row(&device, &design).await.xpect_eq(planted.clone());
		}
	}

	/// A stored card drives the instances its record is passed to, whole,
	/// a scalar field and a list field: its fields' defaults until the store
	/// answers, then as stored, following a live edit, which is
	/// stored and read back by the next boot.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_stored_record_drives_an_instance() {
		let documents = [
			(
				"main.bsx",
				r#"<main>
	<Collection name="org.beet.beetmania.card" key="literal:self" fields="widgets/Card.bsx"/>
	<section {Record{id:"org.beet.beetmania.card"}}>
		<Instance document="widgets/Card.bsx" props=$record/>
		<Instance document="widgets/Badge.bsx" props=$record:title/>
		<Instance document="widgets/Tags.bsx" props=$record:tags/>
	</section>
</main>"#,
			),
			(
				"widgets/Card.bsx",
				r#"<StringField name="title" default="untitled"/>
<ListField name="tags"><StringField/></ListField>
<p>card {$prop:title}</p>"#,
			),
			(
				"widgets/Badge.bsx",
				r#"<StringField default="new"/><span>badge {$prop}</span>"#,
			),
			(
				"widgets/Tags.bsx",
				r#"<ListField><StringField/></ListField><ul bx:for="$prop"><li>{$prop}</li></ul>"#,
			),
		];
		let card = RecordId::parse("org.beet.beetmania.card").unwrap();
		let shown = |world: &mut World| {
			let main = world
				.query_once::<(Entity, &Element)>()
				.into_iter()
				.find(|(_, element)| element.tag() == "main")
				.unwrap()
				.0;
			super::super::instance::test::outline(world, main)
		};
		let device = Device::default();
		plant(
			&device,
			&card,
			value!({ "title": "beets", "tags": ["red", "gold"] }),
		)
		.await;
		let slow = FaultyTableStore::new(device.0.clone());
		let held = slow.hold();
		let mut world = unsettled(
			&documents,
			(UserTableStore, TableStore::new(slow.clone())),
		)
		.await
		.unwrap();
		for _ in 0..3 {
			world.update_local();
		}
		// nothing read yet, the record holding its fields' defaults
		shown(&mut world)
			.xpect_contains("card untitled")
			.xpect_contains("badge untitled")
			.xnot()
			.xpect_contains("<li>red");
		drop(held);
		settle(&mut world).await;
		shown(&mut world)
			.xpect_contains("card beets")
			.xpect_contains("badge beets")
			.xpect_contains("<li>red</li><li>gold</li>");

		let holder = world
			.query_once::<(Entity, &Element, &Record)>()
			.into_iter()
			.find(|(_, element, _)| element.tag() == "section")
			.unwrap()
			.0;
		world.get_mut::<Record>(holder).unwrap().value =
			value!({ "title": "carrots", "tags": ["red"] });
		settle(&mut world).await;
		shown(&mut world)
			.xpect_contains("card carrots")
			.xpect_contains("badge carrots")
			.xpect_contains("<li>red</li></ul>");
		row(&device, &card)
			.await
			.unwrap()
			.get("title")
			.cloned()
			.xpect_eq(Some(Value::str("carrots")));

		let mut world = boot(&documents, &device).await;
		shown(&mut world)
			.xpect_contains("card carrots")
			.xpect_contains("<li>red</li></ul>");
	}

	/// A stored key the fields no longer declare is hidden on read and kept
	/// through a write, and a field they added reads its default with
	/// nothing written.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_removed_fields_key_survives_a_write() {
		let device = Device::default();
		plant(
			&device,
			&todo(PLANT),
			value!({ "title": "plant", "due": 3 }),
		)
		.await;
		let mut world = boot_todos("plant", &device).await;
		rows(&mut world).xpect_eq(vec![(
			PLANT.into(),
			value!({ "title": "plant", "done": false }),
		)]);
		row(&device, &todo(PLANT))
			.await
			.unwrap()
			.get("done")
			.xpect_none();
		let entity = row_entity(&mut world, PLANT);
		world
			.get_mut::<Record>(entity)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("done")], true)
			.unwrap();
		settle(&mut world).await;
		let written = row(&device, &todo(PLANT)).await.unwrap();
		written.get("due").cloned().xpect_eq(Some(Value::Uint(3)));
		written
			.get("done")
			.cloned()
			.xpect_eq(Some(Value::Bool(true)));
	}

	/// A create omitting a field its collection requires is refused naming
	/// it, nothing stored.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_create_omitting_a_required_field_is_refused() {
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.todo" key="tid">
		<StringField name="title" required/>
	</Collection>
	<ul bx:for="$collection:org.beet.beetmania.todo"><li>{$record:title}</li></ul>
</main>"#;
		let device = Device::default();
		let mut world = boot(&[("main.bsx", entry)], &device).await;
		let list = list(&mut world);
		world.entity_mut(list).trigger(|entity| CreateRecord {
			entity,
			collection: Nsid::parse(TODO).unwrap(),
			value: value!({}),
		});
		settle(&mut world).await;
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("required field `title`");
		stored(&device).await.xpect_empty();
	}

	/// An author's changed seed reaches a device never written and not one
	/// written, and a collection emptied stays empty.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_changed_seed_reaches_who_never_wrote() {
		let (written, never) = (Device::default(), Device::default());
		let mut world = boot_todos("plant", &written).await;
		let row = world.query_once::<(Entity, &CollectionRow)>()[0].0;
		world
			.entity_mut(row)
			.trigger(|entity| DeleteRecord { entity });
		settle(&mut world).await;
		rows(&mut world).xpect_empty();

		let mut world = boot_todos("harvest", &written).await;
		rows(&mut world).xpect_empty();
		let mut world = boot_todos("harvest", &never).await;
		rows(&mut world)[0]
			.1
			.clone()
			.xpect_eq(value!({ "title": "harvest", "done": false }));
	}

	/// A named record bound by its id completes from its collection's
	/// defaults, a counter of the package's refused by name where its
	/// package designates no tables.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn binds_a_named_record() {
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.settings">
		<StringField name="motto" default="beets"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.settings"}}>{$record:motto}</p>
</main>"#;
		let device = Device::default();
		let mut world = boot(&[("main.bsx", entry)], &device).await;
		world
			.query_once::<&Record>()
			.into_iter()
			.find(|record| {
				record.id
					== Some(
						RecordId::parse("org.beet.beetmania.settings").unwrap(),
					)
			})
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "motto": "beets" }));

		let shared = r#"<main>
	<Collection name="org.beet.beetmania.visits" owner="package">
		<CounterField name="count" increment="anyone"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.visits"}}>{$record:count}</p>
</main>"#;
		boot(&[("main.bsx", shared)], &device).await;
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("org.beet.beetmania.visits/self")
			.xpect_contains("`PackageTableStore`");
	}

	/// A collection takes its fields from a document of the package, its
	/// record completing from that document's defaults.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn takes_its_fields_from_a_document() {
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.logo" key="literal:self" fields="design/Logo.bsx"/>
	<p {Record{id:"org.beet.beetmania.logo"}}>{$record:hue}</p>
</main>"#;
		let logo = r#"<StringField name="hue" default="red"/><svg/>"#;
		let device = Device::default();
		let mut world =
			boot(&[("main.bsx", entry), ("design/Logo.bsx", logo)], &device)
				.await;
		world
			.query_once::<(&LayeredRecord, &Record)>()
			.into_iter()
			.map(|(_, record)| record.value.clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![value!({ "hue": "red" })]);
	}

	/// The compile error `entry` and `documents` beside it refuse with,
	/// `None` where they compile.
	async fn refused(
		entry: &str,
		documents: &[(&str, &str)],
	) -> Option<String> {
		let documents = [&[("main.bsx", entry)][..], documents].concat();
		try_boot(&documents, ())
			.await
			.err()
			.map(|err| err.to_string())
	}

	/// A binding's `=init` is its record's default and never its user's
	/// edit: what is stored reads over it, a declared field's own default
	/// over it too, and a visit storing nothing writes nothing.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_bindings_init_is_no_edit() {
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.todo"><StringField name="title"/></Collection>
	<p {Record{id:"org.beet.beetmania.todo"}}>{$record:title="untitled"}</p>
</main>"#;
		let title = |world: &mut World| {
			world.query_once::<&Record>()[0]
				.read_field::<String>(&FieldPath::parse("title"))
				.unwrap()
		};
		let device = Device::default();
		plant(&device, &todo("self"), value!({ "title": "water" })).await;
		let mut world = boot(&[("main.bsx", entry)], &device).await;
		title(&mut world).xpect_eq("water");
		row(&device, &todo("self"))
			.await
			.unwrap()
			.xpect_eq(value!({ "$type": TODO, "title": "water" }));

		// a field its fields declare reads their default over the init
		let device = Device::default();
		let mut world = boot(&[("main.bsx", entry)], &device).await;
		title(&mut world).xpect_eq("");
		stored(&device).await.xpect_empty();
	}

	/// What a declaration refuses at compile.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn refuses_a_bad_declaration() {
		let todos = r#"<Collection name="org.beet.beetmania.todo"><StringField name="title"/></Collection>"#;
		refused(
			&format!(r#"<main><Instance document="./Other"/></main>"#),
			&[("Other.bsx", &format!("<main>{todos}</main>"))],
		)
		.await
		.unwrap()
		.xpect_contains("declared in the entry");
		refused(&format!("<main>{todos}{todos}</main>"), &[])
			.await
			.unwrap()
			.xpect_contains("declared twice");
		refused(
			r#"<main><Collection name="app.bsky.actor.profile" from="public"><StringField name="title"/></Collection></main>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("declares none");
		refused(
			r#"<main><Collection name="org.beet.beetmania.todo" read="anyone"><StringField name="title"/></Collection></main>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("takes no grant");
		refused(
			r#"<main><Collection name="org.beet.beetmania.visits" owner="package"><CounterField name="count" set="anyone"/></Collection></main>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("takes no `set`");
		refused(
			r#"<main><AtprotoAccount handle="beetmania.beet.org" did="did:plc:7bxw2ljdoqcny4rio7oiqsru"/>
				<Collection name="org.beet.beetlover.todo"><StringField name="title"/></Collection></main>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("outside the package's authority")
		.xpect_contains("`org.beet.beetmania`");
		refused(
			r#"<main><Collection name="org.beet.beetmania.todo" fields="Todo.bsx"><StringField name="title"/></Collection></main>"#,
			&[("Todo.bsx", r#"<StringField name="title"/>"#)],
		)
		.await
		.unwrap()
		.xpect_contains("declares none of its own");
		refused(
			r#"<main><Collection name="org.beet.beetmania.todo" fields="Todo.bsx"/></main>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("`Todo.bsx` names no file of the package");
		refused(
			r#"<main><Collection name="org.beet.beetmania.todo" seed="seeds/todos.json"><BoolField name="done"/></Collection></main>"#,
			&[("seeds/todos.json", r#"{"3lf2a7kq3xc2a": {"done": "yes"}}"#)],
		)
		.await
		.unwrap()
		.xpect_contains("which its fields refuse");
	}

	/// What a declaration of a collection of the user's refuses at compile.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn refuses_a_bad_permission() {
		for (entry, refusal) in [
			(
				r#"<Collection name="org.beet.beetmania.todo" permissions=["repo:org.beet.beetmania.todo"]><StringField name="title"/></Collection>"#,
				"requests no `permissions`",
			),
			(
				r#"<Collection name="org.beet.profile" from="home" read="anyone"/>"#,
				"authorizes the package's `permissions`",
			),
			(
				r#"<Collection name="org.beet.profile" from="home" owner="package"/>"#,
				"never `owner=\"package\"`",
			),
			(
				r#"<Collection name="org.beet.authorization" from="home"/>"#,
				"never requested",
			),
			(
				r#"<Collection name="org.beet.profile" from="home" permissions=["repo:org.beet.profile"]/>"#,
				"is not for `org.beet.profile` in the user's home",
			),
			(
				r#"<Collection name="org.beet.profile" from="home" permissions=["space:org.beet.space.home?collection=org.beet.profile&action=set"]/>"#,
				"`set` is no action",
			),
		] {
			refused(&format!("<main>{entry}</main>"), &[])
				.await
				.unwrap()
				.xpect_contains(refusal);
		}
	}

	/// The permissions a collection of the user's requests are hoisted, a
	/// home collection's `read` where it names none.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn hoists_what_a_collection_requests() {
		let entry = r#"<main>
	<Collection name="app.bsky.actor.profile" from="public"/>
	<Collection name="org.beet.profile" from="home"/>
	<Collection name="org.beet.diary" from="home" permissions=["space:org.beet.space.home?collection=org.beet.diary&action=read&action=update"]/>
</main>"#;
		let mut world = try_boot(&[("main.bsx", entry)], ()).await.unwrap();
		let linked = world.query_once::<&LinkedPackage>()[0].clone();
		let collections = linked.package().body().get::<Collections>().unwrap();
		let requested = |name: &str| {
			collections
				.get(&Nsid::parse(name).unwrap())
				.unwrap()
				.permissions
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
		};
		requested("app.bsky.actor.profile").xpect_empty();
		requested("org.beet.profile").xpect_eq(vec![
			"space:org.beet.space.home?collection=org.beet.profile&action=read"
				.to_string(),
		]);
		requested("org.beet.diary").xpect_eq(vec![
			"space:org.beet.space.home?collection=org.beet.diary&action=read&action=update"
				.to_string(),
		]);
	}

	/// Grants are parsed and stored on the package record, an ungranted verb
	/// read back as `nobody`.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn stores_the_grants() {
		let entry = r#"<main><AtprotoAccount handle="beetmania.beet.org" did="did:plc:7bxw2ljdoqcny4rio7oiqsru"/>
	<Collection name="org.beet.beetmania.chat.post" owner="package"
		read="members" create="members, action:chat/post" set="author">
		<StringField name="text"/>
		<CounterField name="likes" increment="signed-in"/>
	</Collection>
</main>"#;
		let world = try_boot(&[("main.bsx", entry)], ()).await.unwrap();
		let mut world = world;
		let linked = world.query_once::<&LinkedPackage>()[0].clone();
		let collections = linked.package().body().get::<Collections>().unwrap();
		let grants = &collections.0[0].grants;
		grants.read.clone().xpect_eq(vec![Grantee::Members]);
		grants.create.clone().xpect_eq(vec![
			Grantee::Members,
			Grantee::Action(fwd_path!("chat/post")),
		]);
		grants.delete.clone().xpect_eq(vec![Grantee::Nobody]);
		grants.fields["text"]
			.set
			.clone()
			.xpect_eq(Some(vec![Grantee::Author]));
		grants.fields["likes"].clone().xpect_eq(FieldGrants {
			set: None,
			increment: Some(vec![Grantee::SignedIn]),
			decrement: Some(vec![Grantee::Nobody]),
		});
		collections
			.lexicons()
			.unwrap()
			.def("org.beet.beetmania.chat.post")
			.xpect_some();
	}

	/// A collection another app defined is bound through its fetched
	/// lexicon from the user's public repo, and refused by name without one.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn binds_a_foreign_collection_through_its_lexicon() {
		let entry = r#"<main>
	<Collection name="com.example.actor.profile" from="public" key="literal:self"/>
	<p {Record{id:"com.example.actor.profile"}}>{$record:displayName="Ada"}</p>
</main>"#;
		let device = Device::default();
		boot(&[("main.bsx", entry)], &device).await;
		RaisedErrors::take()
			.xfmt_debug()
			.xpect_contains("`com.example.actor.profile` is another's");

		let mut set = LexiconSet::default();
		set.insert_collection(
			&Nsid::parse("com.example.actor.profile").unwrap(),
			"literal:self",
			&ValueSchema::Struct(StructSchema {
				fields: vec![
					NamedFieldSchema::new(
						"displayName",
						ValueSchema::String(default()),
					)
					.optional(),
				],
				..default()
			}),
		)
		.unwrap();
		let lexicons = CollectionLexicons::default().with_lexicon(
			"bafyprofile",
			set.get("com.example.actor.profile").unwrap().clone(),
		);
		// the user's public repo, where a `from="public"` collection lives
		let mut world = unsettled_with(
			&[("main.bsx", entry)],
			(TableStore::new(InMemoryTableStore::new()), PublicTableStore),
			|world| world.insert_resource(lexicons),
		)
		.await
		.unwrap();
		settle(&mut world).await;
		RaisedErrors::take().xpect_empty();
		world.query_once::<&LayeredRecord>().len().xpect_eq(1);
	}
}
