//! [`DocFolder`]: a folder of a package's documents with a store of its own,
//! and [`DocStoreQuery`], the documents an entity reads and writes.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// Declares that a store of its own backs the documents beneath `path`, for
/// what is written too often for the package's own tree, ie a thread:
///
/// ```html
/// <SqliteStore bx:ref="threads" path="threads.db"/>
/// <FsStore bx:ref="files" path="threads"/>
/// <DocFolder path="threads" store=$entity:threads blobs=$entity:files partition="Child"/>
/// ```
///
/// Whatever is reached by path is reached alike on either side of it
/// ([`DocStoreQuery`]), and nothing written beneath it changes a record of
/// the package's. The store named is any [`TableStore`], which keeps the
/// indexes each registered component asks for ([`DocIndexes`]), or a
/// [`DocStore`] its declaration landed whole.
///
/// It lands its [`DocStore`], rooted at the folder, once the stores it names
/// have landed. A new store begins with what the folder had: its last backup
/// where it has one ([`FolderBackup`]), else the documents the package authors
/// beneath the path ([`DocSeed`]).
#[derive(Debug, Clone, PartialEq, Component, Reflect, MapEntities)]
#[reflect(Component, Default, MapEntities, SceneMeta)]
pub struct DocFolder {
	/// The folder, from the package's root.
	pub path: FwdPath,
	/// Whose documents they are, a [`TableStore`] or a [`DocStore`].
	#[entities]
	pub store: Option<Entity>,
	/// The [`BlobStore`] a component too large for its row goes to: the one
	/// `store` declares beside its tables where none is named, and the
	/// account's own for a repo's records.
	#[reflect(default)]
	#[entities]
	pub blobs: Option<Entity>,
	/// Whether each folder directly within is a partition of its own.
	#[reflect(default)]
	pub partition: DocPartition,
	/// How often the folder is backed up to its package's space, `0s` for
	/// never. Losing its store loses what came after the last.
	#[reflect(default = "DocFolder::daily")]
	pub backup: Duration,
}

impl Default for DocFolder {
	fn default() -> Self {
		Self {
			path: default(),
			store: default(),
			blobs: default(),
			partition: default(),
			backup: Self::daily(),
		}
	}
}

impl SceneMeta for DocFolder {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let folder = cx.get::<Self>()?.clone();
		let asker = folder.asker()?;
		let store = folder.store()?;
		let name = match cx.key_of(store) {
			Some(key) if key.index().is_none() => key.to_string().into(),
			_ => {
				return Err(cx.error(format!(
					"{asker} names a store its entry gives no name: give it \
					 one, ie `bx:ref=\"threads\"`"
				)));
			}
		};
		cx.meta_mut::<StoredFolders>()
			.insert(folder.path, name)
			.map_err(|err| cx.error(err))
	}
}

/// Land the documents of the stores a [`DocFolder`] names, an observer and
/// no hook, so a compile spawning one opens nothing.
pub(crate) fn on_insert_doc_folder(
	ev: On<Insert<DocFolder>>,
	mut commands: Commands,
) {
	commands.entity(ev.entity).queue_async_local(
		async |entity: AsyncEntity| -> Result {
			let folder = entity.get::<DocFolder, _>(Clone::clone).await?;
			let (documents, tables) = folder.open(&entity.world()).await?;
			let is_new = documents.root().wants_seed().await?;
			#[cfg(feature = "sqlite")]
			if let Some(tables) = &tables
				&& let Some(backup) =
					FolderBackup::new(&entity, &folder, tables).await?
			{
				if is_new {
					backup.begin().await?;
				}
				entity.insert(backup.clone()).await?;
				entity.run_async(async move |_| backup.keep().await).await?;
			}
			let _ = tables;
			if is_new
				&& let Ok(package) = entity
					.with_state::<DocStoreQuery, _>(|entity, query| {
						query.package(entity)
					})
					.await?
			{
				DocSeed::new(package, folder.path.clone(), documents.clone())
					.run()
					.await?;
			}
			entity.insert(documents).await?;
			OK
		},
	);
}

impl DocFolder {
	fn daily() -> Duration { Duration::from_secs(24 * 60 * 60) }

	/// What an error names this as, refused where it names no folder.
	fn asker(&self) -> Result<String> {
		if self.path.is_empty() {
			bevybail!(
				"a `<DocFolder/>` names the folder it backs, ie \
				 `path=\"threads\"`"
			);
		}
		format!("the `<DocFolder path=\"{}\"/>`", self.path).xok()
	}

	fn store(&self) -> Result<Entity> {
		self.store.ok_or_else(|| {
			bevyhow!(
				"the `<DocFolder path=\"{}\"/>` names no store: declare one \
				 and name it, ie `store=$entity:threads` beside a \
				 `<SqliteStore bx:ref=\"threads\" path=\"threads.db\"/>`",
				self.path
			)
		})
	}

	/// The documents of the stores this names, waiting for them to land, and
	/// the tables they are in where this opened those.
	async fn open(
		&self,
		world: &AsyncWorld,
	) -> Result<(DocStore, Option<TableDocStore>)> {
		let (asker, store) = (self.asker()?, self.store()?);
		if let Ok(documents) =
			world.entity(store).get::<DocStore, _>(Clone::clone).await
		{
			return (documents, None).xok();
		}
		let tables = TableStore::declared(world, store, &asker).await?;
		let blobs = match self.blobs {
			Some(blobs) => {
				Some(DocBlobs::Store(StoreRef::resolve(world, blobs).await?))
			}
			None => match tables.provider().document_blobs() {
				Some(blobs) => Some(blobs),
				None => world
					.entity(store)
					.get::<BlobStore, _>(|store| DocBlobs::Store(store.clone()))
					.await
					.ok(),
			},
		};
		let blobs = blobs.ok_or_else(|| {
			bevyhow!(
				"{asker} has nowhere for a document too large for its row: \
				 name a blob store, ie `blobs=$entity:files` beside a \
				 `<FsStore bx:ref=\"files\" path=\"threads\"/>`"
			)
		})?;
		let tables = TableDocStore::new(tables, blobs)
			.with_partition(self.partition)
			.with_indexes(ReflectDocIndexes::of_world(world).await?);
		(DocStore::new(tables.clone()), Some(tables)).xok()
	}
}

/// The documents an entity reads and writes: the nearest [`DocStore`] at or
/// above it, its package's, with each [`DocFolder`] of that package backed by
/// the store it names.
#[derive(SystemParam)]
pub struct DocStoreQuery<'w, 's> {
	packages: OwnPackageQuery<'w, 's>,
	trees: AncestorQuery<'w, 's, &'static DocStore, Without<DocFolder>>,
	folders:
		Query<'w, 's, (Entity, &'static DocFolder, Option<&'static DocStore>)>,
}

impl DocStoreQuery<'_, '_> {
	/// The documents of `entity`.
	///
	/// ## Errors
	/// Errors where nothing at or above it has any, where a folder's store
	/// has yet to land and where two back one folder, each by name.
	pub fn get(&self, entity: Entity) -> Result<DocStore> {
		let package = self.packages.package_root(entity).ok();
		let mut documents = self.package(entity)?;
		for (declared, folder, store) in &self.folders {
			if self.packages.package_root(declared).ok() != package {
				continue;
			}
			let store = store.ok_or_else(|| {
				bevyhow!(
					"the store of the folder `{}` has not landed",
					folder.path
				)
			})?;
			if documents.folders().any(|path| path == &folder.path) {
				bevybail!(
					"two stores back the folder `{}`: declare one \
					 `<DocFolder/>` for it",
					folder.path
				);
			}
			documents =
				documents.with_folder(folder.path.clone(), store.clone());
		}
		documents.xok()
	}

	/// The documents of `entity`'s package as it was compiled, no folder of
	/// them backed by a store of its own.
	///
	/// ## Errors
	/// Errors where nothing at or above it has any.
	pub fn package(&self, entity: Entity) -> Result<DocStore> {
		self.trees
			.get(entity)
			.map_err(|_| {
				bevyhow!(
					"no documents at or above {entity}: a runtime's package \
					 lands its `DocStore` as it links"
				)
			})?
			.clone()
			.xok()
	}

	/// [`get`](Self::get), waiting for the stores of its folders to land.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) does once the wait is over.
	pub async fn resolve(entity: &AsyncEntity) -> Result<DocStore> {
		let mut backoff = Backoff::default().with_max_attempts(5).stream();
		loop {
			let found = entity
				.with_state::<DocStoreQuery, _>(|entity, query| {
					query.get(entity)
				})
				.await?;
			match found {
				Err(_) if backoff.next().await.is_some() => {}
				found => return found,
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::store::document::doc_test::Words;
	use crate::store::document::doc_test::words;

	fn world() -> World { (AsyncPlugin, StorePlugin).into_world() }

	/// A package's root, its documents in memory, and an entity within it.
	fn package(world: &mut World) -> (Entity, Entity) {
		let root = world
			.spawn((
				PackageStore::root(BlobStore::temp()),
				DocStore::new(TableDocStore::temp()),
			))
			.id();
		(root, world.spawn(ChildOf(root)).id())
	}

	/// What an entry declares backs its folder, for everything of its
	/// package, whichever kind of store it names.
	#[beet_core::test]
	async fn a_declared_store_backs_its_folder() {
		let mut world = world();
		let (root, page) = package(&mut world);
		let tables = world
			.spawn((
				ChildOf(root),
				TableStore::new(InMemoryTableStore::new()),
				BlobStore::temp(),
			))
			.id();
		let repo = world
			.spawn((
				ChildOf(root),
				TableStore::new(PdsTableStore::new(Pds::temp())),
			))
			.id();
		for (path, store, partition) in [
			("threads", tables, DocPartition::Child),
			("notes", repo, DocPartition::Whole),
		] {
			world.spawn((ChildOf(root), DocFolder {
				path: FwdPath::new(path).unwrap(),
				store: Some(store),
				partition,
				..default()
			}));
		}
		let paths = [fwd_path!("threads/chat/a"), fwd_path!("notes/a")];
		let written = paths.clone();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let store = DocStoreQuery::resolve(&world.entity(page)).await?;
				for path in &written {
					store.create(path, words("w".repeat(90_000))).await?;
					store
						.get::<Words>(path)
						.await?
						.unwrap()
						.0
						.len()
						.xpect_eq(90_000);
				}
				// none of it in the package's own tree
				store
					.list::<()>(DocScan::beneath(default()))
					.await?
					.rows
					.len()
					.xpect_eq(0);
				OK
			})
			.await
			.unwrap();
		let store = world
			.with_state::<DocStoreQuery, _>(|query| query.get(page))
			.unwrap();
		store.folders().count().xpect_eq(2);
		// each in the store it named
		TableDocStore::new(
			world.entity(tables).get::<TableStore>().unwrap().clone(),
			DocBlobs::Store(BlobStore::temp()),
		)
		.with_partition(DocPartition::Child)
		.xmap(DocStore::new)
		.get::<()>(&fwd_path!("chat/a"))
		.await
		.unwrap()
		.xpect_some();

		// another package's entity reaches neither
		let (_, other) = package_of_its_own(&mut world);
		world
			.with_state::<DocStoreQuery, _>(|query| query.get(other))
			.unwrap()
			.folders()
			.count()
			.xpect_eq(0);
	}

	/// A package loaded beside the runtime's.
	fn package_of_its_own(world: &mut World) -> (Entity, Entity) {
		let root = world
			.spawn((
				PackageFiles::new(BlobStore::temp()),
				DocStore::new(TableDocStore::temp()),
			))
			.id();
		(root, world.spawn(ChildOf(root)).id())
	}

	/// A declaration that cannot be answered says what it lacks.
	#[beet_core::test]
	async fn says_what_a_declaration_lacks() {
		let mut world = world();
		let (root, _) = package(&mut world);
		let tables = world
			.spawn((ChildOf(root), TableStore::new(InMemoryTableStore::new())))
			.id();
		let folder = |store| DocFolder {
			path: fwd_path!("threads"),
			store,
			..default()
		};
		for (folder, lacks) in [
			(folder(None), "names no store"),
			(folder(Some(tables)), "too large for its row"),
			(DocFolder::default(), "names the folder"),
		] {
			world
				.run_async_local_then(async move |world: AsyncWorld| {
					folder.open(&world).await.map(|_| ())
				})
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(lacks);
		}
	}
}
