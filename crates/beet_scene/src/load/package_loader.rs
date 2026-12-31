//! [`PackageLoader`]: one package's record read from a scoped [`Pds`] and
//! verified, and its scenes fetched by cid through a [`BlobCache`].
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::platform::sync::RwLock;
use bytes::Bytes;

/// Reads a package from the repo its [`Pds`] is scoped to, given its name and
/// nothing else: a branch's package record in the package's space when
/// developing, a release from the public repo when published, one code path
/// for both, since a local `.beet/pds/` and a published bucket are each an
/// [`EmulatorPds`] scope and a hosted account an `XrpcPds` one, behind `beet_net`'s `atproto` feature.
///
/// Every fetch is verified before anything uses it. A record is hashed
/// against the cid its repo answered with, and a release read as `latest`
/// against the version it names, so a rewritten version is refused rather
/// than loaded; each folder of its tree is hashed against the cid naming it
/// ([`FolderStore`]), and a scene body or a blob against the cid its folder
/// names, in [`BlobCache::get`]. A mismatch is an error naming both
/// cids, never a warning.
///
/// A dependency is read from the pin its dependent's record holds
/// ([`dependency`](Self::dependency)), in whichever repo the pin names, the
/// same account's through its own handle and another's through the loader's
/// [`PdsDirectory`].
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_scene::prelude::*;
/// # async_ext::block_on(async {
/// let source = BlobStore::temp();
/// source.insert(&fwd_path!("todos/main.json"), r#"{"title":"todos"}"#).await?;
/// let world = ScenePlugin.into_world();
/// let pds = PackageLoader::local_pds(&source);
/// PackageCompiler::new(DocParsers::of(&world), pds.clone())
/// 	.compile(&source, &fwd_path!("todos/main.json"))
/// 	.await?;
/// let name = PackageName::parse("todos")?;
/// let package = PackageLoader::new(pds.package_space("todos")?)
/// 	.read(&name, &PackageVariant::Branch(BranchName::MAIN))
/// 	.await?;
/// package.entry().as_str().xpect_eq("main.json");
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct PackageLoader {
	pds: Pds,
	/// The repo's folders, kept across reads, so one after a change fetches
	/// what changed.
	folders: FolderStore,
	/// The scene records read for what they say of their document, by cid.
	scenes: Arc<RwLock<HashMap<Cid, Arc<SceneRecord>>>>,
	/// The scene records being fetched, one reader fetching each as the rest
	/// wait for it to be kept.
	fetching: KeyedLocks,
	cache: BlobCache,
	/// The package store this was made of ([`of_store`](Self::of_store)),
	/// told what each read finds the package's files at.
	store: Option<PdsStore>,
	/// Where another account's repos are read, a dependency's.
	directory: PdsDirectory,
}

impl PackageLoader {
	/// The did a source directory's PDS answers for before any account syncs
	/// it, its own repo in each space laid out under `self` all the same.
	pub const LOCAL_DID: &'static str = "did:web:localhost";
	/// Where a source directory keeps its compiled form.
	pub const PDS_FOLDER: FwdPath = fwd_path!(".beet/pds");

	/// Whether a process running from `source` owns it, ie a directory,
	/// memory or a local replica, so a compile keeps its form there. A bucket
	/// or an http store is only read.
	pub fn is_owned(source: &BlobStore) -> bool {
		matches!(source.id(), "fs" | "memory" | "replica")
	}

	/// The PDS of the source directory `source`: an [`EmulatorPds`] under its
	/// [`PDS_FOLDER`](Self::PDS_FOLDER), the public repo at the top and each
	/// package's space beneath. A runtime with no compiler reads a compiled
	/// form its publisher wrote there.
	pub fn local_pds(source: &BlobStore) -> Pds {
		Pds::new(Self::local_emulator(source))
	}

	/// [`local_pds`](Self::local_pds) for a process running from it beside
	/// others ([`EmulatorPds::shared`]), and its place among them, which a
	/// compile is written under.
	///
	/// ## Errors
	/// Errors where the directory refuses this process a file.
	pub async fn shared_pds(
		source: &BlobStore,
	) -> Result<(Pds, Option<PdsLock>)> {
		let emulator = Self::local_emulator(source).shared().await?;
		let lock = emulator.lock().cloned();
		(Pds::new(emulator), lock).xok()
	}

	/// [`local_pds`](Self::local_pds) for a process that compiles into it,
	/// holding it as the one writer while the answer lives
	/// ([`EmulatorPds::locked`]), once another process's write has ended.
	///
	/// ## Errors
	/// Errors with a [`PdsHeld`] when another process serves the package.
	pub async fn writable_pds(source: &BlobStore) -> Result<Pds> {
		Pds::new(Self::local_emulator(source).locked().await?).xok()
	}

	/// The emulator a source directory's compiled form is laid out by.
	fn local_emulator(source: &BlobStore) -> EmulatorPds {
		EmulatorPds::new(
			Did::parse(Self::LOCAL_DID).expect("a valid did"),
			source.with_subfolder(Self::PDS_FOLDER),
		)
	}

	/// A loader reading the repo `pds` is scoped to, caching in memory.
	pub fn new(pds: Pds) -> Self {
		Self {
			folders: FolderStore::new(pds.clone()),
			scenes: default(),
			fetching: default(),
			pds,
			cache: BlobCache::new(BlobStore::temp()),
			store: None,
			directory: default(),
		}
	}

	/// A loader of the package `store` reads, as one reader with it: a folder
	/// either fetched is the other's too, and a read of the package's record
	/// here is what `store` finds its files by. It caches in memory, as
	/// [`new`](Self::new) does.
	pub fn of_store(store: &PdsStore) -> Self {
		Self {
			folders: store.folders().clone(),
			store: store.clone().xsome(),
			..Self::new(store.pds().clone())
		}
	}

	/// Read another account's repos through `directory`, a dependency's.
	pub fn with_directory(mut self, directory: PdsDirectory) -> Self {
		self.directory = directory;
		self
	}

	/// Where another account's repos are read.
	pub fn directory(&self) -> &PdsDirectory { &self.directory }

	/// Keep every fetched scene and blob in `cache`, so a later boot of any
	/// package naming one fetches nothing.
	pub fn with_cache(mut self, cache: BlobCache) -> Self {
		self.cache = cache;
		self
	}

	/// The repo this reads.
	pub fn pds(&self) -> &Pds { &self.pds }

	/// The folders of the repo this reads.
	pub fn folders(&self) -> &FolderStore { &self.folders }

	/// Where fetched blobs are kept.
	pub fn cache(&self) -> &BlobCache { &self.cache }

	/// The package store this loader's package reads its plain files through:
	/// a [`PdsStore`] of the same scope and record, through the same cache,
	/// a release's starting at the folders `package` was read with.
	pub fn package_store(&self, package: &LoadedPackage) -> BlobStore {
		BlobStore::new(self.pds_store(package))
	}

	/// The documents of `package`, as it was read, sharing the folders and
	/// the blobs this keeps.
	pub fn documents(&self, package: &LoadedPackage) -> Result<DocStore> {
		PackageDocStore::new(self.pds_store(package))
			.at(package.body().try_get::<RootFolder>()?)
			.xmap(DocStore::new)
			.xok()
	}

	fn pds_store(&self, package: &LoadedPackage) -> PdsStore {
		let store = PdsStore::new(
			self.pds.clone(),
			package.package().name.clone(),
			package.variant().clone(),
		)
		.with_folders(self.folders.clone())
		.with_cache(self.cache.clone());
		if package.variant().is_release()
			&& let Ok(root) = package.body().try_get::<RootFolder>()
		{
			store.hold_root(root.map(|root| root.0));
		}
		store
	}

	/// Read the package `name` at its `variant`: the package record of a
	/// branch with the patches its author keeps on it ([`BranchPatches`]), or
	/// a release with those it froze entering an instance, `latest` checked
	/// against the version it names.
	///
	/// ## Errors
	/// Errors with a [`MissingPackage`] when the repo holds no such record, and
	/// when a record does not hash to the cid its repo answered with, when
	/// `latest` and its version disagree, and when the record is no package
	/// record.
	pub async fn read(
		&self,
		name: &PackageName,
		variant: &PackageVariant,
	) -> Result<LoadedPackage> {
		let (mut record, mut body) = self.read_body(name, variant).await?;
		// a folder missing beneath a record that moved is one an edit
		// retired as it was walked, so the record it left is read
		let tree = loop {
			let root = body.try_get::<RootFolder>()?.map(|root| root.0);
			match self.folders.tree(root.as_ref()).await {
				Ok(tree) => break tree,
				Err(err) if err.downcast_ref::<FolderMissing>().is_some() => {
					let (moved, next) = self.read_body(name, variant).await?;
					if moved.cid == record.cid {
						return Err(err);
					}
					(record, body) = (moved, next);
				}
				Err(err) => return Err(err),
			}
		};
		if let Some(store) = &self.store
			&& (store.name(), store.variant()) == (name, variant)
		{
			match variant.is_release() {
				true => store.hold_root(tree.root.clone()),
				// a branch's working files are another record's
				false => store.forget_root(),
			}
		}
		let patches = match variant {
			PackageVariant::Branch(branch) => {
				BranchPatches::read(&self.pds, branch).await?
			}
			// a release's scenes are resolved, all but what enters an instance
			_ => BranchPatches::frozen(
				&body.try_get::<KeptPatches>()?.unwrap_or_default(),
			)?,
		};
		LoadedPackage::new(record, variant.clone(), body, tree.files, patches)
	}

	/// The record of `name` at its `variant`, a branch's package record or a
	/// release's, verified.
	async fn read_body(
		&self,
		name: &PackageName,
		variant: &PackageVariant,
	) -> Result<(StrongRef, EntityBodyRecord)> {
		match variant {
			PackageVariant::Branch(_) => {
				self.read_record(&PackageRecord::COLLECTION, name, variant)
					.await
			}
			PackageVariant::Version(_) => {
				self.read_record(&ReleaseRecord::COLLECTION, name, variant)
					.await
			}
			PackageVariant::Latest => self.read_latest(name).await,
		}
	}

	/// The loader of the dependency `key` and its package, read from the pin
	/// `dependency` holds and verified: the record read must be the one its
	/// pin names, a release never rewritten and a branch not moved since the
	/// dependent compiled, whose records hold what the compile read of it. A
	/// release pinned in a space this loader holds no credential for, or
	/// cannot read, reads the published copy, the same bytes at the same
	/// rkey of the public repo.
	///
	/// ## Errors
	/// Errors when the dependency is unresolved, when its record reads
	/// nowhere, and when the record no longer hashes to its pin.
	pub async fn dependency(
		&self,
		key: &PackageName,
		dependency: &Dependency,
	) -> Result<(Self, LoadedPackage)> {
		let Some(pin) = &dependency.resolved else {
			bevybail!(
				"the dependency `{key}` is unresolved: compile the package again"
			);
		};
		let uri = &pin.record.uri;
		let (name, variant) =
			PackageVariant::of_record(uri.collection(), uri.rkey())?;
		let space = self.directory.repo(&self.pds, uri.did(), uri.scope())?;
		let read = match space {
			Some(pds) => match self.read_pin(pds, &name, &variant, pin).await {
				Ok(read) => Ok(read),
				// the public repo holds releases alone
				Err(err)
					if uri.scope() != &RepoScope::Public
						&& variant.is_release() =>
				{
					debug!("`{key}` reads its published copy: {err}");
					let public =
						self.directory.public_of(&self.pds, uri.did())?;
					self.read_pin(public, &name, &variant, pin).await.map_err(
						|public_err| {
							bevyhow!(
								"{err}, nor its published copy: {public_err}"
							)
						},
					)
				}
				Err(err) => Err(err),
			},
			None if !variant.is_release() => Err(bevyhow!(
				"`{uri}` is a branch, read from its space alone, and this \
				 loader holds no credential for it"
			)),
			None => {
				let public = self.directory.public_of(&self.pds, uri.did())?;
				self.read_pin(public, &name, &variant, pin).await
			}
		};
		read.map_err(|err| bevyhow!("the dependency `{key}`: {err}"))
	}

	/// The package `name` at `variant` from `pds`, through this loader's
	/// cache and directory, checked against `pin`.
	async fn read_pin(
		&self,
		pds: Pds,
		name: &PackageName,
		variant: &PackageVariant,
		pin: &ResolvedDependency,
	) -> Result<(Self, LoadedPackage)> {
		let loader = Self {
			folders: FolderStore::new(pds.clone()),
			pds,
			store: None,
			..self.clone()
		};
		let package =
			loader.read_pinned(name, variant, &pin.record.cid).await?;
		(loader, package).xok()
	}

	/// The documents the document at `path` of `package` references
	/// ([`Imports`]), read off its scene record; none where its record names
	/// none.
	///
	/// ## Errors
	/// Errors when `path` is no document of `package`, or its scene record
	/// does not read.
	pub async fn imports(
		&self,
		package: &LoadedPackage,
		path: &FwdPath,
	) -> Result<Imports> {
		let scene = package.files().scene(path).ok_or_else(|| {
			bevyhow!("`{path}` is no document of its package")
		})?;
		self.scene_record(&scene.record)
			.await?
			.body()
			.try_get::<Imports>()?
			.unwrap_or_default()
			.xok()
	}

	/// The scene record `scene` names, read once: a record is named by its
	/// content, so an edit of a package reads again only the scenes that
	/// changed since the last.
	///
	/// ## Errors
	/// Errors when the repo holds no such record, or another at its key.
	pub(crate) async fn scene_record(
		&self,
		scene: &SceneKey,
	) -> Result<Arc<SceneRecord>> {
		let kept = || self.scenes.read().unwrap().get(&scene.cid).cloned();
		if let Some(record) = kept() {
			return record.xok();
		}
		let _fetching = self.fetching.lock(scene.cid.as_str()).await;
		if let Some(record) = kept() {
			return record.xok();
		}
		let named = self.pds.scene_ref(scene);
		let found = self
			.pds
			.get::<SceneRecord>(named.uri.rkey())
			.await?
			.ok_or_else(|| bevyhow!("no scene record at `{}`", named.uri))?;
		if found.cid != scene.cid {
			bevybail!(
				"the scene record at `{}` is {}, not the {} its package names",
				named.uri,
				found.cid,
				scene.cid
			);
		}
		let record = Arc::new(found.value);
		self.scenes
			.write()
			.unwrap()
			.insert(scene.cid.clone(), record.clone());
		record.xok()
	}

	/// Drop every scene record kept that `files` does not name, so a server
	/// taking edits holds one package's scenes and not each it ever had.
	pub(crate) fn retain_scenes(&self, files: &FileIndex) {
		let named = files
			.scenes()
			.map(|(_, scene)| &scene.record.cid)
			.collect::<HashSet<_>>();
		self.scenes
			.write()
			.unwrap()
			.retain(|cid, _| named.contains(cid));
	}

	/// [`read`](Self::read) a record that must be the version `pin` names,
	/// as a deploy names a release by its cid and a dependent its
	/// dependencies.
	///
	/// ## Errors
	/// Errors as [`read`](Self::read) does, and when the record read is
	/// another version than `pin`, naming both.
	pub async fn read_pinned(
		&self,
		name: &PackageName,
		variant: &PackageVariant,
		pin: &Cid,
	) -> Result<LoadedPackage> {
		let package = self.read(name, variant).await?;
		if &package.record.cid != pin {
			let since = match variant.is_release() {
				true => "it was rewritten since it was pinned",
				false => {
					"the branch moved since it was pinned: compile the \
					 dependent again"
				}
			};
			bevybail!(
				"`{}` is pinned at {pin} but reads {}: {since}",
				package.record.uri,
				package.record.cid
			);
		}
		package.xok()
	}

	/// The record of `name` at its `variant` in `collection`, verified.
	async fn read_record(
		&self,
		collection: &Nsid,
		name: &PackageName,
		variant: &PackageVariant,
	) -> Result<(StrongRef, EntityBodyRecord)> {
		let rkey = variant.rkey(name);
		let entry =
			self.pds
				.get_record(collection, &rkey)
				.await?
				.ok_or_else(|| {
					let hint = match variant.is_release() {
						true => "release it (`beet release`)",
						false => "compile it (`beet compile`)",
					};
					MissingPackage {
						repo: self.pds.describe(),
						collection: collection.clone(),
						rkey: rkey.clone(),
						hint,
					}
				})?;
		let found = entry.value.cid();
		if found != entry.cid {
			bevybail!(
				"`{}` was answered as {} but hashes to {found}",
				entry.uri,
				entry.cid
			);
		}
		let reference = entry.strong_ref();
		let body = EntityBodyRecord::try_from(Value::from(entry.value))?;
		(reference, body).xok()
	}

	/// `latest`, which must be byte for byte the version it names.
	async fn read_latest(
		&self,
		name: &PackageName,
	) -> Result<(StrongRef, EntityBodyRecord)> {
		let collection = ReleaseRecord::COLLECTION;
		let (latest, body) = self
			.read_record(&collection, name, &PackageVariant::Latest)
			.await?;
		let version = body.get::<Package>()?.version;
		let (named, _) = self
			.read_record(
				&collection,
				name,
				&PackageVariant::Version(version.clone()),
			)
			.await?;
		if named.cid != latest.cid {
			bevybail!(
				"`{}` names version {version} as {}, but `{}` is {}: a \
				 release was rewritten",
				latest.uri,
				latest.cid,
				named.uri,
				named.cid
			);
		}
		(named, body).xok()
	}

	/// Every release of `package` in `repo` with no prerelease, oldest first,
	/// `latest` left out, each by the version its rkey names, so one whose
	/// body no longer reads is still listed.
	///
	/// ## Errors
	/// Errors when the repo cannot be listed or an rkey names no version.
	pub async fn releases(
		repo: &Pds,
		package: &PackageName,
	) -> Result<Vec<RecordEntry>> {
		let prefix = format!("{package}:");
		let mut releases =
			repo.list_records(&ReleaseRecord::COLLECTION)
				.await?
				.into_iter()
				.filter(|entry| {
					entry.uri.rkey().as_str().strip_prefix(&prefix).is_some_and(
						|version| version != PackageVariant::LATEST,
					)
				})
				.map(|entry| (Self::version_of(&entry)?, entry).xok())
				.collect::<Result<Vec<_>>>()?
				.into_iter()
				.filter(|(version, _)| !version.is_prerelease())
				.collect::<Vec<_>>();
		releases.sort_by(|(a, _), (b, _)| a.cmp(b));
		releases
			.into_iter()
			.map(|(_, entry)| entry)
			.collect::<Vec<_>>()
			.xok()
	}

	/// The version the rkey of a release names, `<package>:<version>`.
	///
	/// ## Errors
	/// Errors when it names none.
	pub fn version_of(entry: &RecordEntry) -> Result<Version> {
		let rkey = entry.uri.rkey().as_str();
		let version = rkey.split_once(':').map_or(rkey, |(_, version)| version);
		Version::parse(version).map_err(|err| bevyhow!("{}: {err}", entry.uri))
	}

	/// Whether a release of `package` this repo still holds shipped the content
	/// `cid` at `path`, the newest asked first.
	///
	/// ## Errors
	/// Errors when the repo cannot be listed or a release does not read.
	pub async fn released_file(
		&self,
		package: &PackageName,
		path: &FwdPath,
		cid: &Cid,
	) -> Result<bool> {
		for entry in Self::releases(&self.pds, package).await?.into_iter().rev()
		{
			let root = EntityBodyRecord::try_from(entry.value)?
				.try_get::<RootFolder>()?
				.map(|root| root.0);
			if self
				.folders
				.file(root.as_ref(), path)
				.await?
				.is_some_and(|file| file.blob.cid == *cid)
			{
				return true.xok();
			}
		}
		false.xok()
	}

	/// The blob `cid`, `path` the file it is of for an error, from the cache
	/// or else fetched and kept.
	pub(crate) async fn blob(
		&self,
		cid: &Cid,
		path: &str,
	) -> Result<(Bytes, bool)> {
		self.cache
			.get(&self.pds, cid)
			.await
			.map(|blob| (blob.bytes, blob.fetched))
			.map_err(|err| bevyhow!("`{path}`: {err}"))
	}
}

/// A repo holds no record of a package at the variant asked for, the error a
/// caller matches to tell a package never compiled there from one that does
/// not read.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{repo} holds no `{collection}` at `{rkey}`: {hint}")]
pub struct MissingPackage {
	/// The repo, as it describes itself.
	pub repo: String,
	/// The collection looked in.
	pub collection: Nsid,
	/// The key looked for.
	pub rkey: Rkey,
	/// How such a record comes to be.
	pub hint: &'static str,
}

/// A package record or a release as a runtime reads it, verified: its
/// documents' scenes, their load sets, its files and the entry it runs.
#[derive(Debug, Clone)]
pub struct LoadedPackage {
	/// The record read, the version a deploy or a rollback names.
	record: StrongRef,
	/// The package's variant it is, a branch or a release.
	variant: PackageVariant,
	package: Package,
	entry: FwdPath,
	/// Every file by its path, a document's scene and load set beside it.
	files: Arc<FileIndex>,
	/// Every path whose document compiled to each scene body, in order.
	scene_paths: Arc<HashMap<Cid, Vec<FwdPath>>>,
	/// The first path whose file is each blob.
	blob_paths: Arc<HashMap<Cid, FwdPath>>,
	/// The body whole, the package meta every plugin hoisted beside these.
	body: EntityBodyRecord,
	/// A branch's patches, laid over its scenes as they load; for a
	/// release, whose scenes are already resolved, only those entering an
	/// instance ([`BranchPatches::frozen`]).
	patches: Arc<BranchPatches>,
}

impl LoadedPackage {
	fn new(
		record: StrongRef,
		variant: PackageVariant,
		body: EntityBodyRecord,
		files: FileIndex,
		patches: BranchPatches,
	) -> Result<Self> {
		let package = body.get::<Package>().map_err(|err| {
			bevyhow!("`{}` is no package record: {err}", record.uri)
		})?;
		let entry = body
			.try_get::<EntryDocument>()?
			.ok_or_else(|| {
				bevyhow!(
					"`{}` names no entry document: compile it again",
					record.uri
				)
			})?
			.0;
		let mut scene_paths = HashMap::<Cid, Vec<FwdPath>>::default();
		for (path, scene) in files.scenes() {
			scene_paths
				.entry(scene.record.body.clone())
				.or_default()
				.push(path.clone());
		}
		let mut blob_paths = HashMap::<Cid, FwdPath>::default();
		for (path, blob) in files.blobs() {
			blob_paths
				.entry(blob.cid.clone())
				.or_insert_with(|| path.clone());
		}
		Self {
			files: Arc::new(files),
			scene_paths: Arc::new(scene_paths),
			blob_paths: Arc::new(blob_paths),
			record,
			variant,
			package,
			entry,
			body,
			patches: Arc::new(patches),
		}
		.xok()
	}

	/// The patches laid over this branch's scenes as they load, for a
	/// release only those entering an instance.
	pub fn patches(&self) -> &BranchPatches { &self.patches }

	/// The record read.
	pub fn record(&self) -> &StrongRef { &self.record }

	/// The key its documents are held and their schemas registered under,
	/// [`LinkedPackage::key`].
	///
	/// [`LinkedPackage::key`]: crate::prelude::LinkedPackage::key
	pub fn key(&self) -> PackageKey {
		PackageKey::new(
			self.record.uri.did(),
			&self.package.name,
			&self.variant,
		)
	}

	/// The package's variant it is, a branch or a release.
	pub fn variant(&self) -> &PackageVariant { &self.variant }

	/// The package's identity.
	pub fn package(&self) -> &Package { &self.package }

	/// The document a runtime activates.
	pub fn entry(&self) -> &FwdPath { &self.entry }

	/// Every file by its path, a document's scene and load set beside it.
	pub fn files(&self) -> &FileIndex { &self.files }

	/// The record's body, the package meta a plugin reads.
	pub fn body(&self) -> &EntityBodyRecord { &self.body }

	/// Each dependency by the prefix documents name it by, each pinned.
	///
	/// ## Errors
	/// Errors when the record's dependencies do not read.
	pub fn dependencies(&self) -> Result<Dependencies> {
		self.body
			.try_get::<Dependencies>()
			.map(Option::unwrap_or_default)
	}

	/// What the package exports, by the name a dependent writes.
	///
	/// ## Errors
	/// Errors when its exports do not read or name no file of it.
	pub fn exported_names(&self) -> Result<ExportedNames> {
		self.body
			.try_get::<Exports>()?
			.unwrap_or_default()
			.names(&self.files)
			.map_err(|err| bevyhow!("`{}`: {err}", self.package.name))
	}

	/// The document `document` names and the content id of the scene it
	/// shows, its extension completed where it was left off: its compiled
	/// body's cid, or where a branch patches it that body with the patches
	/// laid over it ([`BranchPatches::shown`]).
	///
	/// ## Errors
	/// Errors when it names no document of the package, or names two by
	/// leaving off an extension they differ by.
	pub fn scene(&self, document: &DocPath) -> Result<(FwdPath, Cid)> {
		let path = document.fwd_path()?;
		let found = self
			.files
			.completions(&path)
			.into_iter()
			.filter_map(|path| {
				let body = self.files.scene(&path)?.record.body.clone();
				Some((path, body))
			})
			.collect::<Vec<_>>();
		match found.as_slice() {
			[(path, body)] => {
				(path.clone(), self.patches.shown(path, body)).xok()
			}
			[] => {
				bevybail!("no document at `{path}` in `{}`", self.package.name)
			}
			many => bevybail!(
				"`{path}` names {}: write the extension",
				many.iter()
					.map(|(path, _)| format!("`{path}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// Whether `path` is a document of the package, compiled into a scene:
	/// a file no parser of the compiling binary reads is a plain file.
	pub fn is_document(&self, path: &FwdPath) -> bool {
		self.files.scene(path).is_some()
	}

	/// The set one round trip fetches when `path` is a load root.
	///
	/// ## Errors
	/// Errors when the package holds none for it.
	pub fn load_set(&self, path: &FwdPath) -> Result<&LoadSet> {
		self.files.load_set(path).ok_or_else(|| {
			bevyhow!(
				"`{}` holds no load set for `{path}`: compile it again",
				self.record.uri
			)
		})
	}

	/// Every document whose scene is the body `cid`, one in the usual case,
	/// in path order.
	pub fn documents_of(&self, cid: &Cid) -> &[FwdPath] {
		self.scene_paths
			.get(cid)
			.map(Vec::as_slice)
			.unwrap_or_default()
	}

	/// Whether one of this package's scenes or files is the blob `cid`, so
	/// its repo holds it.
	pub fn holds(&self, cid: &Cid) -> bool {
		self.scene_paths.contains_key(cid) || self.blob_paths.contains_key(cid)
	}

	/// The path whose scene or file is the blob `cid`, for an error to name.
	pub fn path_of(&self, cid: &Cid) -> String {
		self.documents_of(cid)
			.first()
			.or_else(|| self.blob_paths.get(cid))
			.map(|path| path.to_string())
			.unwrap_or_else(|| cid.to_string())
	}
}
