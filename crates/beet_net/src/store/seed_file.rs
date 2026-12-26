//! [`SeedFile`]: a file of the package holding a [`SeedDocument`], read
//! onto its entity as a record laid over it.
//!
//! A seed is its author's: a user's write to the record it lands as is kept
//! in the user's layer ([`Records`], through the scene's inline records),
//! named by the file it patches, and never reaches the file. The file is
//! written by its author alone, a commit ([`SeedFile::commit`]).
//!
//! The file is reached through the [`Blob`] its derived [`BlobPath`] resolves
//! from the nearest ancestor store, so the read keys on `Changed<Blob>`: the
//! store arriving frames after the tree, the store above it being swapped, and
//! an author's edit to the file all land the same way, a read that has not
//! happened yet rather than an error.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use bytes::Bytes;

/// The [`SeedDocument`] at `path` in the nearest ancestor [`BlobStore`], read
/// onto this entity as its [`Record`] and [`DocumentSchema`].
///
/// Authoring one is naming its file:
///
/// ```rsx
/// <SeedFile path="todos.json">
///   <DynamicView/>
/// </SeedFile>
/// ```
///
/// The value is the file's own bytes, read from the store as the package
/// holds the file, a branch's source or a release's blob alike, and never the
/// scene a compile makes of the same file: a json file is a document the
/// compiler also parses, and that scene is for an instance of it, never this
/// read. A file that does not decode, or that its schema refuses, marks the
/// entity with its [`RecordFailure`] (`unreadable`, `invalid`), what was read
/// before it kept and the file never rewritten.
///
/// A seed of a document's fields, ie a design of `design/Logo.bsx` whose
/// schema is `{"Ref": {"Document": "design/Logo.bsx"}}`, lands completed
/// against them once its package has loaded that document's schema
/// ([`SeedFile::complete`]), every absent field its default, so it reads as
/// the document's props do.
///
/// A seed's value is its record's [`RecordDefault`], the record
/// [`AuthoredRecord`] and named by the file ([`record_id`](Self::record_id)),
/// so what a user sets over it is one patch over the file, stored in their
/// layer and read back over it on the next build wherever the file is read,
/// and an author's changed seed reaches every field nobody wrote. Where the package designates no user
/// tables a user's write stays on the entity.
///
/// The document arrives frames after the tree that binds it is built, which is
/// deliberate and is what the widgets are built for: a binding into a document
/// that has not answered syncs nothing, and a form or view reading its schema
/// generates itself the moment it does. A write to the file made elsewhere
/// (another process, another tab on the same store) lands the same way; the
/// entity's own commit is recognized by its stat and never re-read.
/// [`Loading`] marks the entity from spawn until the document lands, so a
/// surface and a settle know the content is still on its way.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[component(on_insert = hook_ext::component_hook(|seed: &SeedFile| BlobPath::derive(&seed.path)))]
#[require(Loading)]
pub struct SeedFile {
	/// The file's path within the nearest ancestor store.
	pub path: FwdPath,
	/// Coalesces the reads: a burst of changes is at most one read in flight
	/// plus one queued behind it, and the queued one reads the latest bytes.
	#[reflect(ignore)]
	read_trigger: CoalescingTrigger,
	/// Coalesces the writes: a burst of commits is at most one write in flight
	/// plus one queued behind it, and the queued one re-reads the document so
	/// it persists the latest state.
	#[reflect(ignore)]
	write_trigger: CoalescingTrigger,
	/// The stat of the bytes this entity last wrote, so the change its own
	/// write raises is recognized and not read back.
	#[reflect(ignore)]
	last_written: LastWritten,
}

/// A seed is read and written by a live world.
#[cfg(feature = "serde")]
impl NeedsRuntime for SeedFile {}

/// The [`BlobStat`] of the bytes a seed's entity last wrote, shared between
/// its write task and its reads.
///
/// Held for the whole of each, since a store announces a write before it
/// answers it: a read never sees bytes whose writing is not yet noted here.
#[derive(Debug, Default, Clone)]
struct LastWritten(Arc<async_lock::Mutex<Option<BlobStat>>>);

impl LastWritten {
	/// The bytes of `blob`, or `None` where this entity last wrote them.
	async fn read(&self, blob: &Blob) -> Result<Option<Bytes>> {
		let written = self.0.lock().await;
		let bytes = blob.get().await?;
		written
			.as_ref()
			.is_none_or(|written| !written.matches(&BlobStat::of(&bytes)))
			.then_some(bytes)
			.xok()
	}

	/// Write `bytes` to `blob` as this entity's own.
	async fn write(&self, blob: &Blob, bytes: Bytes) -> Result {
		let mut written = self.0.lock().await;
		blob.insert(bytes.clone()).await?;
		*written = Some(BlobStat::of(&bytes));
		OK
	}
}

impl SeedFile {
	/// The seed at `path` in the nearest ancestor store.
	pub fn new(path: impl Into<FwdPath>) -> Self {
		Self {
			path: path.into(),
			..default()
		}
	}

	/// The record a seed at `path` of its package lands as, named by the
	/// file itself, its scene's root: what a user sets over it is one patch
	/// over the file, the same wherever the file is read.
	pub fn record_id(path: &FwdPath) -> RecordId {
		RecordId::inline(path.clone().into(), vec![EntityKey::ROOT])
	}

	/// The document the `bytes` of the package's file at `path` hold, every
	/// document its schema names package absolute.
	///
	/// ## Errors
	/// Errors where the bytes are no [`SeedDocument`].
	pub fn decode(
		path: &FwdPath,
		bytes: impl Into<Bytes>,
	) -> Result<SeedDocument> {
		let mut document =
			MediaBytes::new(super::document_media_type(path), bytes)
				.deserialize::<SeedDocument>()?;
		document.schema = document.schema.resolve_documents(path)?;
		document.xok()
	}

	/// Write `document` as the file `blob`, its author's commit: a new file
	/// with `create`, else into the file held.
	///
	/// ## Errors
	/// Errors where a new file is already held, or one written into is not.
	pub async fn write(
		blob: &Blob,
		document: &SeedDocument,
		create: bool,
	) -> Result {
		Self::assert_target(blob, create).await?;
		let (_, bytes) = document
			.to_bytes(super::document_media_type(blob.path()))?
			.take();
		blob.insert(bytes).await
	}

	/// Assert `blob` is held, or with `create` that it is not.
	async fn assert_target(blob: &Blob, create: bool) -> Result {
		let path = blob.path();
		match (create, blob.exists().await?) {
			(true, true) => HttpError::new(
				StatusCode::CONFLICT,
				format!("`{path}` is held: a new file takes a name of its own"),
			)
			.xmap(|err| Err(err.into())),
			(false, false) => HttpError::new(
				StatusCode::NOT_FOUND,
				format!("the package holds no `{path}` to commit into"),
			)
			.xmap(|err| Err(err.into())),
			_ => OK,
		}
	}

	/// Write `entity`'s file as its author's: its [`RecordDefault`] under its
	/// [`DocumentSchema`]. A user's write never comes through here.
	///
	/// ## Errors
	/// Errors where the package no longer holds the file.
	pub async fn commit(entity: AsyncEntity) -> Result {
		let (seed, blob) = entity
			.with(|entity| -> Result<(SeedFile, Blob)> {
				let subject = entity.id();
				(
					entity.get::<SeedFile>().cloned().ok_or_else(|| {
						bevyhow!("{subject} is no seed file to commit")
					})?,
					entity.get::<Blob>().cloned().ok_or_else(|| {
						bevyhow!("{subject}'s seed file has not resolved yet")
					})?,
				)
					.xok()
			})
			.await??;
		Self::assert_target(&blob, false).await?;
		let (trigger, last_written) = (seed.write_trigger, seed.last_written);
		trigger
			.run_flush(async move || {
				write_seed_file(&entity, &blob, &last_written).await
			})
			.await
	}
}

impl SeedFile {
	/// Complete the seed landed on `entity` against its schema, resolved in
	/// `package`, as a record reads: its default and its record each laid
	/// over the fields' defaults, every absent field its default and each
	/// value coerced to its field, so a seed of a document's fields
	/// (`{"Ref": {"Document": "design/Logo.bsx"}}`) reads as the document's
	/// props do ([`DocumentSchema::complete_design`]). A key the fields no
	/// longer declare is kept in the record and read by nothing. A value they
	/// refuse marks the record invalid ([`RecordFailure`]), what was read
	/// kept. A schema still arriving fills nothing, so completing again once
	/// it lands fills the rest.
	pub fn complete(
		world: &mut World,
		entity: Entity,
		package: Option<&PackageKey>,
	) {
		let Ok(entity_ref) = world.get_entity(entity) else {
			return;
		};
		let (Some(seed), Some(schema), Some(default)) = (
			entity_ref.get::<SeedFile>(),
			entity_ref.get::<DocumentSchema>(),
			entity_ref.get::<RecordDefault>(),
		) else {
			return;
		};
		let (path, schema, default) =
			(seed.path.clone(), schema.clone(), default.0.clone());
		let record = entity_ref
			.get::<Record>()
			.map(|record| record.value.clone());
		let schemas = world.get_resource_or_init::<SchemaRegistry>().clone();
		let types = world.resource::<AppTypeRegistry>().clone();
		let types = types.read();
		let mut resolver = SchemaResolver::new(&schemas, &types);
		if let Some(package) = package {
			resolver = resolver.with_package(package);
		}
		let design = format!("`{path}`");
		let uncompleted = default.clone();
		let completed = async_ext::try_block_on(schema.complete_design(
			resolver,
			&design,
			&path,
			Some(default.clone()),
		))
		.flatten()
		.and_then(|default| {
			let record = match record {
				// nothing set over the seed, so completed once
				Some(record) if record == uncompleted => {
					default.clone().xsome()
				}
				Some(record) => {
					async_ext::try_block_on(schema.complete_design(
						resolver,
						&design,
						&path,
						Some(record),
					))
					.flatten()?
					.xsome()
				}
				None => None,
			};
			(default, record).xok()
		});
		drop(types);
		let mut entity = world.entity_mut(entity);
		match completed {
			Ok((completed, record)) => {
				if completed != default {
					entity.insert(RecordDefault(completed));
				}
				if let Some(record) = record
					&& let Some(mut current) = entity.get_mut::<Record>()
					&& current.value != record
				{
					current.value = record;
				}
			}
			Err(error) => {
				entity.insert(RecordFailure::new(
					RecordId::inline(path.into(), vec![EntityKey::ROOT]),
					Owner::Package,
					RecordFailureKind::Invalid,
					error,
				));
			}
		}
	}
}

/// Read each [`SeedFile`] whose [`Blob`] changed out of its store onto its own
/// entity: the blob arriving, re-resolving, or the object changing. The entity
/// is [`Loading`] from its spawn until the first read lands, and again while a
/// later read runs.
pub(crate) fn read_seed_files(
	mut commands: Commands,
	mut async_commands: AsyncCommands,
	registry: Res<SchemaRegistry>,
	blobs: Populated<(Entity, &SeedFile, &Blob), Changed<Blob>>,
) {
	for (entity, seed, blob) in blobs.iter() {
		// the resolver cannot hold a `Res` across an await, so the task carries
		// its own snapshot, which is what validates the arriving document.
		let (snapshot, blob) = (registry.clone(), blob.clone());
		let (trigger, last_written) =
			(seed.read_trigger.clone(), seed.last_written.clone());
		// marked the frame the read is issued, so a surface sees it coming
		commands.entity(entity).insert(Loading::InFlight);
		async_commands
			.entity(entity)
			.queue_async(async move |entity| {
				// `move`: the closure owns what each run borrows, the shape a
				// `Send` task accepts (a borrowing async closure is not)
				let reader = entity.clone();
				let outcome = trigger
					.try_run_flush(async move || {
						read_seed_file(
							&reader,
							snapshot.clone(),
							&blob,
							&last_written,
						)
						.await
					})
					.await;
				// only the task that ran the read clears the mark: a deferred one
				// left it to the read in flight, which re-runs for it
				if !matches!(outcome, Ok(false)) {
					Loading::clear(&entity).await?;
				}
				outcome.map(|_| ())
			});
	}
}

/// The read itself: the object's bytes, the document they hold, and the pair
/// it lands as. Bytes this entity itself last wrote are its own commit
/// surfacing through the store's watcher, and land nothing. A document that
/// does not decode or that its schema refuses marks the entity with its
/// [`RecordFailure`], what it last read kept.
async fn read_seed_file(
	entity: &AsyncEntity,
	snapshot: SchemaRegistry,
	blob: &Blob,
	last_written: &LastWritten,
) -> Result {
	let Some(bytes) = last_written.read(blob).await? else {
		return OK;
	};
	// what it names resolves from its path in its package
	let path = entity
		.with_state::<PackageFilesQuery, _>({
			let blob = blob.clone();
			move |entity, packages| {
				packages
					.get(entity)
					.map(|package| package.path_of(&blob))
					.unwrap_or_else(|_| blob.path().clone())
			}
		})
		.await?;
	let id = SeedFile::record_id(&path);
	let failure = |kind: RecordFailureKind, error: BevyError| {
		RecordFailure::new(id.clone(), Owner::Package, kind, error)
	};
	let read =
		match MediaBytes::new(super::document_media_type(blob.path()), bytes)
			.deserialize::<SeedDocument>()
		{
			Ok(mut document) => match document
				.assert_valid(
					SchemaResolver::default().with_schemas(&snapshot),
					blob.path().as_str(),
				)
				.await
			{
				Ok(()) => Ok(document),
				Err(error) => Err(failure(RecordFailureKind::Invalid, error)),
			},
			Err(error) => Err(failure(RecordFailureKind::Unreadable, error)),
		};
	let mut document = match read {
		Ok(document) => {
			entity.take::<RecordFailure>().await?;
			document
		}
		Err(failure) => {
			entity.insert(failure.clone()).await?;
			// a warning: one file failing is its element's problem, never
			// the runtime's
			return Err(BevyError::from(failure)
				.with_severity(bevy::ecs::error::Severity::Warning));
		}
	};
	document.schema = document.schema.resolve_documents(&path)?;
	entity
		.with(move |mut entity| land_seed(&mut entity, document, id))
		.await?;
	OK
}

/// Land a seed as its record's default, keeping what its user set over the
/// previous one: the first read lands the record `id`, a later one (an
/// author's edit of the file) lays what was set over the new seed.
fn land_seed(
	entity: &mut EntityWorldMut,
	document: SeedDocument,
	id: RecordId,
) {
	let SeedDocument { schema, value } = document;
	let previous = entity.get::<RecordDefault>().cloned();
	match (previous, entity.get_mut::<Record>()) {
		(Some(previous), Some(mut record)) => {
			let set = record.value.diff(&previous.0);
			let mut next = value.clone();
			if let Some(set) = set {
				next.merge(set);
			}
			record.value = next;
		}
		_ => {
			entity.insert((
				Record {
					id: Some(id),
					value: value.clone(),
					author: None,
				},
				AuthoredRecord,
			));
		}
	}
	entity.insert((RecordDefault(value), DocumentSchema::new(schema)));
}

/// One write: the document as it stands *now*, so the retry queued behind an
/// in-flight write persists the latest edit rather than the one that queued it.
async fn write_seed_file(
	entity: &AsyncEntity,
	blob: &Blob,
	last_written: &LastWritten,
) -> Result {
	let subject = blob.path().clone();
	let document = entity
		.with(move |entity| -> Result<SeedDocument> {
			let value = entity
				.get::<RecordDefault>()
				.ok_or_else(|| {
					bevyhow!("`{subject}` holds no document to write")
				})?
				.0
				.clone();
			let schema = entity
				.get::<DocumentSchema>()
				.ok_or_else(|| {
					bevyhow!("`{subject}` declares no schema to write")
				})?
				.schema
				.clone();
			SeedDocument::new(schema, value).xok()
		})
		.await??;
	// the byte-deterministic form a reopen re-saves identically
	let (_, bytes) = document
		.to_bytes(super::document_media_type(blob.path()))?
		.take();
	last_written.write(blob, bytes).await
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// `{ label: String, done: bool }`, a todo list's row.
	fn todo_schema() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("TodoItem".into()),
			description: None,
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new("label", ValueSchema::String(default())),
				NamedFieldSchema::new("done", ValueSchema::Bool(default())),
			],
		})
	}

	/// The list of rows the seed holds.
	fn rows_schema() -> ValueSchema {
		ValueSchema::List(ListSchema {
			item: Box::new(todo_schema()),
			min_items: None,
			max_items: None,
			unique: false,
		})
	}

	/// A store holding the todo list's seed. The concrete [`InMemoryBlobStore`] so spawning it subscribes its watcher, the way
	/// a store declared in markup does.
	async fn todo_store() -> InMemoryBlobStore {
		let inner = InMemoryBlobStore::new();
		let store = BlobStore::new(inner.clone());
		store
			.insert_document(
				&fwd_path!("todos.json"),
				&SeedDocument::new(
					rows_schema(),
					value!([{ "label": "buy milk", "done": false }]),
				),
			)
			.await
			.unwrap();
		inner
	}

	/// An `App` under a store, the seed spawned as an entry authors it.
	async fn todo_app() -> (App, Entity) {
		todo_app_over(todo_store().await).await
	}

	/// [`todo_app`] over `store`.
	async fn todo_app_over(store: impl Bundle) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin, StorePlugin));
		let data = app
			.world_mut()
			.spawn(SeedFile::new(fwd_path!("todos.json")))
			.id();
		app.world_mut().spawn(store).add_child(data);
		app.update_async().await;
		(app, data)
	}

	/// The `App`'s store, for a test writing beside the entity.
	fn store_of(app: &mut App) -> BlobStore {
		app.world_mut()
			.query_once::<&BlobStore>()
			.into_iter()
			.next()
			.cloned()
			.unwrap()
	}

	/// Counts every document landing on an entity after installation.
	#[derive(Default, Resource)]
	struct Loads(usize);

	fn count_loads(app: &mut App) {
		app.init_resource::<Loads>().add_systems(
			Update,
			|loaded: Query<(), Changed<DocumentSchema>>,
			 mut loads: ResMut<Loads>| {
				loads.0 += loaded.iter().count();
			},
		);
		// a fresh system sees everything existing as changed on its first run:
		// absorb that, so the count starts at the documents landing next
		app.update();
		app.world_mut().resource_mut::<Loads>().0 = 0;
	}

	/// A seed lands as the pair every binding resolves against.
	#[beet_core::test]
	async fn a_stored_document_lands_as_a_document() {
		let (app, data) = todo_app().await;
		app.world()
			.get::<Record>(data)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!([{ "label": "buy milk", "done": false }]));
		app.world()
			.get::<DocumentSchema>(data)
			.unwrap()
			.schema
			.clone()
			.xpect_eq(rows_schema());
	}

	/// A settle waits for a seed still arriving, so whatever reads its record
	/// once the settle returns reads the seed, never its absence.
	#[beet_core::test]
	async fn a_settle_waits_for_the_seed() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin, StorePlugin));
		let store = todo_store().await;
		let data = app
			.world_mut()
			.spawn(SeedFile::new(fwd_path!("todos.json")))
			.id();
		app.world_mut().spawn(store).add_child(data);
		app.world_mut()
			.run_async_then(async move |world| -> Result<Option<Value>> {
				TemplatePending::settle_before(&world, Duration::from_secs(5))
					.await?;
				world
					.with(move |world: &mut World| {
						world
							.get::<Record>(data)
							.map(|record| record.value.clone())
					})
					.await
					.xok()
			})
			.await
			.unwrap()
			.xpect_eq(Some(value!([{ "label": "buy milk", "done": false }])));
	}

	/// The value of the file at `path` as its store holds it now, unchecked.
	async fn stored(app: &mut App, path: FwdPath) -> Value {
		MediaBytes::new(
			MediaType::Json,
			store_of(app).get(&path).await.unwrap(),
		)
		.deserialize::<SeedDocument>()
		.unwrap()
		.value
	}

	/// A user's edit is a record laid over the seed, and never reaches its
	/// file, while a commit, the author's, writes the seed it is laid over.
	#[beet_core::test]
	async fn only_a_commit_reaches_the_file() {
		let (mut app, data) = todo_app().await;
		let seeded = value!([{ "label": "buy milk", "done": false }]);
		app.world_mut().get_mut::<Record>(data).unwrap().value =
			value!([{ "label": "buy milk", "done": true }]);
		app.update_async().await;
		stored(&mut app, fwd_path!("todos.json"))
			.await
			.xpect_eq(seeded);

		let committed = value!([{ "label": "buy oat milk", "done": false }]);
		app.world_mut()
			.entity_mut(data)
			.insert(RecordDefault(committed.clone()));
		commit(&mut app, data).await;
		stored(&mut app, fwd_path!("todos.json"))
			.await
			.xpect_eq(committed);
	}

	/// An edit made through another handle on the same store (another process,
	/// another tab) lands on the entity: the object's [`Blob`] is marked
	/// changed and the document is read again.
	#[beet_core::test]
	async fn an_external_write_is_read() {
		let (mut app, data) = todo_app().await;
		count_loads(&mut app);
		store_of(&mut app)
			.insert_document(
				&fwd_path!("todos.json"),
				&SeedDocument::new(rows_schema(), value!([])),
			)
			.await
			.unwrap();
		app.update_async().await;
		app.world().resource::<Loads>().0.xpect_eq(1);
		app.world()
			.get::<Record>(data)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!([]));
	}

	/// A file its schema refuses is marked, what was read before it kept
	/// and the file never rewritten, and a valid edit clears the mark.
	#[beet_core::test]
	async fn a_refused_file_is_marked_and_kept() {
		let (mut app, data) = todo_app().await;
		let refused = SeedDocument::new(
			rows_schema(),
			value!([{ "label": 3, "done": false }]),
		);
		store_of(&mut app)
			.insert_document(&fwd_path!("todos.json"), &refused)
			.await
			.unwrap();
		app.update_async().await;
		app.world()
			.get::<RecordFailure>(data)
			.unwrap()
			.kind
			.xpect_eq(RecordFailureKind::Invalid);
		app.world()
			.get::<Record>(data)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!([{ "label": "buy milk", "done": false }]));
		stored(&mut app, fwd_path!("todos.json"))
			.await
			.xpect_eq(refused.value);
		store_of(&mut app)
			.insert_document(
				&fwd_path!("todos.json"),
				&SeedDocument::new(rows_schema(), value!([])),
			)
			.await
			.unwrap();
		app.update_async().await;
		app.world().get::<RecordFailure>(data).xpect_none();
		app.world()
			.get::<Record>(data)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!([]));
	}

	/// Commit the seed of `data` as it stands.
	async fn commit(app: &mut App, data: Entity) {
		app.world_mut()
			.run_async_then(async move |world| {
				SeedFile::commit(world.entity(data)).await
			})
			.await
			.unwrap();
		app.update_async().await;
	}

	/// The entity's own commit surfaces through the store's watcher like any
	/// other change, and is recognized by its bytes: nothing is read back,
	/// so a write never clobbers the edit that follows it.
	#[beet_core::test]
	async fn a_commit_is_not_read_back() {
		let (mut app, data) = todo_app().await;
		count_loads(&mut app);
		commit(&mut app, data).await;
		app.world().resource::<Loads>().0.xpect_eq(0);
	}

	/// The same where the store announces a write well before it answers it,
	/// so the read it raises starts while the write is still under way.
	#[beet_core::test]
	async fn a_commit_still_landing_is_not_read_back() {
		let inner = todo_store().await;
		let (mut app, data) = todo_app_over(BlobStore::new(
			CountingBlobStore::new(inner.clone())
				.with_late_answers(Duration::from_millis(50)),
		))
		.await;
		// the store wrapped is what announces, so it is watched beside it
		app.world_mut().spawn(inner);
		app.update_async().await;
		count_loads(&mut app);
		commit(&mut app, data).await;
		app.world().resource::<Loads>().0.xpect_eq(0);
	}
}
