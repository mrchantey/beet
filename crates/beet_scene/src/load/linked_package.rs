//! [`LinkedPackage`]: the loaded package a tree's references bind to.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::system::SystemParam;

/// The package a tree's [`Instance`]s bind to: its record, read and verified,
/// and the loader fetching its scenes. Landed on an entry's root by its load,
/// and carried onto the root of a tree built apart from it (a page rendering
/// for one request) by whatever builds it.
///
/// Linking binds an instance to its scene by path through the package's [`FileIndex`]:
/// fetched once, parsed once, however many instances, each scene held as an
/// [`InstancePrefab`] keyed by its path and cid in [`PrefabCache`], so a cid
/// never invalidates. [`load`](Self::load) fetches one load set in one round
/// trip, refusing it first when this binary does not meet its requirement.
///
/// Each dependency its record pins is linked with it, read and verified
/// through the same loader ([`PackageLoader::dependency`]), so an instance naming a
/// document through a dependency's prefix binds to the file that name is
/// exported from, in the dependency ([`locate`](Self::locate)), and what that
/// document references binds within the dependency in turn. A load set
/// naming a dependency's scenes fetches each from the dependency's repo in
/// the same round trip.
///
/// On an entry's root it watches its package: a change to the record it was
/// read from relinks it and reloads every instance of what changed (see
/// [`PackageWatchPlugin`]). Beside it lands the [`UpstreamRecord`] the
/// records of the tree beneath it follow ([`upstream`](Self::upstream)). Where
/// [`SceneStorePlugin`] is installed, the [`DocStore`] of its documents lands
/// too, which [`DocStoreQuery`] lays each [`DocFolder`] over.
#[derive(Debug, Clone, Component)]
#[component(on_insert = hook_ext::component_hook(|linked: &LinkedPackage| {
	let upstream = linked.upstream().ok();
	move |entity: &mut EntityCommands| {
		if let Some(upstream) = upstream {
			entity.insert(upstream);
		}
	}
}))]
pub struct LinkedPackage {
	loader: PackageLoader,
	package: Arc<LoadedPackage>,
	/// The package's source files where they are at hand, a source launch's
	/// directory, which a held scene reads its positions from.
	sources: Option<PackageFiles>,
	/// The source directory the package was compiled from and its folder
	/// there, where it was compiled here: a source launch's own, and each path
	/// dependency's of it.
	directory: Option<(BlobStore, FwdPath)>,
	/// Each dependency, linked from its pin, by the prefix documents name it
	/// by.
	dependencies: Arc<BTreeMap<PackageName, LinkedDependency>>,
}

/// One dependency of a [`LinkedPackage`]: the package linked from its pin,
/// and the names it exports.
#[derive(Debug, Clone)]
struct LinkedDependency {
	linked: LinkedPackage,
	names: Arc<ExportedNames>,
}

/// The package the references beneath bind to where it is not the one linked
/// above: a dependency's, on what an instance of one of its documents built, and
/// the package that instance was authored in, on each slot child it was given,
/// which a dependency's scene holds but its author wrote.
#[derive(Debug, Clone, Component)]
pub(crate) struct PackageScope(pub LinkedPackage);

/// On an entry's root: the package it runs is compiled here, from `source`'s
/// entry at `entry`, and compiled again when a source changes, through the
/// same compiler, which holds each document it lowered (see
/// [`PackageWatchPlugin`]). Landed before the first compile, so a launch
/// whose sources do not compile yet links and builds once they do.
#[cfg(feature = "compile")]
#[derive(Clone, Component)]
pub struct SourceCompile {
	/// The compiler, shared so each compile reuses what the last lowered.
	pub compiler: PackageCompiler,
	/// The source directory.
	pub source: BlobStore,
	/// The entry in `source`.
	pub entry: FwdPath,
	/// The cache the package's blobs are fetched through.
	pub cache: BlobCache,
	/// This process's place among those using the directory the compiler
	/// writes, `None` where no other can.
	pub lock: Option<PdsLock>,
	/// The form this compiles to beside the process holding the directory,
	/// `None` where there was none as it began.
	apart: Option<ApartCompile>,
}

/// The form in memory a package compiles to where another process holds the
/// directory its compiler writes, until this process takes it over
/// ([`PackageLoader::apart_pds`]).
#[cfg(feature = "compile")]
#[derive(Debug, Clone)]
pub struct ApartCompile {
	/// The form as the compiler writes it.
	pub(super) form: Pds,
	/// The form as the package is linked from it: one refusing what its pages
	/// write, and the directory's once it is taken over.
	pub(super) pages: Pds,
	/// When `pages` becomes the directory's.
	pub(super) takeover: PdsTakeover,
}

/// What a compile of a package found before writing any of it
/// ([`SourceCompile::prepare`]).
#[cfg(feature = "compile")]
#[derive(Debug)]
pub enum PreparedCompile {
	/// The compiled form is what its sources compile to, so there is nothing
	/// to write.
	Current(CompileReport),
	/// It is not, does not compile or was not looked at, so it is due a
	/// compile here: held until dropped where another process could write it.
	Due(Option<PdsWriter>),
}

#[cfg(feature = "compile")]
impl SourceCompile {
	/// Compile the entry at `entry` in `source` through `compiler` to run it
	/// on this machine, fetching through `cache`.
	pub fn new(
		compiler: PackageCompiler,
		source: BlobStore,
		entry: FwdPath,
		cache: BlobCache,
	) -> Self {
		Self {
			compiler: compiler.with_runs_on(Platform::host()),
			source,
			entry,
			cache,
			lock: None,
			apart: None,
		}
	}

	/// Write under `lock`, the place among the directory's processes of the
	/// PDS its compiler writes ([`PackageLoader::shared_pds`]).
	pub fn with_lock(mut self, lock: Option<PdsLock>) -> Self {
		self.lock = lock;
		self
	}

	/// Compile to `apart` until this process takes the directory over, which
	/// the first [`compile_changed`](Self::compile_changed) to hold it does.
	pub fn with_apart(mut self, apart: ApartCompile) -> Self {
		self.apart = Some(apart);
		self
	}

	/// The form this compiles to beside the process holding the directory,
	/// `None` where it compiles into the directory.
	fn apart(&self) -> Option<&ApartCompile> {
		self.apart
			.as_ref()
			.filter(|apart| !apart.takeover.is_taken())
	}

	/// Whether this compiles to a form of its own, which keeps nothing its
	/// pages write.
	pub fn is_apart(&self) -> bool { self.apart().is_some() }

	/// The form this compiles to is the directory's from now on, which holds
	/// what its sources compile to. Called holding the directory.
	pub(super) fn take_over(&self) {
		if let Some(apart) = self.apart() {
			apart.takeover.take();
		}
	}

	/// Whether the sources compile, writing nothing.
	#[cfg(feature = "std")]
	pub(super) async fn compiles(&self) -> bool {
		self.compiler
			.dry()
			.compile_current(&self.source, &self.entry)
			.await
			.inspect_err(|err| {
				debug!("`{}` does not compile: {err}", self.entry)
			})
			.is_ok()
	}

	/// Whether the compiled form is what the sources compile to, read without
	/// holding the package, and where it is not, the hold to write it, waiting
	/// for another process's write to end.
	///
	/// ## Errors
	/// Errors with a [`PdsHeld`] where it is not and another process serves
	/// the package.
	pub async fn prepare(&self) -> Result<PreparedCompile> {
		// nobody else writes the form of a process apart
		let Some(lock) = self.lock.as_ref().filter(|_| !self.is_apart()) else {
			return PreparedCompile::Due(None).xok();
		};
		match self
			.compiler
			.dry()
			.compile_current(&self.source, &self.entry)
			.await
		{
			Ok(report) if report.is_unchanged() => {
				return PreparedCompile::Current(report).xok();
			}
			Ok(_) => {}
			// reported by the compile that writes
			Err(err) => debug!("`{}` does not compile: {err}", self.entry),
		}
		PreparedCompile::Due(lock.write().await?.xsome()).xok()
	}

	/// Compile, holding the package only where there is something to write
	/// ([`prepare`](Self::prepare)).
	///
	/// ## Errors
	/// Errors when the package does not compile, and with a [`PdsHeld`] where
	/// there is something to write and another process serves the package,
	/// which compiles the same sources as they change.
	pub async fn compile(&self) -> Result<CompileReport> {
		self.compile_prepared(self.prepare().await?).await
	}

	/// Compile what [`prepare`](Self::prepare) found due, under its hold.
	async fn compile_prepared(
		&self,
		prepared: PreparedCompile,
	) -> Result<CompileReport> {
		match prepared {
			PreparedCompile::Current(report) => report.xok(),
			PreparedCompile::Due(_writer) => {
				let compiler = match self.apart() {
					Some(apart) => self.compiler.over(apart.form.clone()),
					None => self.compiler.clone(),
				};
				compiler.compile_current(&self.source, &self.entry).await
			}
		}
	}

	/// [`compile`](Self::compile), then link the package record of the branch
	/// compiled, its sources at hand.
	///
	/// ## Errors
	/// Errors as [`compile`](Self::compile) does, and when the record does not
	/// read.
	pub async fn link(&self) -> Result<LinkedPackage> {
		self.open(self.compile().await?).await
	}

	/// [`link`](Self::link) from what [`prepare`](Self::prepare) found.
	///
	/// ## Errors
	/// Errors as [`link`](Self::link) does.
	pub async fn link_prepared(
		&self,
		prepared: PreparedCompile,
	) -> Result<LinkedPackage> {
		self.open(self.compile_prepared(prepared).await?).await
	}

	/// Link the package record `report` is of.
	pub(crate) async fn open(
		&self,
		report: CompileReport,
	) -> Result<LinkedPackage> {
		let name = report.package.name.clone();
		let pages = match &self.apart {
			Some(apart) => &apart.pages,
			None => self.compiler.pds(),
		};
		LinkedPackage::open(
			self.compiler
				.over(pages.clone())
				.loader(name.as_str(), self.cache.clone())?,
			&name,
			&PackageVariant::Branch(report.branch),
		)
		.await?
		.with_sources(PackageFiles::of_entry(&self.source, &self.entry))
		.with_directory(
			self.source.clone(),
			self.entry.parent().unwrap_or_default(),
		)
	}

	/// Whether `event` changed one of the sources: a path of the source
	/// directory that is not hidden, its `.beet/` compiled form among them.
	pub fn source_changed(&self, event: &BlobEvent) -> bool {
		self.source.shows_change(event)
	}
}

#[cfg(feature = "compile")]
impl core::fmt::Debug for SourceCompile {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("SourceCompile")
			.field("source", &self.source.describe())
			.field("entry", &self.entry)
			.finish()
	}
}

/// What one [`LinkedPackage::load`] did, by blob cid.
#[derive(Debug, Default, Clone)]
pub struct LoadReport {
	/// Fetched from the PDS, then kept.
	pub fetched: Vec<Cid>,
	/// Read from the cache.
	pub cached: Vec<Cid>,
	/// Already held as a prefab, so not read at all.
	pub held: Vec<Cid>,
}

impl LinkedPackage {
	/// Link `package`, read by `loader`, with each dependency its record
	/// pins, linked in turn.
	///
	/// ## Errors
	/// Errors as [`PackageLoader::dependency`] does for any dependency, when
	/// one's exports do not read, and on a dependency cycle.
	pub fn link(
		loader: PackageLoader,
		package: LoadedPackage,
	) -> SendBoxedFuture<Result<Self>> {
		Self::link_within(loader, package, Vec::new())
	}

	/// [`link`](Self::link), `visiting` the keys of the packages depending
	/// on this one, refusing a cycle before its pin is read, since no record
	/// of a cycle can hold every pin it names.
	fn link_within(
		loader: PackageLoader,
		package: LoadedPackage,
		mut visiting: Vec<PackageKey>,
	) -> SendBoxedFuture<Result<Self>> {
		Box::pin(async move {
			visiting.push(package.key());
			let mut dependencies = BTreeMap::new();
			for (prefix, dependency) in package.dependencies()?.0 {
				if let Some(pin) = &dependency.resolved {
					let key = PackageKey::of_record(&pin.record.uri)?;
					if visiting.contains(&key) {
						bevybail!(
							"a dependency cycle: {} depends on `{key}`",
							visiting
								.iter()
								.map(|key| format!("`{key}`"))
								.collect::<Vec<_>>()
								.join(" depends on ")
						);
					}
				}
				let (loader, package) =
					loader.dependency(&prefix, &dependency).await?;
				let names = Arc::new(package.exported_names()?);
				let linked =
					Self::link_within(loader, package, visiting.clone())
						.await?;
				dependencies.insert(prefix, LinkedDependency { linked, names });
			}
			Self {
				loader,
				package: Arc::new(package),
				sources: None,
				directory: None,
				dependencies: Arc::new(dependencies),
			}
			.xok()
		})
	}

	/// The record read again, linked as this one is, `None` when neither it
	/// nor its branch's patches moved since it was read.
	///
	/// ## Errors
	/// Errors as [`PackageLoader::read`] does.
	pub async fn reread(&self) -> Result<Option<Self>> {
		let package = self
			.loader
			.read(&self.package.package().name, self.package.variant())
			.await?;
		if package.record().cid == self.package.record().cid
			&& package.patches() == self.package.patches()
		{
			return Ok(None);
		}
		let mut relinked = Self::link(self.loader.clone(), package).await?;
		relinked.sources = self.sources.clone();
		if let Some((directory, folder)) = self.directory.clone() {
			relinked = relinked.with_directory(directory, folder)?;
		}
		relinked.xsome().xok()
	}

	/// With the package's source files at hand, so each scene it holds names
	/// `path:line:col` for what its instances build, as a parsed document does: a
	/// source launch's, whose directory is the branch it compiled.
	pub fn with_sources(mut self, sources: PackageFiles) -> Self {
		self.sources = Some(sources);
		self
	}

	/// With the source directory the package was compiled from, its own at
	/// `folder`, and so each path dependency's, located as the compile did.
	///
	/// ## Errors
	/// Errors where a path dependency is in a directory `directory` cannot
	/// reach.
	pub fn with_directory(
		mut self,
		directory: BlobStore,
		folder: FwdPath,
	) -> Result<Self> {
		let mut dependencies = self.dependencies.as_ref().clone();
		for (prefix, declared) in self.package.dependencies()?.0 {
			let (Some(path), Some(dependency)) =
				(&declared.path, dependencies.get_mut(&prefix))
			else {
				continue;
			};
			let (directory, folder) = directory.package_at(&folder, path)?;
			dependency.linked = dependency
				.linked
				.clone()
				.with_directory(directory, folder)?;
		}
		self.dependencies = Arc::new(dependencies);
		self.directory = Some((directory, folder));
		self.xok()
	}

	/// Where the package's documents run their processes, `None` where it was
	/// not compiled from a source directory.
	pub(crate) fn source_directory(&self) -> Option<SourceDirectory> {
		let (directory, folder) = self.directory.as_ref()?;
		match folder.is_empty() {
			true => directory.clone(),
			false => directory.with_subfolder(folder.clone()),
		}
		.xmap(SourceDirectory)
		.xsome()
	}

	/// Read the package `name` at its `variant` through `loader`, and link
	/// it.
	///
	/// ## Errors
	/// Errors as [`PackageLoader::read`] and [`link`](Self::link) do.
	pub async fn open(
		loader: PackageLoader,
		name: &PackageName,
		variant: &PackageVariant,
	) -> Result<Self> {
		let package = loader.read(name, variant).await?;
		Self::link(loader, package).await
	}

	/// Compile the package whose entry is `entry` in the source directory
	/// `source` into its own `.beet/pds/` ([`PackageLoader::local_pds`]),
	/// then link the package record of `main`: what a runtime with the
	/// compiler does at launch, and what a test of a package does.
	///
	/// ## Errors
	/// Errors when the package does not compile or its record does not read.
	#[cfg(feature = "compile")]
	pub async fn compile(
		world: &AsyncWorld,
		source: &BlobStore,
		entry: &FwdPath,
		cache: BlobCache,
	) -> Result<Self> {
		let (pds, lock) = PackageLoader::shared_pds(source).await?;
		let compiler = world
			.with(|world: &mut World| PackageCompiler::of_world(world, pds))
			.await;
		let entry = compiler.entry_of(source, entry).await?;
		SourceCompile::new(compiler, source.clone(), entry, cache)
			.with_lock(lock)
			.link()
			.await
	}

	/// Compile the documents of `store` as one package and link it, for a tree
	/// built by hand rather than launched, ie a test: an empty `main.bsx` entry
	/// is written beside them where the store holds no entry. Insert the
	/// answer beside the store on the tree's root.
	///
	/// ## Errors
	/// Errors as [`compile`](Self::compile) does.
	#[cfg(feature = "compile")]
	pub async fn compile_documents(
		world: &AsyncWorld,
		store: &BlobStore,
	) -> Result<Self> {
		let entry = fwd_path!("main.bsx");
		if !store.exists(&entry).await? {
			store.insert(&entry, "<Entity/>").await?;
		}
		Self::compile(world, store, &entry, BlobCache::new(BlobStore::temp()))
			.await
	}

	/// Load the entry's set, then land this package on `root` and activate
	/// the entry onto it, so its [`Ready`] fires once the entry, and every
	/// instance it loads, has built.
	///
	/// ## Errors
	/// Errors when the entry's set is refused or does not load, and when the
	/// entry does not build, a fault raised on `root` as it lands included
	/// ([`TemplateError`]).
	pub async fn build_entry(
		&self,
		world: &AsyncWorld,
		root: Entity,
	) -> Result {
		let entry = DocPath::from(self.package.entry().clone());
		let prefab = self.prefab(world, &entry).await?;
		let linked = self.clone();
		world
			.with(move |world: &mut World| -> Result {
				linked.land_version(world, root);
				world
					.entity_mut(root)
					.insert(linked)
					.insert_template(InstanceTemplate::entry(prefab))?;
				world.flush();
				// what its load refused past the build itself, ie two routes
				// that clash
				match world.get::<TemplateError>(root) {
					Some(failed) => Err(failed.error.clone().into()),
					None => Ok(()),
				}
			})
			.await
	}

	/// Give the runtime's [`RuntimeConfig`] the version this package declares,
	/// about to be linked on the entry's `root`, before the entry patches what
	/// it says itself. Leaves it alone where the package linked there declared
	/// the same, none included.
	pub(crate) fn land_version(&self, world: &mut World, root: Entity) {
		let version = self.package.declared_version();
		let linked = world
			.get::<Self>(root)
			.and_then(|linked| linked.package.declared_version());
		if version != linked
			&& let Some(mut config) = world.get_resource_mut::<RuntimeConfig>()
		{
			config.version = version.map(|version| version.to_string().into());
		}
	}

	/// Each document drawn as `document` is whose last version that compiled
	/// stands in for what was last written, itself first, and why that did
	/// not: every member of its load set, ie a card a layout holds.
	///
	/// ## Errors
	/// Errors as [`locate`](Self::locate) does.
	pub fn outdated(
		&self,
		document: &DocPath,
	) -> Result<Vec<(FwdPath, SmolStr)>> {
		let (owner, local) = self.locate(document)?;
		let package = owner.package();
		let (path, _) = package.scene(&local)?;
		let warnings = package.compile_warnings();
		let files = package.files();
		let members = files.load_set(&path).map(|set| &set.scenes);
		let mut outdated = warnings
			.failed_documents()
			.filter(|(failed, _)| {
				warnings
					.failed_document(failed)
					.is_some_and(|(_, stand_in)| *stand_in == StandIn::LastGood)
			})
			.filter(|(failed, _)| {
				**failed == path
					|| files.scene(failed).zip(members).is_some_and(
						|(scene, members)| members.contains(&scene.record.body),
					)
			})
			.map(|(failed, reason)| (failed.clone(), reason.clone()))
			.collect::<Vec<_>>();
		outdated.sort_by_key(|(failed, _)| *failed != path);
		outdated.xok()
	}

	/// The key this package's documents are held under in [`PrefabCache`]
	/// and register their schemas under in [`SchemaRegistry`]'s by-location
	/// index: its repo's did, its name and its variant, so one path in two
	/// packages, or in two versions of one, is two entries.
	pub fn key(&self) -> PackageKey { self.package.key() }

	/// The package the user's space for this one follows, by did: a branch's
	/// package record its branch, anything else the package's `latest`
	/// release.
	///
	/// ## Errors
	/// Errors when its did and name form no address.
	pub fn upstream(&self) -> Result<UpstreamRecord> {
		let address = self.address()?;
		match self.package.variant() {
			PackageVariant::Branch(branch) => {
				PackageAddress::parse(&format!("{address}#{branch}"))?
			}
			_ => address,
		}
		.xmap(UpstreamRecord::new)
		.xok()
	}

	/// Observer: lands the package's [`DocStore`] and the [`LinkedRepo`] it was
	/// read from beside it. An observer, not the component's own hook, so a
	/// binary reading no documents links none of what serves them.
	pub(crate) fn land_documents(
		ev: On<Insert<LinkedPackage>>,
		packages: Query<&LinkedPackage>,
		mut commands: Commands,
	) -> Result {
		let linked = packages.get(ev.entity)?;
		// what it was read from stands though its documents cannot open
		let mut entity = commands.entity(ev.entity);
		entity.insert(linked.repo()?);
		entity.insert(linked.documents()?);
		OK
	}

	/// Where the package was read from, landed beside this, with the copies of
	/// folders a release keeps.
	///
	/// ## Errors
	/// Errors when those copies or the package's collections do not read.
	pub fn repo(&self) -> Result<LinkedRepo> {
		LinkedRepo::new(
			self.loader.pds().clone(),
			self.package.package().name.clone(),
		)
		.with_frozen(
			self.package
				.body()
				.try_get::<FrozenFolders>()?
				.unwrap_or_default(),
		)
		.with_collections(
			&self
				.package
				.body()
				.try_get::<Collections>()?
				.unwrap_or_default(),
		)
		.xok()
	}

	/// The package by did and name, whatever release or branch is linked:
	/// what the user's home's grants to it are keyed by.
	///
	/// ## Errors
	/// Errors when its did and name form no address.
	pub fn address(&self) -> Result<PackageAddress> {
		let did = self.package.record().uri.did();
		let name = &self.package.package().name;
		PackageAddress::parse(&format!("@{did}/{name}"))
	}

	/// The package meta `T` of the package `document` is of, `None` where it
	/// holds none, with the document's path there.
	///
	/// ## Errors
	/// Errors as [`locate`](Self::locate) does, and when its `T` does not read.
	pub fn package_meta_of<T: LexiconDef + serde::de::DeserializeOwned>(
		&self,
		document: &DocPath,
	) -> Result<(FwdPath, Option<T>)> {
		let (owner, local) = self.locate(document)?;
		let (path, _) = owner.package().scene(&local)?;
		(path, owner.package().body().try_get::<T>()?).xok()
	}

	/// The frontmatter component `T` of `document`, as its package's folders
	/// list it, `None` where it holds none: no scene is fetched for it.
	///
	/// ## Errors
	/// Errors as [`locate`](Self::locate) does, and when its `T` does not read.
	pub fn document_meta<T: LexiconDef + serde::de::DeserializeOwned>(
		&self,
		document: &DocPath,
	) -> Result<Option<T>> {
		let (owner, local) = self.locate(document)?;
		let (path, _) = owner.package().scene(&local)?;
		owner
			.package()
			.files()
			.scene(&path)
			.and_then(|scene| scene.meta.get(T::DEF.as_str()).ok())
			.map(|value| value.clone().into_serde::<T>())
			.transpose()?
			.xok()
	}

	/// The package `document` is of and its path there: this package's
	/// own, else, through a dependency's prefix, the file the name after it
	/// is exported from, in that dependency, an extension left off
	/// completing.
	///
	/// ## Errors
	/// Errors when `document` names no document of this package and no name
	/// a dependency exports.
	pub fn locate(&self, document: &DocPath) -> Result<(Self, DocPath)> {
		let own = self.package.scene(document);
		if own.is_ok() {
			return (self.clone(), document.clone()).xok();
		}
		let path = document.fwd_path()?;
		let (prefix, name) = match path.as_str().split_once('/') {
			Some((prefix, name)) => (prefix, name),
			None => (path.as_str(), ""),
		};
		let Some((key, dependency)) = PackageName::parse(prefix)
			.ok()
			.and_then(|key| self.dependencies.get_key_value(&key))
		else {
			return own.map(|_| (self.clone(), document.clone()));
		};
		let name = FwdPath::new(name)?;
		let file = match dependency.names.get(&name) {
			Some(file) => file.clone(),
			None => match dependency.names.completions(&name).as_slice() {
				[found] => {
					dependency.names.get(found).cloned().unwrap_or_default()
				}
				[] => bevybail!("`{document}` names nothing `{key}` exports"),
				many => bevybail!(
					"`{document}` names {} of `{key}`: write the extension",
					many.iter()
						.map(|name| format!("`{key}/{name}`"))
						.collect::<Vec<_>>()
						.join(", ")
				),
			},
		};
		(dependency.linked.clone(), DocPath::from(file)).xok()
	}

	/// How this package names the document at `path` of `package`: its own by
	/// its path, one of a direct dependency's through its prefix, and `None`
	/// for one it has no name for. [`locate`](Self::locate)'s other way.
	pub fn name_document(
		&self,
		package: &PackageKey,
		path: &FwdPath,
	) -> Option<FwdPath> {
		if &self.key() == package {
			return path.clone().xsome();
		}
		self.dependencies
			.iter()
			.find(|(_, dependency)| &dependency.linked.key() == package)
			.and_then(|(prefix, dependency)| {
				dependency
					.names
					.iter()
					.find(|(_, file)| *file == path)
					.and_then(|(name, _)| {
						FwdPath::new(format!("{prefix}/{name}")).ok()
					})
			})
	}

	/// This package's documents, and each a direct dependency exports by the
	/// name [`name_document`](Self::name_document) gives it.
	fn documents(&self) -> Result<DocStore> {
		self.dependencies
			.iter()
			.try_fold(
				self.loader.documents(&self.package)?,
				|documents, (prefix, LinkedDependency { linked, names })| {
					documents
						.with_dependency(
							prefix.clone(),
							names.clone(),
							linked.loader.documents(&linked.package)?,
						)
						.xok::<BevyError>()
				},
			)
			.map(DocStore::new)
	}

	/// The direct dependency `key` names, `None` for a package this one names
	/// no document of, itself among them.
	pub(crate) fn dependency(&self, key: &PackageKey) -> Option<&Self> {
		self.dependencies
			.values()
			.map(|dependency| &dependency.linked)
			.find(|linked| &linked.key() == key)
	}

	/// `files` with each direct dependency's mounted beneath its prefix, read
	/// from its records: what a [`DocPath`] at or under this package's root
	/// resolves in.
	pub fn mount(&self, files: PackageFiles) -> PackageFiles {
		self.dependencies
			.iter()
			.fold(files, |files, (prefix, dependency)| {
				let linked = &dependency.linked;
				files.with_dependency(
					prefix.clone(),
					(*dependency.names).clone(),
					linked.loader.package_store(&linked.package),
				)
			})
	}

	/// What a scene of this package, a dependency of the package `outer`
	/// belongs to, resolves its paths in: its own files read from its
	/// records, its own dependencies mounted, while it stays of `outer`'s
	/// package.
	pub(crate) fn files_within(&self, outer: &PackageFiles) -> PackageFiles {
		self.mount(outer.reading(self.loader.package_store(&self.package)))
	}

	/// Each direct dependency's prefix and its package's [`key`](Self::key).
	pub(crate) fn dependency_keys(&self) -> Vec<(PackageName, PackageKey)> {
		self.dependencies
			.iter()
			.map(|(prefix, dependency)| {
				(prefix.clone(), dependency.linked.key())
			})
			.collect()
	}

	/// This package and every dependency it links, transitively, this one
	/// first and each once.
	pub(crate) fn graph(&self) -> Vec<Self> {
		let mut graph = vec![self.clone()];
		let mut index = 0;
		while index < graph.len() {
			let next = graph[index]
				.dependencies
				.values()
				.map(|dependency| dependency.linked.clone())
				.collect::<Vec<_>>();
			for linked in next {
				if !graph.iter().any(|held| held.key() == linked.key()) {
					graph.push(linked);
				}
			}
			index += 1;
		}
		graph
	}

	/// The package's files read from its records, each hashed against the
	/// cid its record names before it is answered ([`PdsStore`]).
	pub fn store(&self) -> BlobStore {
		self.loader.package_store(&self.package)
	}

	/// The runtime `name` for `platform` as this package serves it, with the
	/// package shipping it: one this package ships ([`ExportRuntimes`]), or
	/// the one its entry runs on from a dependency ([`EntryRuntimes`]).
	///
	/// ## Errors
	/// Errors when a record's runtimes do not read, or the entry's names a
	/// dependency this package does not link.
	pub fn runtime(
		&self,
		name: &RuntimeName,
		platform: Platform,
	) -> Result<Option<(Self, Runtime)>> {
		let own = self
			.package
			.body()
			.try_get::<ExportRuntimes>()?
			.unwrap_or_default();
		if let Some(runtime) = own.get(name, platform) {
			return Some((self.clone(), runtime.clone())).xok();
		}
		match self.entry_runtime(platform)? {
			Some((shipper, runtime)) if &runtime.name == name => {
				Some((shipper, runtime)).xok()
			}
			_ => None.xok(),
		}
	}

	/// The runtime the entry runs on for `platform` ([`EntryRuntimes`]),
	/// with the package shipping it, this one or a dependency.
	///
	/// ## Errors
	/// Errors when the record's runtimes do not read, or name a runtime or a
	/// dependency that is not there.
	pub fn entry_runtime(
		&self,
		platform: Platform,
	) -> Result<Option<(Self, Runtime)>> {
		let Some(chosen) = self
			.package
			.body()
			.try_get::<EntryRuntimes>()?
			.and_then(|runtimes| runtimes.get(platform).cloned())
		else {
			return None.xok();
		};
		let shipper = match &chosen.dependency {
			Some(key) => self
				.dependencies
				.get(key)
				.map(|dependency| dependency.linked.clone())
				.ok_or_else(|| {
					bevyhow!(
						"the entry runs on `{key}`'s `{}`, a dependency \
						 `{}` does not link",
						chosen.name,
						self.package.package().name
					)
				})?,
			None => self.clone(),
		};
		let runtime = shipper
			.package
			.body()
			.try_get::<ExportRuntimes>()?
			.unwrap_or_default()
			.get(&chosen.name, platform)
			.cloned()
			.ok_or_else(|| {
				bevyhow!(
					"`{}` ships no `{platform}` runtime `{}`",
					shipper.package.package().name,
					chosen.name
				)
			})?;
		Some((shipper, runtime)).xok()
	}

	/// The loader.
	pub fn loader(&self) -> &PackageLoader { &self.loader }

	/// The package record as read.
	pub fn package(&self) -> &LoadedPackage { &self.package }

	/// Whether the package runs from its source files, its author's launch,
	/// whose directory is the branch it compiled and takes their writes.
	pub fn is_source_launch(&self) -> bool { self.sources.is_some() }

	/// Whether `path` of the store the package runs from is the package's to
	/// publish: a file its record holds, or a part of its compiled form, never
	/// a record kept beside it ([`PackageSpaceStore`]), and in production
	/// nothing only its drafts are made of ([`DraftDocuments`]), though the
	/// folders listing them keep their names.
	pub fn publishes(&self, path: &FwdPath) -> bool {
		self.publishes_in(path, BootstrapConfig::get().is_prod())
	}

	/// [`publishes`](Self::publishes), of a launch in production or not.
	fn publishes_in(&self, path: &FwdPath, is_prod: bool) -> bool {
		let folder = self.directory.as_ref().map(|(_, folder)| folder);
		path.strip_prefix(&PackageLoader::PDS_FOLDER)
			.is_some_and(|path| {
				Self::is_compiled(&path) && !(is_prod && self.withholds(&path))
			}) || path.strip_prefix(&CompiledEntries::FOLDER).is_some()
			|| match folder {
				Some(folder) => path.strip_prefix(folder),
				None => Some(path.clone()),
			}
			.is_some_and(|path| {
				self.package.files().get(&path).is_some()
					&& !(is_prod && self.package.drafts().contains(&path))
			})
	}

	/// Whether `path` of a compiled form is a draft's, where the package or a
	/// dependency has one: a scene or blob no finished document holds too, or
	/// a patch of none of them.
	fn withholds(&self, path: &FwdPath) -> bool {
		let packages = self.packages();
		if packages.iter().all(|package| package.drafts().is_empty()) {
			return false;
		}
		let name = path.as_str().rsplit('/').next().unwrap_or_default();
		if EmulatorPds::collection_at(path)
			== Some(PatchRecord::COLLECTION.as_str())
		{
			// told by its key, which names no document
			return !packages.iter().any(|package| {
				let space = package.package().name.as_str();
				path.as_str().split('/').any(|folder| folder == space)
					&& package
						.patches()
						.documents()
						.filter(|(path, _)| !package.drafts().contains(path))
						.flat_map(|(_, patches)| patches)
						.any(|patch| {
							name.strip_prefix(
								patch.record().uri.rkey().as_str(),
							)
							.is_some_and(|rest| rest.starts_with('.'))
						})
			});
		}
		// a record's file name has its format's extension, a blob's none, and
		// no content id has a dot
		Cid::parse(name.split_once('.').map_or(name, |(cid, _)| cid)).is_ok_and(
			|cid| {
				packages.iter().any(|package| package.drafts().holds(&cid))
					&& !packages.iter().any(|package| {
						package.holds(&cid) && !package.drafts().holds(&cid)
					})
			},
		)
	}

	/// This package's record and each it depends on, however far.
	fn packages(&self) -> Vec<&LoadedPackage> {
		core::iter::once(self.package.as_ref())
			.chain(
				self.dependencies
					.values()
					.flat_map(|dependency| dependency.linked.packages()),
			)
			.collect()
	}

	/// Whether `path` of a compiled form is of the package: any but a record
	/// of another collection.
	fn is_compiled(path: &FwdPath) -> bool {
		EmulatorPds::collection_at(path).is_none_or(|collection| {
			PackageProjection::COMPILED
				.iter()
				.chain([&PatchRecord::COLLECTION])
				.any(|compiled| compiled.as_str() == collection)
		})
	}

	/// The prefab `document` names, if its set has been loaded, a
	/// dependency's through its prefix.
	pub fn held(
		&self,
		world: &World,
		document: &DocPath,
	) -> Result<Option<Arc<InstancePrefab>>> {
		let (owner, document) = self.locate(document)?;
		let (path, cid) = owner.package.scene(&document)?;
		world
			.get_resource::<PrefabCache>()
			.and_then(|cache| cache.get(&owner.key(), &path, &cid))
			.xok()
	}

	/// The prefab `document` names, loading its set where it is not held.
	///
	/// ## Errors
	/// Errors as [`load`](Self::load) does, and when `document` names no
	/// document of the package.
	pub async fn prefab(
		&self,
		world: &AsyncWorld,
		document: &DocPath,
	) -> Result<Arc<InstancePrefab>> {
		let (owner, document) = self.locate(document)?;
		let (path, cid) = owner.package.scene(&document)?;
		let key = owner.key();
		let held = {
			let (key, path, cid) = (key.clone(), path.clone(), cid.clone());
			world
				.with(move |world: &mut World| {
					world
						.get_resource::<PrefabCache>()
						.and_then(|cache| cache.get(&key, &path, &cid))
				})
				.await
		};
		if let Some(prefab) = held {
			return prefab.xok();
		}
		// taken from what the load holds, since a reload landing after it may
		// drop a scene its package no longer shows
		let (_, loaded) = owner.load_held(world, &path).await?;
		loaded
			.into_iter()
			.find(|prefab| {
				prefab.package() == &key
					&& prefab.path() == &path
					&& prefab.cid() == &cid
			})
			.ok_or_else(|| bevyhow!("`{path}` is not in its own load set"))
	}

	/// Load the set of the document at `path` of this package in one round
	/// trip: its requirement checked against this binary's
	/// [`CrateRegistration`]s, then every scene not held and every blob
	/// fetched in parallel through the cache, each from the repo of the
	/// package holding it, a dependency's among them, and verified against
	/// its cid, and every scene held as a prefab of its package.
	///
	/// ## Errors
	/// Errors when the requirement is unmet, before anything is fetched, and
	/// when a fetch fails or a body does not decode.
	pub async fn load(
		&self,
		world: &AsyncWorld,
		path: &FwdPath,
	) -> Result<LoadReport> {
		self.load_held(world, path).await.map(|(report, _)| report)
	}

	/// [`load`](Self::load), answering every prefab of the set too, each held
	/// from when it is found or made.
	async fn load_held(
		&self,
		world: &AsyncWorld,
		path: &FwdPath,
	) -> Result<(LoadReport, Vec<Arc<InstancePrefab>>)> {
		let set = self.package.load_set(path)?.clone();
		// the requirement first, so a refused set fetches nothing
		if let Some(requires) = set.requires.clone() {
			let path = path.clone();
			world
				.with(move |world: &mut World| {
					RequireCfg::assert_all(world, [&RequireCfg::new(requires)])
						.map_err(|err| bevyhow!("`{path}`: {err}"))
				})
				.await?;
		}
		// each scene by every package and path naming it, what each shows,
		// and which are held
		let graph = self.graph();
		let scenes = set
			.scenes
			.iter()
			.map(|cid| {
				let holders = graph
					.iter()
					.map(|linked| (linked.key(), linked.shown_of(cid)))
					.filter(|(_, shown)| !shown.is_empty())
					.collect::<Vec<_>>();
				(cid.clone(), holders)
			})
			.collect::<Vec<_>>();
		let (held, mut prefabs) = {
			let scenes = scenes.clone();
			world
				.with(move |world: &mut World| {
					let cache = world.get_resource_or_init::<PrefabCache>();
					scenes
						.iter()
						.filter_map(|(cid, holders)| {
							holders
								.iter()
								.flat_map(|(key, shown)| {
									shown.iter().map(move |shown| (key, shown))
								})
								.map(|(key, shown)| {
									cache.get(key, &shown.path, &shown.cid)
								})
								.collect::<Option<Vec<_>>>()
								.map(|prefabs| (cid.clone(), prefabs))
						})
						.unzip::<_, _, Vec<_>, Vec<_>>()
				})
				.await
		};
		let mut report = LoadReport {
			held: held.clone(),
			..default()
		};
		// one round trip: every scene not held and every blob, in parallel,
		// each from the package holding it
		let fetches = scenes
			.iter()
			.filter(|(cid, _)| !held.contains(cid))
			.map(|(cid, _)| cid.clone())
			.chain(set.blobs.iter().cloned())
			.map(|cid| {
				let holder = graph
					.iter()
					.find(|linked| linked.package.holds(&cid))
					.unwrap_or(self);
				let loader = holder.loader.clone();
				let path = holder.package.path_of(&cid);
				async move {
					let (bytes, fetched) = loader.blob(&cid, &path).await?;
					Ok::<_, BevyError>((cid, bytes, fetched))
				}
			})
			.collect::<Vec<_>>();
		let blobs = async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			fetches,
		)
		.await?;
		let mut bodies = Vec::new();
		for (cid, bytes, fetched) in blobs {
			match fetched {
				true => report.fetched.push(cid.clone()),
				false => report.cached.push(cid.clone()),
			}
			if let Some((_, holders)) = scenes
				.iter()
				.find(|(scene, holders)| scene == &cid && !holders.is_empty())
			{
				bodies.push((cid, holders.clone(), bytes));
			}
		}
		// where its sources are at hand, each own document read for its
		// positions
		let own = self.key();
		let mut sources = Vec::new();
		if let Some(files) = &self.sources {
			for path in bodies
				.iter()
				.flat_map(|(_, holders, _)| holders)
				.filter(|(key, _)| key == &own)
				.flat_map(|(_, shown)| shown)
				.map(|shown| &shown.path)
			{
				match files.resolve(&DocPath::from(path))?.get_media().await {
					Ok(bytes) => sources.push((path.clone(), bytes)),
					Err(err) => debug!("`{path}` has no source: {err}"),
				}
			}
		}
		// each body decoded and held under every package and path naming it,
		// its schema replacing its document's entry in the by-location index
		let documents = graph
			.iter()
			.filter(|linked| {
				bodies.iter().any(|(_, holders, _)| {
					holders.iter().any(|(key, _)| key == &linked.key())
				})
			})
			.map(|linked| {
				(
					linked.key(),
					linked
						.package
						.files()
						.scenes()
						.map(|(path, _)| path.clone())
						.collect::<Vec<_>>(),
				)
			})
			.collect::<Vec<_>>();
		// each package's shapes by their def ids, a dependent's reading of one
		// over its dependency's
		let schema_defs = graph
			.iter()
			.rev()
			.map(|linked| linked.package.body().try_get::<SchemaDefs>())
			.collect::<Result<Vec<_>>>()?;
		let made = world
			.with(move |world: &mut World| -> Result<Vec<_>> {
				let mut made = Vec::new();
				let mut schemas =
					world.get_resource_or_init::<SchemaRegistry>();
				for defs in schema_defs.iter().flatten() {
					defs.register(&mut schemas);
				}
				for (key, paths) in documents {
					for path in paths {
						schemas.expect_located_in(&key, path);
					}
				}
				let parsers = DocParsers::of(world).clone();
				let mut positions = sources
					.into_iter()
					.filter_map(|(path, bytes)| {
						parsers
							.read(&bytes, Some(&path))
							.map(|source| {
								(path, Arc::new(source.into_parts().1))
							})
							.ok()
					})
					.collect::<HashMap<_, _>>();
				for (cid, holders, bytes) in bodies {
					let body = MediaType::Postcard
						.deserialize::<SceneBody>(&bytes)
						.map_err(|err| {
							bevyhow!("`{}`: {err}", holders[0].1[0].path)
						})?;
					let body = Arc::new(body);
					for (key, shown) in holders {
						for ShownScene {
							path,
							cid: shown,
							layer,
						} in shown
						{
							// a branch's patches laid over the scene it
							// compiled to, resolved once per input
							let body = match layer.is_empty() {
								true => body.clone(),
								false => ResolveCache::resolve_in(
									world,
									&cid,
									&body,
									&[layer],
								)
								.body()
								.clone()
								.xmap(Arc::new),
							};
							let mut prefab = InstancePrefab::new(
								world,
								key.clone(),
								path.clone(),
								shown,
								body,
							)?;
							if key == own
								&& let Some(positions) = positions.remove(&path)
							{
								prefab = prefab.with_positions(positions);
							}
							prefab.locate(
								&mut world
									.get_resource_or_init::<SchemaRegistry>(),
							);
							made.push(
								world
									.get_resource_or_init::<PrefabCache>()
									.insert(prefab),
							);
						}
					}
				}
				Ok(made)
			})
			.await?;
		prefabs.push(made);
		(report, prefabs.into_iter().flatten().collect()).xok()
	}

	/// Every document of this package whose scene is the body `cid`, one in
	/// the usual case, with what each shows over it.
	fn shown_of(&self, cid: &Cid) -> Vec<ShownScene> {
		self.package
			.documents_of(cid)
			.iter()
			.map(|path| {
				let layer = self.package.patches().layer(path);
				ShownScene {
					path: path.clone(),
					cid: ResolveCache::shown(cid, &[layer.clone()]),
					layer,
				}
			})
			.collect()
	}
}

/// One document a fetched body is the scene of: its path, what it shows
/// and the patches laid over the body to show it.
#[derive(Debug, Clone)]
struct ShownScene {
	path: FwdPath,
	/// The content id of what it shows, [`LoadedPackage::scene`]'s.
	cid: Cid,
	layer: Vec<ScenePatch>,
}

/// Observer: load the set of each document a seed names as its
/// schema ([`SchemaRef::Document`]) where the linked package above names it
/// and its record has not landed, so its [`DocumentSchema`] reaches the
/// by-location index as any landed scene's do: a schema-only document no instance
/// instantiates is still a shape a seed validates against. A [`SeedFile`]
/// is then completed against those fields ([`SeedFile::complete`]), so it
/// reads as an instance's props of the document do. The
/// load parks on the seed's [`TemplatePending`] from the moment its
/// schema lands until every one has, so a surface paints it resolved, as a
/// server rendered it.
pub(crate) fn load_located_scenes(
	ev: On<Insert<DocumentSchema>>,
	registry: Option<Res<SchemaRegistry>>,
	schemas: Query<&DocumentSchema>,
	seeds: Query<(), With<SeedFile>>,
	linked: LinkedPackageQuery,
	mut commands: Commands,
) {
	let entity = ev.event_target();
	let (Some(registry), Ok(schema), Ok(linked)) =
		(registry, schemas.get(entity), linked.get(entity))
	else {
		return;
	};
	let paths = schema
		.schema
		.documents()
		.into_iter()
		.filter_map(|document| {
			let path = document.fwd_path().ok()?;
			registry.is_awaited(&path).then_some(())?;
			let (owner, document) = linked.locate(document).ok()?;
			let (path, _) = owner.package().scene(&document).ok()?;
			(owner, path).xsome()
		})
		.collect::<Vec<_>>();
	let package = linked.key();
	if paths.is_empty() {
		if seeds.contains(entity) {
			commands.queue(move |world: &mut World| {
				SeedFile::complete(world, entity, Some(&package));
			});
		}
		return;
	}
	commands.queue(move |world: &mut World| {
		let guard = TemplatePending::park_on(
			world,
			entity,
			PendingKind::Passive,
			format!("the schema of {}", paths[0].1),
		);
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let mut outcome = Ok(());
			for (owner, path) in paths {
				if let Err(err) = owner.load(&world, &path).await {
					outcome = Err(err);
				}
			}
			world
				.with(move |world: &mut World| {
					SeedFile::complete(world, entity, Some(&package));
					guard.resolve(world);
				})
				.await;
			outcome
		});
	});
}

/// The package an entity's references bind to: the nearest [`LinkedPackage`]
/// at or above it, or the nearer [`PackageScope`] a dependency's use or its
/// slot content carries.
#[derive(SystemParam)]
pub struct LinkedPackageQuery<'w, 's> {
	packages: AncestorQuery<
		'w,
		's,
		AnyOf<(&'static LinkedPackage, &'static PackageScope)>,
	>,
}

impl LinkedPackageQuery<'_, '_> {
	/// The package `entity`'s references bind to.
	///
	/// ## Errors
	/// Errors when nothing at or above `entity` links one.
	pub fn get(&self, entity: Entity) -> Result<LinkedPackage> {
		match self.packages.get(entity) {
			Ok((_, Some(scope))) => scope.0.clone().xok(),
			Ok((Some(linked), None)) => linked.clone().xok(),
			_ => bevybail!(
				"no package linked at or above {entity}: a runtime loads its \
				 package record first, which a tree built apart from it \
				 reaches through its `ScopeOf`"
			),
		}
	}
}

#[cfg(all(test, feature = "compile"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A world activating instances and checking requirements.
	fn world() -> World {
		(
			AsyncPlugin,
			StorePlugin,
			RecordPlugin,
			SceneStorePlugin,
			CrateCheckPlugin,
		)
			.into_world()
	}

	fn name() -> PackageName { PackageName::parse("todos").unwrap() }

	const MAIN: PackageVariant = PackageVariant::Branch(BranchName::MAIN);

	/// `documents` compiled from a source directory, and the records alone
	/// copied out of its `.beet/pds/` into a store of their own, so a load
	/// that reads them never reads a source file.
	async fn compiled(documents: &[(&str, &str)]) -> (BlobStore, Pds) {
		let source = BlobStore::temp();
		for (path, text) in documents {
			source
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let pds = PackageLoader::local_pds(&source);
		PackageCompiler::new(DocParsers::of(&world()), pds.clone())
			.compile(&source, &fwd_path!("main.bsx"))
			.await
			.unwrap();
		let records = BlobStore::temp();
		let compiled = source.with_subfolder(PackageLoader::PDS_FOLDER);
		for path in compiled.list().await.unwrap() {
			records
				.insert(&path, compiled.get(&path).await.unwrap())
				.await
				.unwrap();
		}
		let pds =
			Pds::new(EmulatorPds::new(pds.did().clone(), records.clone()));
		(records, pds)
	}

	/// The package's space in `pds`.
	fn space(pds: &Pds) -> Pds { pds.package_space("todos").unwrap() }

	/// Load the entry set of the package at `variant` in `pds` in a fresh world,
	/// through `cache`, and build the entry onto a root.
	async fn boot(
		pds: Pds,
		variant: PackageVariant,
		cache: BlobCache,
	) -> Result<(World, Entity, LoadReport)> {
		let mut world = world();
		let root = world.spawn_empty().id();
		let report = world
			.run_async_local_then(async move |world| -> Result<LoadReport> {
				let linked = LinkedPackage::open(
					PackageLoader::new(pds).with_cache(cache),
					&name(),
					&variant,
				)
				.await?;
				let entry = linked.package().entry().clone();
				let report = linked.load(&world, &entry).await?;
				linked.build_entry(&world, root).await?;
				report.xok()
			})
			.await?;
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.update_local();
		(world, root, report).xok()
	}

	/// Every text under `entity`, in tree order.
	fn text(world: &World, entity: Entity) -> String {
		let own = world
			.get::<Value>(entity)
			.map(|value| value.to_string())
			.unwrap_or_default();
		world
			.get::<Children>(entity)
			.into_iter()
			.flat_map(|children| children.iter())
			.map(|child| text(world, child))
			.fold(own, |text, child| text + &child)
	}

	const PACKAGE: &[(&str, &str)] = &[
		(
			"main.bsx",
			r#"<Package name="todos" version="1.0.0"/><main><Instance document="./Card"/></main>"#,
		),
		("Card.bsx", "<p>card</p>"),
	];

	/// A package boots from its records alone into an empty cache, fetching
	/// every scene, and a second process over the same cache fetches none.
	#[beet_core::test]
	async fn boots_cold_then_warm() {
		let (_, pds) = compiled(PACKAGE).await;
		let cache = BlobCache::new(BlobStore::temp());
		let (world, root, report) =
			boot(space(&pds), MAIN, cache.clone()).await.unwrap();
		text(&world, root).xpect_contains("card");
		report.fetched.len().xpect_eq(2);
		report.cached.xpect_empty();
		let (world, root, report) =
			boot(space(&pds), MAIN, cache).await.unwrap();
		text(&world, root).xpect_contains("card");
		report.fetched.xpect_empty();
		report.cached.len().xpect_eq(2);
	}

	/// A package's documents are one tree with the folder its entry gives a
	/// store of its own: its compiled documents on one side, what is written
	/// as it runs on the other, and no record of the package's changed.
	#[beet_core::test]
	async fn its_documents_are_one_tree() {
		let (_, pds) = compiled(&[
			(
				"main.bsx",
				r#"
<Package name="todos" version="1.0.0"/>
<InMemoryTableStore bx:ref="threads"/>
<InMemoryBlobStore bx:ref="files" name="threads" subfolder=""/>
<DocFolder
	path="threads"
	store=$entity:threads
	blobs=$entity:files
	partition="Child"
	backup="12h"
/>
"#,
			),
			("threads/seed.bsx", "<p>seed</p>"),
			("threads/chat/index.md", "# Hello"),
			("Card.bsx", "<p>card</p>"),
		])
		.await;
		let space = space(&pds);
		let before = space.list_refs().await.unwrap();
		let (mut world, root, _) =
			boot(space.clone(), MAIN, BlobCache::new(BlobStore::temp()))
				.await
				.unwrap();
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				// what compiled, its scene fetched as it is asked for
				let card =
					documents.get::<()>(&fwd_path!("Card.bsx")).await?.unwrap();
				documents
					.load::<SceneBody>(&card)
					.await?
					.entities
					.is_empty()
					.xpect_false();
				// what its author wrote in the folder began it
				let seed = documents
					.get::<()>(&fwd_path!("threads/seed.bsx"))
					.await?
					.unwrap();
				documents
					.load::<SceneBody>(&seed)
					.await?
					.entities
					.is_empty()
					.xpect_false();
				documents
					.get::<()>(&fwd_path!("threads/chat/index.md"))
					.await?
					.xpect_some();
				// what is written as it runs, reached alike
				let post = fwd_path!("threads/chat/posts/a");
				let written =
					DocumentRecord::default().with(&Provenance::default())?;
				let cid = documents.create(&post, written).await?;
				documents
					.get::<Provenance>(&post)
					.await?
					.unwrap()
					.cid()
					.xpect_eq(cid);
				documents
					.list::<()>(DocScan::beneath(default()))
					.await?
					.rows
					.iter()
					.map(|document| document.path().to_string())
					.collect::<Vec<_>>()
					.xpect_eq(vec!["Card.bsx", "main.bsx"]);
				OK
			})
			.await
			.unwrap();
		space.list_refs().await.unwrap().xpect_eq(before);
	}

	/// The package's tree says which store a folder is in and lists nothing
	/// that store holds. A release leaves out all but the folder's seed,
	/// unless it is asked to keep a copy.
	#[beet_core::test]
	async fn its_tree_names_a_folders_store() {
		let (_, pds) = compiled(&[
			(
				"main.bsx",
				r#"
<Package name="todos" version="1.0.0"/>
<InMemoryTableStore bx:ref="posts"/>
<InMemoryBlobStore bx:ref="files" name="threads" subfolder=""/>
<DocFolder path="threads" store=$entity:posts blobs=$entity:files/>
"#,
			),
			("threads/seed.bsx", "<p>seed</p>"),
		])
		.await;
		let tree = async |pds: &Pds, body: &EntityBodyRecord| {
			let root = body.try_get::<RootFolder>().unwrap().map(|root| root.0);
			FolderStore::new(pds.clone())
				.tree(root.as_ref())
				.await
				.unwrap()
		};
		let space = space(&pds);
		let package = space
			.get_record(&PackageRecord::COLLECTION, &MAIN.rkey(&name()))
			.await
			.unwrap()
			.unwrap();
		let compiled =
			tree(&space, &package.value.clone().try_into().unwrap()).await;
		compiled
			.backings
			.iter()
			.map(|(path, backing)| (path.clone(), backing.clone()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(fwd_path!("threads"), FolderBacking {
				store: "posts".into(),
				backup: BackupOf::new(name(), fwd_path!("threads")).rkey(),
			})]);
		let release = PackageReleaser::new(default(), pds.clone())
			.release(&package.strong_ref())
			.await
			.unwrap();
		let release = space
			.get_record(&ReleaseRecord::COLLECTION, release.record.uri.rkey())
			.await
			.unwrap()
			.unwrap();
		let released = tree(&space, &release.value.try_into().unwrap()).await;
		released.backings.is_empty().xpect_true();
		released
			.files
			.paths()
			.map(|path| path.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["main.bsx", "threads/seed.bsx"]);

		// a copy of what the folder held as it was last backed up, where one
		// is asked for by name, and published with it
		let releaser = PackageReleaser::new(default(), pds.clone());
		let freezing =
			releaser.clone().with_frozen_folders([fwd_path!("threads")]);
		freezing
			.release(&package.strong_ref())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never backed up");
		let folders = FolderStore::new(space.clone());
		let back_up = async |text: &'static str| {
			let blob = space.upload_blob(text, MediaType::Text).await.unwrap();
			let rows = fwd_path!("rows/chat");
			let edit = folders
				.edit(None, [(rows, Some(PackageFile::new(blob)))])
				.await
				.unwrap();
			let folder = BackupOf::new(name(), fwd_path!("threads"));
			let last = folders
				.read(&BackupRecord::COLLECTION, &folder.rkey())
				.await
				.unwrap();
			folders
				.swap::<BackupRecord>(
					EntityBodyRecord::new(BackupRecord::COLLECTION)
						.with(&Provenance::default())
						.unwrap()
						.with(&folder)
						.unwrap(),
					&edit,
					match last {
						Some(last) => Precondition::Matches(last.record.cid),
						None => Precondition::Absent,
					},
				)
				.await
				.unwrap();
		};
		// one removed as its release is written leaves none
		let releases = async || {
			space
				.list_records(&ReleaseRecord::COLLECTION)
				.await
				.unwrap()
				.into_iter()
				.map(|entry| (entry.uri, entry.cid))
				.collect::<Vec<_>>()
		};
		let before = releases().await;
		back_up("gone").await;
		let (gated, gate) = pds.gated(ReleaseRecord::COLLECTION);
		let racing = PackageReleaser::new(default(), gated)
			.with_frozen_folders([fwd_path!("threads")]);
		let package = package.strong_ref();
		let version = async {
			racing
				.release(&package)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("was removed as it was released");
		};
		beet_core::exports::futures_lite::future::zip(version, async {
			gate.arrived().await;
			let backup = folders
				.read(
					&BackupRecord::COLLECTION,
					&BackupOf::new(name(), fwd_path!("threads")).rkey(),
				)
				.await
				.unwrap()
				.unwrap();
			folders.remove::<BackupRecord>(&backup).await.unwrap();
			gate.open();
		})
		.await;
		releases().await.xpect_eq(before);
		back_up("then").await;
		let release = freezing.release(&package).await.unwrap();
		freezing.publish(&release.record, false).await.unwrap();
		back_up("since").await;
		let public = pds.public().unwrap();
		let published = public
			.get_record(&ReleaseRecord::COLLECTION, release.record.uri.rkey())
			.await
			.unwrap()
			.unwrap();
		let frozen = EntityBodyRecord::try_from(published.value)
			.unwrap()
			.get::<FrozenFolders>()
			.unwrap();
		let copy = FolderStore::new(public.clone())
			.tree(frozen.0.get(&fwd_path!("threads")))
			.await
			.unwrap();
		public
			.get_blob(&copy.files.blob(&fwd_path!("rows/chat")).unwrap().cid)
			.await
			.unwrap()
			.unwrap()
			.xpect_eq("then".as_bytes().to_vec());
		// which whoever runs the release finds, a branch keeping none
		for (pds, variant, kept) in [
			(
				public,
				PackageVariant::Latest,
				frozen.0.get(&fwd_path!("threads")),
			),
			(space.clone(), MAIN, None),
		] {
			let (world, root, _) =
				boot(pds, variant, BlobCache::new(BlobStore::temp()))
					.await
					.unwrap();
			world
				.get::<LinkedRepo>(root)
				.unwrap()
				.frozen(&fwd_path!("threads"))
				.xpect_eq(kept);
		}

		// the package's own files are in every release
		releaser
			.with_frozen_folders([fwd_path!("main.bsx")])
			.release(&package)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no store of its own");
	}

	/// A production launch's mount answers nothing only a draft is made of,
	/// by its path or its content id, and everything else any other launch
	/// does.
	#[beet_core::test]
	async fn a_production_mount_withholds_drafts() {
		const DRAFT: &str =
			r#"<article {DocMeta{draft:true}}><p>nine plans</p></article>"#;
		let (store, pds) = compiled(&[
			(
				"main.bsx",
				r#"<Package name="todos" version="0.1.0"/><main/>"#,
			),
			("Plans.bsx", DRAFT),
			("Hours.bsx", "<p>until nine</p>"),
		])
		.await;
		for document in ["Plans", "Hours"] {
			let patch = PatchRecord::parse(
				&format!("{document}.bsx#0/org.beet.core#docMeta.title"),
				PatchOp::Set(Value::str(format!("{document}, renamed"))),
			)
			.unwrap()
			.with_branch(BranchName::MAIN);
			space(&pds)
				.put_record(
					&PatchRecord::COLLECTION,
					Rkeyed::new(
						patch.rkey(),
						AtprotoValue::from_serde(&patch).unwrap(),
					),
				)
				.await
				.unwrap();
		}
		let package = LinkedPackage::open(
			PackageLoader::new(space(&pds)),
			&name(),
			&MAIN,
		)
		.await
		.unwrap();
		let mut mounted = Vec::new();
		for path in store.list().await.unwrap() {
			let bytes = store.get(&path).await.unwrap();
			mounted.push((PackageLoader::PDS_FOLDER.join(&path), bytes));
		}
		for (path, text) in
			[("Plans.bsx", DRAFT), ("Hours.bsx", "<p>until nine</p>")]
		{
			mounted.push((FwdPath::new(path).unwrap(), text.into()));
		}
		let answered = |text: &str, is_prod: bool| {
			mounted
				.iter()
				.filter(|(path, bytes)| {
					package.publishes_in(path, is_prod)
						&& bytes
							.windows(text.len())
							.any(|window| window == text.as_bytes())
				})
				.count()
		};
		// its source, that file's blob and its scene's
		answered("nine plans", false).xpect_eq(3);
		answered("nine plans", true).xpect_eq(0);
		answered("until nine", false).xpect_eq(3);
		answered("until nine", true).xpect_eq(3);
		answered("Plans, renamed", false).xpect_eq(1);
		answered("Plans, renamed", true).xpect_eq(0);
		answered("Hours, renamed", true).xpect_eq(1);
		// its source, its two blobs, its scene's record and its patch
		let count = |is_prod: bool| {
			mounted
				.iter()
				.filter(|(path, _)| package.publishes_in(path, is_prod))
				.count()
		};
		(count(false) - count(true)).xpect_eq(5);
	}

	/// One loader boots a branch's package record from the space and its
	/// published release from the public repo, the same scenes either way.
	#[beet_core::test]
	async fn boots_a_branch_and_a_release() {
		let (_, pds) = compiled(PACKAGE).await;
		let package = space(&pds)
			.get_record(&PackageRecord::COLLECTION, &MAIN.rkey(&name()))
			.await
			.unwrap()
			.unwrap();
		let releaser = PackageReleaser::new(default(), pds.clone());
		let release = releaser.release(&package.strong_ref()).await.unwrap();
		releaser.publish(&release.record, false).await.unwrap();
		for (pds, variant, collection) in [
			(space(&pds), MAIN, PackageRecord::COLLECTION),
			(
				pds.public().unwrap(),
				PackageVariant::Latest,
				ReleaseRecord::COLLECTION,
			),
			(
				pds.public().unwrap(),
				PackageVariant::Version(Version::parse("1.0.0").unwrap()),
				ReleaseRecord::COLLECTION,
			),
		] {
			let (world, root, _) =
				boot(pds, variant, BlobCache::new(BlobStore::temp()))
					.await
					.unwrap();
			text(&world, root).xpect_contains("card");
			world
				.get::<LinkedPackage>(root)
				.unwrap()
				.package()
				.record()
				.uri
				.collection()
				.clone()
				.xpect_eq(collection);
		}
	}

	/// A lazy instance is outside its parent's set and loads its own, every scene
	/// of it in the one round trip its activation makes.
	#[beet_core::test]
	async fn a_lazy_use_loads_its_own_set() {
		let (_, pds) = compiled(&[
			(
				"main.bsx",
				r#"<Package name="todos" version="0.1.0"/><main><Instance document="./Page" {LoadRoot}/></main>"#,
			),
			("Page.bsx", r#"<article><Instance document="./Card"/></article>"#),
			("Card.bsx", "<p>card</p>"),
		])
		.await;
		let (mut world, root, report) =
			boot(space(&pds), MAIN, BlobCache::new(BlobStore::temp()))
				.await
				.unwrap();
		// the entry's set is the entry alone
		report.fetched.len().xpect_eq(1);
		text(&world, root).xpect_contains("card");
		// the page's set, fetched by its activation, is the page and its card
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let report = world
			.run_async_local_then(async move |world| {
				linked.load(&world, &fwd_path!("Page.bsx")).await
			})
			.await
			.unwrap();
		report.held.len().xpect_eq(2);
	}

	/// A set whose requirement this binary does not meet is refused before
	/// any of it is fetched.
	#[beet_core::test]
	async fn refuses_a_requirement_before_fetching() {
		let (_, pds) = compiled(&[(
			"main.bsx",
			r#"<Package name="todos" version="0.1.0"/><RequireCfg cfg="feature:unlinked"/><main/>"#,
		)])
		.await;
		let cache = BlobCache::new(BlobStore::temp());
		boot(space(&pds), MAIN, cache.clone())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("feature:unlinked");
		cache.store().list().await.unwrap().xpect_empty();
	}

	/// A scene body altered where its PDS keeps it is refused naming its
	/// document and both cids.
	#[beet_core::test]
	async fn refuses_an_altered_scene() {
		let (records, pds) = compiled(PACKAGE).await;
		let package = LinkedPackage::open(
			PackageLoader::new(space(&pds)),
			&name(),
			&MAIN,
		)
		.await
		.unwrap();
		let (_, cid) = package
			.package()
			.scene(&DocPath::parse("Card.bsx").unwrap())
			.unwrap();
		let path = records
			.list()
			.await
			.unwrap()
			.into_iter()
			.find(|path| path.as_str().ends_with(cid.as_str()))
			.unwrap();
		records.insert(&path, "tampered").await.unwrap();
		boot(space(&pds), MAIN, BlobCache::new(BlobStore::temp()))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`Card.bsx`")
			.xpect_contains(cid.as_str())
			.xpect_contains("hashing to");
	}

	/// A release rewritten by hand is refused: `latest` no longer matches the
	/// version it names, and a pin no longer matches the version.
	#[beet_core::test]
	async fn refuses_a_rewritten_release() {
		let (_, pds) = compiled(PACKAGE).await;
		let package = space(&pds)
			.get_record(&PackageRecord::COLLECTION, &MAIN.rkey(&name()))
			.await
			.unwrap()
			.unwrap();
		let releaser = PackageReleaser::new(default(), pds.clone());
		let release = releaser.release(&package.strong_ref()).await.unwrap();
		releaser.publish(&release.record, false).await.unwrap();
		// the version rewritten in the public repo, `latest` left alone
		let public = pds.public().unwrap();
		let version = PackageVariant::Version(Version::parse("1.0.0").unwrap());
		let record = public
			.get_record(&ReleaseRecord::COLLECTION, &version.rkey(&name()))
			.await
			.unwrap()
			.unwrap();
		let mut body =
			EntityBodyRecord::try_from(Value::from(record.value)).unwrap();
		body.insert_value(
			def_id!("com.example.plugin#tampered"),
			value!({ "by": "hand" }).try_into().unwrap(),
		);
		let rewritten = public
			.put_record(
				&ReleaseRecord::COLLECTION,
				Rkeyed::new(
					version.rkey(&name()),
					AtprotoValue::from_serde(&body).unwrap(),
				),
			)
			.await
			.unwrap();
		boot(
			public.clone(),
			PackageVariant::Latest,
			BlobCache::new(BlobStore::temp()),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("a release was rewritten")
		.xpect_contains(release.record.cid.as_str())
		.xpect_contains(rewritten.cid.as_str());
		PackageLoader::new(public)
			.read_pinned(&name(), &version, &release.record.cid)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("rewritten since it was pinned");
	}

	/// Alice's `todos` booted from the repo `pds` is scoped to, reading
	/// other accounts through `directory`, and the text it renders.
	#[cfg(feature = "bsx")]
	async fn boot_todos(
		pds: Pds,
		variant: PackageVariant,
		directory: &PdsDirectory,
	) -> Result<String> {
		let (world, root) = boot_world(pds, variant, directory).await?;
		text(&world, root).xok()
	}

	/// [`boot_todos`]'s world and root, its files read from its records
	/// with each dependency's mounted, as a launch lands them.
	#[cfg(feature = "bsx")]
	async fn boot_world(
		pds: Pds,
		variant: PackageVariant,
		directory: &PdsDirectory,
	) -> Result<(World, Entity)> {
		let mut world = world();
		let root = world.spawn_empty().id();
		let loader = PackageLoader::new(pds).with_directory(directory.clone());
		world
			.run_async_local_then(async move |world| -> Result {
				let linked =
					LinkedPackage::open(loader, &name(), &variant).await?;
				let files = linked.mount(PackageFiles::new(
					linked.loader().package_store(linked.package()),
				));
				world
					.with(move |world: &mut World| {
						world.entity_mut(root).insert(files);
					})
					.await;
				linked.build_entry(&world, root).await
			})
			.await?;
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.update_local();
		(world, root).xok()
	}

	/// Alice's `todos` declaring `dependencies`, its body `body`, with `files`
	/// beside it, compiled and booted from her space.
	#[cfg(feature = "bsx")]
	async fn compile_and_boot(
		alice: &crate::compile::dependency_fixtures::Account,
		directory: &PdsDirectory,
		dependencies: &str,
		body: &str,
		files: &[(&str, &str)],
	) -> Result<String> {
		use crate::compile::dependency_fixtures::todos;
		alice
			.write(&[("todos/main.bsx", &todos(dependencies, body))])
			.await
			.write(files)
			.await
			.compile("todos/main.bsx", directory)
			.await?;
		boot_todos(alice.pds.package_space("todos")?, MAIN, directory).await
	}

	/// An instance of a dependency's document binds to the file its name is
	/// exported from, whose own references bind within the dependency.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn links_a_dependency_by_address() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		compile_and_boot(
			&alice,
			&directory,
			r#"<Dependency package="@bob.test/widgets@1"/>"#,
			r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("hi v1.0.0")
		.xpect_contains("badge");
	}

	/// A dependency's scene resolves its paths in its own files, staying of
	/// the package that runs it, and the dependent reaches the files it
	/// exports through its prefix.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn resolves_paths_within_their_package() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		alice
			.write(&[
				(
					"todos/main.bsx",
					&todos(
						r#"<Dependency package="@bob.test/widgets@1"/>"#,
						r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
					),
				),
				("todos/ui/Badge.bsx", "<b>mine</b>"),
			])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		let (mut world, root) = boot_world(
			alice.pds.package_space("todos").unwrap(),
			MAIN,
			&directory,
		)
		.await
		.unwrap();
		let read = async |files: &PackageFiles, path: &str| {
			files
				.resolve(&DocPath::parse(path).unwrap())
				.unwrap()
				.get()
				.await
				.unwrap()
				.to_vec()
				.xmap(String::from_utf8)
				.unwrap()
		};
		let own = world.get::<PackageFiles>(root).unwrap().clone();
		read(&own, "ui/Badge.bsx").await.xpect_eq("<b>mine</b>");
		read(&own, "widgets/Card.bsx")
			.await
			.xpect_contains("v1.0.0");
		// its document is read by that name too, and listed as none of ours
		let documents = world.get::<DocStore>(root).unwrap().clone();
		let card = documents
			.get::<()>(&fwd_path!("widgets/Card.bsx"))
			.await
			.unwrap()
			.unwrap();
		documents
			.load::<SceneBody>(&card)
			.await
			.unwrap()
			.entities
			.is_empty()
			.xpect_false();
		documents
			.list_all::<()>(DocScan::beneath(default()))
			.await
			.unwrap()
			.iter()
			.any(|document| document.path().as_str().starts_with("widgets"))
			.xpect_false();
		let card = world
			.query_once::<&Activation>()
			.into_iter()
			.find(|activation| activation.path.as_str() == "ui/Card.bsx")
			.unwrap()
			.root;
		let within = world
			.with_state::<PackageFilesQuery, _>(|files| files.get(card))
			.unwrap();
		read(&within, "ui/Badge.bsx").await.xpect_eq("<b>badge</b>");
		within.root().xpect_eq(Some(root));
	}

	/// A document is named as the dependent would write it, one its dependency
	/// keeps to itself having no name there.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn names_a_document_as_its_dependent_does() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		alice
			.write(&[
				(
					"todos/main.bsx",
					&todos(
						r#"<Dependency package="@bob.test/widgets@1"/>"#,
						r#"<Instance document="ui/Badge.bsx"/><Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
					),
				),
				("todos/ui/Badge.bsx", "<b>mine</b>"),
			])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		let (mut world, root) = boot_world(
			alice.pds.package_space("todos").unwrap(),
			MAIN,
			&directory,
		)
		.await
		.unwrap();
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let mut named = world
			.query_once::<&Activation>()
			.into_iter()
			.map(|activation| {
				(
					activation.path.to_string(),
					linked
						.name_document(&activation.package, &activation.path)
						.map(|name| name.to_string()),
				)
			})
			.collect::<Vec<_>>();
		named.sort();
		named.xpect_eq(vec![
			("main.bsx".to_string(), Some("main.bsx".to_string())),
			("ui/Badge.bsx".to_string(), None),
			("ui/Badge.bsx".to_string(), Some("ui/Badge.bsx".to_string())),
			(
				"ui/Card.bsx".to_string(),
				Some("widgets/Card.bsx".to_string()),
			),
		]);
	}

	/// One path in two packages is two documents, each held apart.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn holds_one_path_in_two_packages() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		compile_and_boot(
			&alice,
			&directory(&[&alice, &bob]),
			r#"<Dependency package="@bob.test/widgets@1"/>"#,
			r#"<Instance document="ui/Badge.bsx"/><Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
			&[("todos/ui/Badge.bsx", "<b>mine</b>")],
		)
		.await
		.unwrap()
		.xpect_contains("mine")
		.xpect_contains("badge");
	}

	/// What an instance of a dependency's document is given for its slot was
	/// written by the dependent, and binds within the dependent.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn binds_slot_content_where_it_was_written() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		compile_and_boot(
			&alice,
			&directory(&[&alice, &bob]),
			r#"<Dependency package="@bob.test/widgets@1"/>"#,
			r#"<Instance document="widgets/Card.bsx" props={title:"hi"}><Instance document="ui/Note.bsx"/></Instance>"#,
			&[("todos/ui/Note.bsx", "<i>alice note</i>")],
		)
		.await
		.unwrap()
		.xpect_contains("alice note")
		.xnot()
		.xpect_contains("widgets note");
	}

	/// A `#branch` dependency loads the branch's package record its compile
	/// pinned: once the branch moves the dependent is refused, naming both
	/// cids, until it compiles again.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn pins_a_branch_dependency_until_the_next_compile() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		let directory = directory(&[&alice, &bob])
			.with_space_credential(bob.space("widgets"));
		let compile_widgets = async |version: &str| {
			let files = widgets(version);
			let files = files
				.iter()
				.map(|(path, text)| (path.as_str(), text.as_str()))
				.collect::<Vec<_>>();
			bob.write(&files)
				.await
				.compile("widgets/main.bsx", &directory)
				.await
				.unwrap();
		};
		let boot = async |dependencies: &str| {
			compile_and_boot(
				&alice,
				&directory,
				dependencies,
				r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
				&[],
			)
			.await
		};
		let dependency = r#"<Dependency package="@bob.test/widgets#main"/>"#;
		compile_widgets("1.0.0").await;
		boot(dependency).await.unwrap().xpect_contains("hi v1.0.0");
		compile_widgets("1.1.0").await;
		boot_todos(alice.pds.package_space("todos").unwrap(), MAIN, &directory)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the branch moved since it was pinned");
		boot(dependency).await.unwrap().xpect_contains("hi v1.1.0");
	}

	/// A published release pins its path dependency's release in the
	/// package's space, which an anonymous reader cannot read: it reads the
	/// published copy, the same record at the same rkey.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn reads_a_published_dependency_anonymously() {
		use crate::compile::dependency_fixtures::*;
		let alice = Account::alice();
		let directory = directory(&[&alice]);
		alice
			.write(&[
				(
					"todos/main.bsx",
					&todos(
						r#"<Dependency path="../gadgets"/>"#,
						r#"<Instance document="gadgets/Dial.bsx"/>"#,
					),
				),
				(
					"gadgets/main.bsx",
					r#"<Package name="gadgets" version="0.1.0"><Export name="." path="*"/></Package>"#,
				),
				("gadgets/Dial.bsx", "<p>dial</p>"),
			])
			.await
			.publish("todos/main.bsx", &directory, false)
			.await
			.unwrap();
		// the public repo alone, no space beside it
		let public = BlobStore::temp();
		for path in alice.store.list().await.unwrap() {
			if !path.as_str().starts_with("space/") {
				public
					.insert(&path, alice.store.get(&path).await.unwrap())
					.await
					.unwrap();
			}
		}
		let anonymous =
			Pds::new(EmulatorPds::new(alice.pds.did().clone(), public));
		boot_todos(anonymous, PackageVariant::Latest, &default())
			.await
			.unwrap()
			.xpect_contains("dial");
	}

	/// Two branches depending on each other never finish linking: refused.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn refuses_a_dependency_cycle() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		let directory = directory(&[&alice, &bob])
			.with_space_credential(alice.space("todos"))
			.with_space_credential(bob.space("widgets"));
		alice
			.write(&[("todos/main.bsx", &todos("", "<p/>"))])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		bob.write(&[(
			"widgets/main.bsx",
			r#"<Package name="widgets" version="0.1.0"><Dependency package="@alice.test/todos#main"/></Package>"#,
		)])
		.await
		.compile("widgets/main.bsx", &directory)
		.await
		.unwrap();
		compile_and_boot(
			&alice,
			&directory,
			r#"<Dependency package="@bob.test/widgets#main"/>"#,
			"<p/>",
			&[],
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("a dependency cycle");
	}

	/// The beetmania recipe a seed is a design of.
	const RECIPE: &str = r#"<StringField name="title" default="Beetmania"/>
<U32Field name="beets" default=1/>"#;

	/// A seed of `RECIPE` holding `value`, its entry's one element, loaded
	/// and settled: the seed's entity.
	async fn seeded(value: &str) -> (World, Entity) {
		let mut world = (
			AsyncPlugin,
			RecordPlugin,
			StorePlugin,
			SceneStorePlugin,
			CrateCheckPlugin,
		)
			.into_world();
		let store = BlobStore::temp();
		for (path, text) in [
			(
				"main.bsx",
				r#"<main><SeedFile path="recipe/borscht.json"/></main>"#
					.to_string(),
			),
			("Recipe.bsx", RECIPE.to_string()),
			(
				"recipe/borscht.json",
				format!(
					r#"{{"schema":{{"Ref":{{"Document":"Recipe.bsx"}}}},"value":{value}}}"#
				),
			),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		let root = world.spawn(store.clone()).id();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&store,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		let seed = world
			.query_filtered::<Entity, With<SeedFile>>()
			.single(&world)
			.unwrap();
		(world, seed)
	}

	/// A seed of a document's fields lands completed against them, each
	/// absent field its default, its default and its record alike.
	#[beet_core::test]
	async fn a_seed_lands_completed_against_its_document() {
		let (world, seed) = seeded(r#"{"title":"Borscht"}"#).await;
		let completed = value!({ "title": "Borscht", "beets": 1 });
		world
			.get::<Record>(seed)
			.unwrap()
			.value
			.clone()
			.xpect_eq(completed.clone());
		world
			.get::<RecordDefault>(seed)
			.unwrap()
			.0
			.clone()
			.xpect_eq(completed);
		world.get::<RecordFailure>(seed).xpect_none();
	}

	/// A seed its document's fields refuse marks its record invalid, naming
	/// the field.
	#[beet_core::test]
	async fn a_refused_seed_is_marked_invalid() {
		let (world, seed) = seeded(r#"{"beets":"many"}"#).await;
		let failure = world.get::<RecordFailure>(seed).unwrap();
		failure.kind.xpect_eq(RecordFailureKind::Invalid);
		failure.message.to_string().xpect_contains("beets");
	}

	/// A stranger's package cannot run a script on the pages that show it.
	/// Publishing a card that ships an inline `<script>` is not itself
	/// refused, but a builder's page that instances the card refuses it when
	/// built, naming the dependency's file, and renders that refusal in place
	/// of the script, whose payload never reaches the visitor. One slipped
	/// past is blocked in the browser too, under the page's `script-src`
	/// (`page_rule`, and the story's browser re-play).
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn refuses_a_dependency_document_that_runs_a_script() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		let mut files = widgets("1.0.0");
		for (path, text) in files.iter_mut() {
			if path.ends_with("ui/Card.bsx") {
				*text = r#"<section>{$prop:title}<script>globalThis.stolen = 1</script><slot/></section>"#.to_string();
			}
		}
		let refs = files
			.iter()
			.map(|(path, text)| (path.as_str(), text.as_str()))
			.collect::<Vec<_>>();
		// the stranger publishes the scripted card without refusal
		bob.write(&refs)
			.await
			.publish("widgets/main.bsx", &directory(&[&bob]), false)
			.await
			.unwrap();
		// the builder's page that shows it refuses the script, naming the
		// dependency's file, and renders the refusal in its place
		compile_and_boot(
			&alice,
			&directory(&[&alice, &bob]),
			r#"<Dependency package="@bob.test/widgets@1"/>"#,
			r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("ui/Card.bsx")
		.xpect_contains("an inline `<script>`, which no page runs")
		.xnot()
		.xpect_contains("stolen");
	}

	/// A page serves only its own package's files: a file a linked
	/// dependency ships is not published from the dependent's origin, so a
	/// `<script src>` to it has nothing to load (the re-play: a dependency's
	/// file is a 404 from the builder's origin).
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn a_dependency_file_is_not_served_from_the_dependent() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		alice
			.write(&[(
				"todos/main.bsx",
				&todos(
					r#"<Dependency package="@bob.test/widgets@1"/>"#,
					r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
				),
			)])
			.await
			.compile("todos/main.bsx", &directory)
			.await
			.unwrap();
		let (world, root) = boot_world(
			alice.pds.package_space("todos").unwrap(),
			MAIN,
			&directory,
		)
		.await
		.unwrap();
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		linked
			.publishes(&FwdPath::new("widgets/ui/Note.bsx").unwrap())
			.xpect_false();
	}

	/// A requirement bounds the release a compile takes: `@1` resolves a
	/// `1.x` and never a `2.0.0`, published or not, so an update cannot carry
	/// a dependent across a major line unasked.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn resolves_within_the_requirement() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		publish_widgets(&bob, "2.0.0").await;
		compile_and_boot(
			&alice,
			&directory(&[&alice, &bob]),
			r#"<Dependency package="@bob.test/widgets@1"/>"#,
			r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("hi v1.0.0")
		.xnot()
		.xpect_contains("v2.0.0");
	}

	/// Removing a `<Dependency>` but leaving an `<Instance>` of it fails the
	/// compile, naming the document that is no longer reachable: nothing of
	/// the package lingers once its link is gone.
	#[cfg(feature = "bsx")]
	#[beet_core::test]
	async fn a_removed_dependency_leaves_no_reachable_instance() {
		use crate::compile::dependency_fixtures::*;
		let (alice, bob) = (Account::alice(), Account::bob());
		publish_widgets(&bob, "1.0.0").await;
		let directory = directory(&[&alice, &bob]);
		let body =
			r#"<Instance document="widgets/Card.bsx" props={title:"hi"}/>"#;
		compile_and_boot(
			&alice,
			&directory,
			r#"<Dependency package="@bob.test/widgets@1"/>"#,
			body,
			&[],
		)
		.await
		.unwrap()
		.xpect_contains("hi v1.0.0");
		compile_and_boot(&alice, &directory, "", body, &[])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("widgets/Card.bsx");
	}
}
