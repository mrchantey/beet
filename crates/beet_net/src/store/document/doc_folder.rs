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
/// <FsStore bx:ref="files" path="files"/>
/// <DocFolder path="threads" store=$entity:threads blobs=$entity:files partition="Child"/>
/// ```
///
/// Whatever is reached by path is reached alike on either side of it
/// ([`DocStoreQuery`]), and nothing written beneath it changes a record of
/// the package's. The store named is any [`TableStore`], which keeps the
/// indexes each registered component asks for ([`DocIndexes`]), or a
/// [`DocStore`] its declaration landed whole.
///
/// It opens once the stores it names have landed, and [`DocStoreQuery`] waits
/// for it. A new store begins with what the folder had: its last backup where
/// it has one ([`FolderBackup`]), else the documents the package authors
/// beneath the path ([`DocSeed`]). Until it has all of that the folder stays
/// shut, saying why, and is tried again.
#[derive(Debug, Clone, PartialEq, Component, Reflect, MapEntities)]
#[reflect(Component, Default, MapEntities, SceneMeta)]
pub struct DocFolder {
	/// The folder, from the package's root.
	pub path: FwdPath,
	/// Whose documents they are, a [`TableStore`] or a [`DocStore`].
	#[entities]
	pub store: Option<Entity>,
	/// The [`BlobStore`] a component too large for its row goes to, in
	/// `blobs/<path>`, so several folders may name one: the one `store`
	/// declares beside its tables where none is named, and the account's own
	/// for a repo's records.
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
		cx.meta_mut::<BackedFolders>()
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
			entity.insert(FolderState::Opening).await?;
			let (documents, tables) = match folder.open(&entity.world()).await {
				Ok(opened) => opened,
				// the declaration's own fault, which no other try mends
				Err(err) => {
					entity.insert(FolderState::Shut(err.to_string())).await?;
					return Err(err);
				}
			};
			let mut wait = DocFolder::RETRY_MIN;
			while let Err(err) =
				folder.begin(&entity, &documents, tables.as_ref()).await
			{
				error!(
					"the folder `{}` is shut, and tried again in {wait:?}: \
					 {err}",
					folder.path
				);
				entity.insert(FolderState::Shut(err.to_string())).await?;
				AsyncSpawner::idle(time_ext::sleep(wait)).await;
				wait = (wait * 2).min(DocFolder::RETRY_MAX);
			}
			entity.insert(FolderState::Open(documents)).await?;
			OK
		},
	);
}

/// How far a [`DocFolder`] has come, beside it.
#[derive(Debug, Clone, Component)]
pub(super) enum FolderState {
	/// Its store is landing, being restored or being seeded.
	Opening,
	/// Its store holds what the folder had, its documents rooted there.
	Open(DocStore),
	/// It could not be opened, for this reason.
	Shut(String),
}

impl DocFolder {
	/// How long after a folder could not be opened it is tried again, at
	/// first and at most.
	const RETRY_MIN: Duration = Duration::from_secs(1);
	const RETRY_MAX: Duration = Duration::from_secs(60);

	fn daily() -> Duration { Duration::from_secs(24 * 60 * 60) }

	/// Give the store of this, `documents` over `tables`, what the folder had
	/// where it is new or where giving it was cut short, and have it backed
	/// up from here on.
	async fn begin(
		&self,
		entity: &AsyncEntity,
		documents: &DocStore,
		tables: Option<&TableDocStore>,
	) -> Result {
		let is_new = documents.root().wants_seed().await?;
		#[cfg(feature = "sqlite")]
		let backup = match tables {
			Some(tables) => FolderBackup::new(entity, self, tables).await?,
			None => None,
		};
		#[cfg(feature = "sqlite")]
		if let Some(backup) = &backup
			&& (is_new || backup.is_beginning().await?)
		{
			backup.begin().await?;
		}
		if !self.backup.is_zero()
			&& (tables.is_none() || cfg!(not(feature = "sqlite")))
		{
			warn!(
				"the folder `{}` is not backed up, which needs its store \
				 to be a table store and a build with the `sqlite` feature: \
				 `backup=\"0s\"` says it need not be",
				self.path
			);
		}
		if is_new && let Some(package) = self.package(entity).await? {
			DocSeed::new(package, self.path.clone(), documents.clone())
				.run()
				.await?;
		}
		if let Some(tables) = tables {
			tables.settle().await?;
		}
		#[cfg(feature = "sqlite")]
		if let Some(backup) = backup {
			entity.insert(backup.clone()).await?;
			entity.run_async(async move |_| backup.keep().await).await?;
		}
		OK
	}

	/// What the package of `entity` authors, `None` in a tree no package
	/// compiled to.
	///
	/// ## Errors
	/// Errors where there is a package and its documents are not there.
	async fn package(&self, entity: &AsyncEntity) -> Result<Option<DocStore>> {
		entity
			.with_state::<(DocStoreQuery, AncestorQuery<&LinkedRepo>), _>(
				|entity, (documents, repos)| match documents.package(entity) {
					Err(_) if repos.get(entity).is_err() => None.xok(),
					package => package.map(Some),
				},
			)
			.await?
	}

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
			Some(blobs) => StoreRef::resolve::<BlobStore>(world, blobs)
				.await?
				.xmap(|store: BlobStore| {
					DocBlobs::beside_folder(&store, &self.path)
				})
				.xsome(),
			None => match tables.provider().document_blobs() {
				Some(blobs) => Some(blobs),
				None => world
					.entity(store)
					.get::<BlobStore, _>(DocBlobs::beside)
					.await
					.ok(),
			},
		};
		let blobs = blobs.ok_or_else(|| {
			bevyhow!(
				"{asker} has nowhere for a document too large for its row: \
				 name a blob store, ie `blobs=$entity:files` beside a \
				 `<FsStore bx:ref=\"files\" path=\"files\"/>`"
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
	trees: AncestorQuery<'w, 's, &'static DocStore>,
	folders: Query<
		'w,
		's,
		(Entity, &'static DocFolder, Option<&'static FolderState>),
	>,
}

impl DocStoreQuery<'_, '_> {
	/// How often a folder is looked at while it opens.
	const OPENING_POLL: Duration = Duration::from_millis(20);

	/// The documents of `entity`.
	///
	/// ## Errors
	/// Errors where nothing at or above it has any, where a folder has yet to
	/// open or cannot be, and where two stores back one, each by name.
	pub fn get(&self, entity: Entity) -> Result<DocStore> {
		let package = self.packages.package_root(entity).ok();
		let mut documents = self.package(entity)?;
		for (declared, folder, state) in &self.folders {
			if self.packages.package_root(declared).ok() != package {
				continue;
			}
			let store = match state {
				Some(FolderState::Open(store)) => store,
				Some(FolderState::Shut(reason)) => bevybail!(
					"the folder `{}` could not be opened: {reason}",
					folder.path
				),
				Some(FolderState::Opening) | None => {
					bevybail!("the folder `{}` is still opening", folder.path)
				}
			};
			if documents.backed_folders().any(|path| path == &folder.path) {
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

	/// Whether a folder of `entity`'s package is opening, however long its
	/// restore takes.
	fn is_opening(&self, entity: Entity) -> bool {
		let package = self.packages.package_root(entity).ok();
		self.folders.iter().any(|(declared, _, state)| {
			matches!(state, Some(FolderState::Opening))
				&& self.packages.package_root(declared).ok() == package
		})
	}

	/// [`get`](Self::get), waiting for its folders to open.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) does once the wait is over.
	pub async fn resolve(entity: &AsyncEntity) -> Result<DocStore> {
		let mut backoff = Backoff::default().with_max_attempts(5).stream();
		loop {
			let (found, is_opening) = entity
				.with_state::<DocStoreQuery, _>(|entity, query| {
					(query.get(entity), query.is_opening(entity))
				})
				.await?;
			match found {
				Err(_) if is_opening => {
					time_ext::sleep(Self::OPENING_POLL).await
				}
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
		store.backed_folders().count().xpect_eq(2);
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
			.backed_folders()
			.count()
			.xpect_eq(0);
	}

	/// Two folders naming one blob store keep their blobs apart, so what one
	/// no longer names is not the other's to miss.
	#[beet_core::test]
	async fn folders_share_a_blob_store() {
		let mut world = world();
		let (root, page) = package(&mut world);
		let files = BlobStore::temp();
		let shared = world.spawn((ChildOf(root), files.clone())).id();
		for path in ["threads", "notes"] {
			let tables = TableStore::new(InMemoryTableStore::new());
			let store = world.spawn((ChildOf(root), tables)).id();
			world.spawn((ChildOf(root), DocFolder {
				path: FwdPath::new(path).unwrap(),
				store: Some(store),
				blobs: Some(shared),
				..default()
			}));
		}
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let store = DocStoreQuery::resolve(&world.entity(page)).await?;
				for path in [fwd_path!("threads/a"), fwd_path!("notes/a")] {
					store.create(&path, words("w".repeat(90_000))).await?;
				}
				OK
			})
			.await
			.unwrap();
		let cid = Cid::raw("w".repeat(90_000).as_bytes());
		let mut kept = files.list().await.unwrap();
		kept.sort();
		kept.into_iter()
			.map(|path| path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				format!("blobs/notes/+/{cid}"),
				format!("blobs/threads/+/{cid}"),
			]);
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
