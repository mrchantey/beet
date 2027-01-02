//! [`DocFolder`]: a folder of a package's documents with a store of its own,
//! and [`DocStoreQuery`], the documents an entity reads and writes.
use crate::prelude::*;
#[cfg(feature = "sqlite")]
use crate::store::document::FrozenCopy;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
use bytes::Bytes;

/// Declares that a store of its own backs the documents beneath `path`, for
/// what is written too often for the package's own tree, ie a thread:
///
/// ```html
/// <SqliteStore bx:ref="threads" path="threads.db"/>
/// <DocFolder path="threads" store=$entity:threads partition="Child"/>
/// ```
///
/// Whatever is reached by path is reached alike on either side of it
/// ([`DocStoreQuery`]), and nothing written beneath it changes a record of
/// the package's. The store named is any [`TableStore`], which keeps the
/// indexes each registered component asks for ([`DocIndexes`]), or a
/// [`DocStore`] its declaration landed whole.
///
/// `read` says who reads what it keeps, in the words a collection grants a verb
/// ([`DocReaders`]), and nobody does where it is unwritten: the package's own
/// process alone, ie the terminal of this machine, the command line and a
/// browser signed in as its [`Operator`]. What shows a document of it on a page
/// asks by whoever the page is for ([`DocStore::may_read`]), as every view of a
/// thread does, whatever form the page answers in.
///
/// ```html
/// <DocFolder path="threads" store=$entity:threads partition="Child" read="members"/>
/// ```
///
/// A backup of it is kept in the package's space, which whoever that space lets
/// in reads, and is made only where none of them is somebody `read` refuses
/// ([`BackupReaders`]). In a person's own space that is always so. In a
/// group's, whose members read it, a folder read by fewer is backed up once
/// `backup_read` says who may read its backup:
///
/// ```html
/// <DocFolder path="threads" store=$entity:threads read="nobody" backup_read="members"/>
/// ```
///
/// Its store is its alone: a second folder kept there is refused, by its name
/// or by another declaration of the same place, since their documents would be
/// one another's and so would the blobs each sweeps.
///
/// It opens once the stores it names have landed, and [`DocStoreQuery`] waits
/// for it. A new store begins with what the folder had: its last backup where
/// it has one ([`FolderBackup`]), else the copy the release run from keeps
/// ([`FrozenFolders`]), else the documents the package authors beneath the
/// path ([`DocSeed`]). Until it has all of that the folder stays
/// shut, each read and write beneath it refused with the reason, and is tried
/// again. Every other document of the package is read and written meanwhile.
#[derive(Debug, Clone, PartialEq, Component, Reflect, MapEntities)]
#[reflect(Component, Default, MapEntities, SceneMeta)]
pub struct DocFolder {
	/// The folder, from the package's root.
	pub path: FwdPath,
	/// Whose documents they are, a [`TableStore`] or a [`DocStore`].
	#[entities]
	pub store: Option<Entity>,
	/// The [`BlobStore`] a component too large for its row goes to, in
	/// `blobs/<path>`, so several folders may name one. Where none is named,
	/// the one `store` declares beside its tables, else where its tables keep
	/// them ([`TableProvider::document_blobs`]): SQLite's own file, or the
	/// account's for a repo's records.
	#[reflect(default)]
	#[entities]
	pub blobs: Option<Entity>,
	/// Whether each folder directly within is a partition of its own.
	#[reflect(default)]
	pub partition: DocPartition,
	/// Who reads what it keeps, ie `members` ([`DocReaders::parse`]), else
	/// nobody but the package's own process.
	#[reflect(default)]
	pub read: Option<SmolStr>,
	/// How often the folder is backed up to its package's space, `0s` for
	/// never. Losing its store loses what came after the last.
	#[reflect(default = "DocFolder::daily")]
	pub backup: Duration,
	/// Who reads its backup beside those `read` names, in the same words, ie
	/// `members` for everybody the package's space lets in. How often is
	/// `backup`, which says nothing of who.
	#[reflect(default)]
	pub backup_read: Option<SmolStr>,
}

impl Default for DocFolder {
	fn default() -> Self {
		Self {
			path: default(),
			store: default(),
			blobs: default(),
			partition: default(),
			read: default(),
			backup: Self::daily(),
			backup_read: default(),
		}
	}
}

impl SceneMeta for DocFolder {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let folder = cx.get::<Self>()?.clone();
		let asker = folder.asker()?;
		let store = folder.store()?;
		folder.readers().map_err(|err| cx.error(err))?;
		folder.backup_readers().map_err(|err| cx.error(err))?;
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
	commands
		.entity(ev.entity)
		.insert(FolderState::Opening)
		.queue_async_local(async |entity: AsyncEntity| -> Result {
			let folder = entity.get::<DocFolder, _>(Clone::clone).await?;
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
		});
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
	/// The folder at `path` kept in the tables of `store`, each folder within
	/// it a partition and none of it backed up, ie the threads of a runtime
	/// built in code.
	pub fn of_children(path: FwdPath, store: Entity) -> Self {
		Self {
			path,
			store: Some(store),
			blobs: None,
			partition: DocPartition::Child,
			read: None,
			backup: Duration::ZERO,
			backup_read: None,
		}
	}

	/// Read by those `read` names ([`DocReaders::parse`]).
	pub fn with_read(mut self, read: impl Into<SmolStr>) -> Self {
		self.read = Some(read.into());
		self
	}

	/// Who reads what it keeps.
	///
	/// ## Errors
	/// Errors as [`DocReaders::parse`] does, naming the folder.
	pub fn readers(&self) -> Result<DocReaders> {
		self.parse_readers("read", self.read.as_deref())
	}

	/// Who reads its backup beside [`readers`](Self::readers).
	///
	/// ## Errors
	/// Errors as [`DocReaders::parse`] does, naming the folder.
	pub fn backup_readers(&self) -> Result<DocReaders> {
		self.parse_readers("backup_read", self.backup_read.as_deref())
	}

	/// Who `text`, its `field`, names, nobody where it is unwritten.
	fn parse_readers(
		&self,
		field: &str,
		text: Option<&str>,
	) -> Result<DocReaders> {
		text.map_or_else(
			|| DocReaders::default().xok(),
			|text| {
				DocReaders::parse(text).map_err(|err| {
					bevyhow!(
						"the `{field}` of the `<DocFolder path=\"{}\"/>`: {err}",
						self.path
					)
				})
			},
		)
	}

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
		let folder = self.clone();
		entity
			.with_state::<FolderStores, _>(move |entity, folders| {
				folder.assert_unshared(entity, &folders)
			})
			.await??;
		documents.root().store_try_create().await?;
		let is_new = documents.root().wants_seed().await?;
		#[cfg(feature = "sqlite")]
		let backup = match tables {
			Some(tables) => FolderBackup::new(entity, self, tables).await?,
			None => None,
		};
		#[cfg(feature = "sqlite")]
		self.restore(entity, is_new, backup.as_ref(), tables)
			.await?;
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
			entity
				.run_async_local(async move |entity| -> Result {
					let refused = backup.warn_refused().await;
					match backup.is_kept() {
						true => {
							entity
								.run_async(async move |_| {
									backup.keep(refused).await
								})
								.await
						}
						false => OK,
					}
				})
				.await?;
		}
		OK
	}

	/// Refuse what another of `folders` keeps its own documents or blobs in:
	/// each would write over the other's rows, and sweep the blobs only the
	/// other names. Whose the store was nothing here can tell, so neither
	/// opens, and one open already stays so.
	fn assert_unshared(
		&self,
		entity: Entity,
		folders: &FolderStores,
	) -> Result {
		for (_, other) in folders
			.folders
			.iter()
			.filter(|(declared, _)| *declared != entity)
		{
			// two of one path and place keep the same documents
			let shares_tables = self.store == other.store
				|| (self.path != other.path
					&& folders.share_tables(self, other));
			let shares_blobs =
				self.path == other.path && folders.share_blobs(self, other);
			if shares_tables || shares_blobs {
				bevybail!(
					"{} is kept where {} is: give each a store of its own, \
					 and blobs of its own where both are at one path",
					self.asker()?,
					other.asker()?
				);
			}
		}
		OK
	}

	/// Bring what the folder had into its store where that `is_new`, or where
	/// bringing it was cut short: its latest backup, else the copy its release
	/// keeps.
	#[cfg(feature = "sqlite")]
	async fn restore(
		&self,
		entity: &AsyncEntity,
		is_new: bool,
		backup: Option<&FolderBackup>,
		tables: Option<&TableDocStore>,
	) -> Result {
		if let Some(backup) = backup.filter(|backup| backup.is_kept())
			&& (is_new || backup.is_beginning().await?)
			&& backup.begin().await?
		{
			return OK;
		}
		if let Some(tables) = tables
			&& let Some(copy) = FrozenCopy::new(entity, self, tables).await?
			&& (is_new || copy.is_beginning().await?)
		{
			copy.begin().await?;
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
				})?
				.xsome(),
			// a record names a blob of its own repo alone
			None if tables.is_records_only() => {
				tables.provider().document_blobs()
			}
			None => world
				.entity(store)
				.get::<BlobStore, _>(DocBlobs::beside)
				.await
				.ok()
				.or_else(|| tables.provider().document_blobs()),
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

/// Each [`DocFolder`] and where the stores it names keep what they hold.
#[derive(SystemParam)]
struct FolderStores<'w, 's> {
	folders: Query<'w, 's, (Entity, &'static DocFolder)>,
	tables: Query<'w, 's, &'static TableStore>,
	blobs: Query<'w, 's, &'static BlobStore>,
}

impl FolderStores<'_, '_> {
	/// Whether the rows of both are kept in one place.
	fn share_tables(&self, folder: &DocFolder, other: &DocFolder) -> bool {
		let tables = |folder: &DocFolder| self.tables.get(folder.store?).ok();
		tables(folder)
			.zip(tables(other))
			.is_some_and(|(tables, other)| tables.is_at(other))
	}

	/// Whether the blob stores both name are one place.
	fn share_blobs(&self, folder: &DocFolder, other: &DocFolder) -> bool {
		let blobs = |folder: &DocFolder| {
			self.blobs
				.get(folder.blobs?)
				.ok()
				.map(|blobs| (blobs.root_key(), blobs.subfolder()))
		};
		blobs(folder).is_some_and(|place| blobs(other) == Some(place))
	}
}

/// A folder with no store to answer for it: every read and write beneath it
/// is refused with the `reason`, and those beside it never meet it.
#[derive(Debug, Clone)]
struct ShutFolder {
	path: FwdPath,
	reason: SmolStr,
}

impl ShutFolder {
	fn refuse<T: 'static + Send>(&self) -> SendBoxedFuture<Result<T>> {
		let refusal = bevyhow!("the folder `{}` {}", self.path, self.reason);
		Box::pin(async move { Err(refusal) })
	}
}

impl StoreBackend for ShutFolder {
	fn id(&self) -> &'static str { "shut_folder" }
	fn describe(&self) -> String { format!("the folder `{}`", self.path) }
	fn region(&self) -> Option<String> { None }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> { self.refuse() }
	fn store_create(&self) -> SendBoxedFuture<Result> { self.refuse() }
	fn store_remove(&self) -> SendBoxedFuture<Result> { self.refuse() }
}

impl DocProvider for ShutFolder {
	fn supports_documents(&self, _capability: Capability) -> bool { false }

	fn get_document(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<StoredDocument>>> {
		self.refuse()
	}

	fn list_documents(
		&self,
		_scan: DocScan,
	) -> SendBoxedFuture<Result<TablePage<StoredDocument>>> {
		self.refuse()
	}

	fn wants_seed(&self) -> SendBoxedFuture<Result<bool>> { self.refuse() }

	fn find_documents(
		&self,
		_find: DocFind,
	) -> SendBoxedFuture<Result<TablePage<StoredDocument>>> {
		self.refuse()
	}

	fn apply_documents(
		&self,
		_writes: Vec<DocWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<Cid>>>> {
		self.refuse()
	}

	fn get_document_blob(
		&self,
		_path: &FwdPath,
		_blob: &BlobRef,
	) -> SendBoxedFuture<Result<Bytes>> {
		self.refuse()
	}
}

/// The documents an entity reads and writes: the nearest [`DocStore`] at or
/// above it, its package's, with each [`DocFolder`] of that package backed by
/// the store it names. A folder that is not open answers for its own
/// documents alone, by refusing them.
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

	/// The documents of `entity`, those of a folder that has yet to open or
	/// cannot be, or that two stores back, each refused saying so. They are as
	/// they stand now, so whoever is refused asks again rather than hold them.
	///
	/// ## Errors
	/// Errors where nothing at or above it has any.
	pub fn get(&self, entity: Entity) -> Result<DocStore> {
		let package = self.packages.package_root(entity).ok();
		let mut documents = self.package(entity)?;
		for (declared, folder, state) in &self.folders {
			if self.packages.package_root(declared).ok() != package {
				continue;
			}
			let is_backed =
				documents.backed_folders().any(|path| path == &folder.path);
			let store = match state {
				_ if is_backed => Err(
					"is backed by two stores: declare one `<DocFolder/>` for it"
						.into(),
				),
				Some(FolderState::Open(store)) => folder
					.readers()
					.map(|readers| store.clone().with_readers(readers))
					.map_err(|err| format!("is shut: {err}")),
				Some(FolderState::Shut(reason)) => {
					Err(format!("could not be opened: {reason}"))
				}
				Some(FolderState::Opening) => Err("is still opening".into()),
				None => Err("is declared where nothing opens one".into()),
			}
			.unwrap_or_else(|reason| {
				// asked of its readers first, who alone are told why
				DocStore::new(ShutFolder {
					path: folder.path.clone(),
					reason: reason.into(),
				})
				.with_readers(folder.readers().unwrap_or_default())
			});
			documents = documents.with_folder(folder.path.clone(), store);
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
					 lands its `DocStore` as it links, where `SceneStorePlugin` \
					 is installed"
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

	/// [`get`](Self::get), once each of its folders has opened or could not
	/// be.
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
				_ if is_opening => time_ext::sleep(Self::OPENING_POLL).await,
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

	/// Two declarations of one folder fail it and nothing beside it.
	#[beet_core::test]
	async fn a_folder_declared_twice_fails_alone() {
		let mut world = world();
		let (root, page) = package(&mut world);
		for path in ["threads", "threads", "notes"] {
			let store = world
				.spawn((
					ChildOf(root),
					TableStore::new(InMemoryTableStore::new()),
					BlobStore::temp(),
				))
				.id();
			world.spawn((ChildOf(root), DocFolder {
				path: FwdPath::new(path).unwrap(),
				store: Some(store),
				..default()
			}));
		}
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let store = DocStoreQuery::resolve(&world.entity(page)).await?;
				for path in [fwd_path!("notes/a"), fwd_path!("beside")] {
					store.create(&path, words("kept")).await?;
					store.get::<Words>(&path).await?.xpect_some();
				}
				for refused in [
					store.get::<()>(&fwd_path!("threads/a")).await.map(|_| ()),
					store
						.create(&fwd_path!("threads/a"), words("lost"))
						.await
						.map(|_| ()),
					store
						.list::<()>(DocScan::beneath(fwd_path!("threads")))
						.await
						.map(|_| ()),
				] {
					refused
						.unwrap_err()
						.to_string()
						.xpect_contains("`threads` is backed by two stores");
				}
				OK
			})
			.await
			.unwrap();
	}

	/// Two folders kept in one store would write over each other's documents
	/// and sweep each other's blobs, so neither opens.
	#[beet_core::test]
	async fn no_two_folders_share_a_store() {
		let mut world = world();
		let (root, page) = package(&mut world);
		let tables = TableStore::new(InMemoryTableStore::new());
		let shared =
			world.spawn((ChildOf(root), tables, BlobStore::temp())).id();
		for path in ["threads", "notes"] {
			world.spawn((ChildOf(root), DocFolder {
				path: FwdPath::new(path).unwrap(),
				store: Some(shared),
				..default()
			}));
		}
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let store = DocStoreQuery::resolve(&world.entity(page)).await?;
				for (path, other) in
					[("threads", "notes"), ("notes", "threads")]
				{
					store
						.create(
							&FwdPath::new(path)?.join(&fwd_path!("a")),
							words("lost"),
						)
						.await
						.unwrap_err()
						.to_string()
						.xpect_contains(&format!(
							"`<DocFolder path=\"{path}\"/>` is kept where the \
							 `<DocFolder path=\"{other}\"/>` is"
						));
				}
				OK
			})
			.await
			.unwrap();
	}

	/// Nor do two declarations of one file, which are one store as much. A
	/// SQLite file keeps what spills too, so nothing else need be declared.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn two_declarations_of_one_file_are_one_store() {
		let mut world = world();
		let (root, page) = package(&mut world);
		let store = |world: &mut World| {
			world
				.spawn((ChildOf(root), SqliteStore::memory("one-file")))
				.id()
		};
		let kept = store(&mut world);
		world.spawn((
			ChildOf(root),
			DocFolder::of_children(fwd_path!("threads"), kept),
		));
		let threads = fwd_path!("threads/chat/a");
		let long = world
			.run_async_local_then(async move |world: AsyncWorld| {
				let store = DocStoreQuery::resolve(&world.entity(page)).await?;
				store.create(&threads, words("w".repeat(90_000))).await?;
				store.get::<Words>(&threads).await
			})
			.await
			.unwrap()
			.unwrap();
		long.0.len().xpect_eq(90_000);
		let again = store(&mut world);
		world.spawn((
			ChildOf(root),
			DocFolder::of_children(fwd_path!("notes"), again),
		));
		world
			.run_async_local_then(async move |world: AsyncWorld| {
				DocStoreQuery::resolve(&world.entity(page))
					.await?
					.create(&fwd_path!("notes/chat/a"), words("lost"))
					.await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"is kept where the `<DocFolder path=\"threads\"/>`",
			);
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
