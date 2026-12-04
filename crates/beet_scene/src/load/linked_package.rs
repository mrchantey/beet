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
/// Linking binds a use to its scene by path through the record's [`Scenes`]:
/// fetched once, parsed once, however many uses, each scene held as an
/// [`InstancePrefab`] keyed by its path and cid in [`PrefabCache`], so a cid
/// never invalidates. [`load`](Self::load) fetches one load set in one round
/// trip, refusing it first when this binary does not meet its requirement.
///
/// On an entry's root it watches its package: a change to the record it was
/// read from relinks it and reloads every use of what changed (see
/// [`PackageWatchPlugin`]).
#[derive(Debug, Clone, Component)]
pub struct LinkedPackage {
	loader: PackageLoader,
	package: Arc<LoadedPackage>,
	/// The package's source files where they are at hand, a source launch's
	/// directory, which a held scene reads its positions from.
	sources: Option<PackageFiles>,
}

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
}

#[cfg(feature = "compile")]
impl SourceCompile {
	/// Compile the entry at `entry` in `source` through `compiler`, fetching
	/// through `cache`.
	pub fn new(
		compiler: PackageCompiler,
		source: BlobStore,
		entry: FwdPath,
		cache: BlobCache,
	) -> Self {
		Self {
			compiler,
			source,
			entry,
			cache,
		}
	}

	/// Compile, then link the package record of the branch compiled, its
	/// sources at hand.
	///
	/// ## Errors
	/// Errors when the package does not compile or its record does not read.
	pub async fn link(&self) -> Result<LinkedPackage> {
		let report = self
			.compiler
			.compile_current(&self.source, &self.entry)
			.await?;
		let name = report.package.name.clone();
		LinkedPackage::open(
			self.compiler.pds().package_space(name.as_str())?,
			&name,
			&PackageVariant::Branch(report.branch),
			self.cache.clone(),
		)
		.await?
		.with_sources(PackageFiles::of_entry(&self.source, &self.entry))
		.xok()
	}

	/// Whether `event` changed one of the sources: a path of the source
	/// directory that is not hidden, its `.beet/` compiled form among them.
	pub fn source_changed(&self, event: &BlobEvent) -> bool {
		self.source.did_change(event)
			&& event
				.root_relative_path()
				.as_str()
				.strip_prefix(self.source.subdir().as_str())
				.is_some_and(|path| {
					!path.split('/').any(|segment| segment.starts_with('.'))
				})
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
	/// Link `package`, read by `loader`.
	pub fn new(loader: PackageLoader, package: LoadedPackage) -> Self {
		Self {
			loader,
			package: Arc::new(package),
			sources: None,
		}
	}

	/// The record read again, linked as this one is, `None` when it has not
	/// moved since it was read.
	///
	/// ## Errors
	/// Errors as [`PackageLoader::read`] does.
	pub async fn reread(&self) -> Result<Option<Self>> {
		let package = self
			.loader
			.read(&self.package.package().name, self.package.variant())
			.await?;
		if package.record().cid == self.package.record().cid {
			return Ok(None);
		}
		Self {
			package: Arc::new(package),
			..self.clone()
		}
		.xsome()
		.xok()
	}

	/// With the package's source files at hand, so each scene it holds names
	/// `path:line:col` for what its uses build, as a parsed document does: a
	/// source launch's, whose directory is the branch it compiled.
	pub fn with_sources(mut self, sources: PackageFiles) -> Self {
		self.sources = Some(sources);
		self
	}

	/// Read the package `name` at its `variant` from the repo `pds` is scoped to,
	/// through `cache`, and link it.
	///
	/// ## Errors
	/// Errors as [`PackageLoader::read`] does.
	pub async fn open(
		pds: Pds,
		name: &PackageName,
		variant: &PackageVariant,
		cache: BlobCache,
	) -> Result<Self> {
		let loader = PackageLoader::new(pds).with_cache(cache);
		let package = loader.read(name, variant).await?;
		Self::new(loader, package).xok()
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
		let parsers = world
			.with(|world: &mut World| DocParsers::of(world).clone())
			.await;
		let pds = PackageLoader::local_pds(source);
		let compiler = PackageCompiler::new(parsers, pds);
		let entry = compiler.entry_of(source, entry).await?;
		SourceCompile::new(compiler, source.clone(), entry, cache)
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
			store.insert(&entry, "<Fragment/>").await?;
		}
		Self::compile(world, store, &entry, BlobCache::new(BlobStore::temp()))
			.await
	}

	/// Load the entry's set, then land this package on `root` and activate
	/// the entry onto it, so its [`Ready`] fires once the entry, and every
	/// use it loads, has built.
	///
	/// ## Errors
	/// Errors when the entry's set is refused or does not load, and when the
	/// entry does not build.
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
				world
					.entity_mut(root)
					.insert(linked)
					.insert_template(InstanceTemplate::entry(prefab))?;
				world.flush();
				Ok(())
			})
			.await
	}

	/// The key this package's documents register their schemas under in
	/// [`SchemaRegistry`]'s by-location index, its repo's did and its name,
	/// so one path in two packages is two entries.
	pub fn schema_package(&self) -> SmolStr {
		format!(
			"{}/{}",
			self.package.record().uri.did(),
			self.package.package().name
		)
		.into()
	}

	/// The loader.
	pub fn loader(&self) -> &PackageLoader { &self.loader }

	/// The package record as read.
	pub fn package(&self) -> &LoadedPackage { &self.package }

	/// The prefab `document` names, if its set has been loaded.
	pub fn held(
		&self,
		world: &World,
		document: &DocPath,
	) -> Result<Option<Arc<InstancePrefab>>> {
		let (path, cid) = self.package.scene(document)?;
		world
			.get_resource::<PrefabCache>()
			.and_then(|cache| cache.get(&path, &cid))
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
		let (path, cid) = self.package.scene(document)?;
		let held = {
			let (path, cid) = (path.clone(), cid.clone());
			world
				.with(move |world: &mut World| {
					world
						.get_resource::<PrefabCache>()
						.and_then(|cache| cache.get(&path, &cid))
				})
				.await
		};
		if let Some(prefab) = held {
			return prefab.xok();
		}
		self.load(world, &path).await?;
		world
			.with(move |world: &mut World| {
				world
					.get_resource::<PrefabCache>()
					.and_then(|cache| cache.get(&path, &cid))
					.ok_or_else(|| {
						bevyhow!("`{path}` is not in its own load set")
					})
			})
			.await
	}

	/// Load the set of the document at `path` in one round trip: its
	/// requirement checked against this binary's [`CrateRegistration`]s,
	/// then every scene not held and every blob fetched in parallel through
	/// the cache, each verified against its cid, and every scene held as a
	/// prefab.
	///
	/// ## Errors
	/// Errors when the requirement is unmet, before anything is fetched, and
	/// when a fetch fails or a body does not decode.
	pub async fn load(
		&self,
		world: &AsyncWorld,
		path: &FwdPath,
	) -> Result<LoadReport> {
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
		// the scenes by every path naming them, and which are held already
		let scenes = set
			.scenes
			.iter()
			.map(|cid| (cid.clone(), self.paths_of(cid)))
			.collect::<Vec<_>>();
		let held = {
			let scenes = scenes.clone();
			world
				.with(move |world: &mut World| {
					let cache = world.get_resource_or_init::<PrefabCache>();
					scenes
						.iter()
						.filter(|(cid, paths)| {
							paths
								.iter()
								.all(|path| cache.get(path, cid).is_some())
						})
						.map(|(cid, _)| cid.clone())
						.collect::<Vec<_>>()
				})
				.await
		};
		let mut report = LoadReport {
			held: held.clone(),
			..default()
		};
		// one round trip: every scene not held and every blob, in parallel
		let fetches = scenes
			.iter()
			.filter(|(cid, _)| !held.contains(cid))
			.map(|(cid, _)| cid.clone())
			.chain(set.blobs.iter().cloned())
			.map(|cid| {
				let loader = self.loader.clone();
				let path = self.package.path_of(&cid);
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
			// a scene no path of this package names (a path dependency's) is
			// fetched with its set but linked by the dependency's own record
			if let Some((_, paths)) = scenes
				.iter()
				.find(|(scene, paths)| scene == &cid && !paths.is_empty())
			{
				bodies.push((cid, paths.clone(), bytes));
			}
		}
		// where its sources are at hand, each document read for its positions
		let mut sources = Vec::new();
		if let Some(files) = &self.sources {
			for (_, paths, _) in &bodies {
				for path in paths {
					match files.resolve(&DocPath::from(path))?.get_media().await
					{
						Ok(bytes) => sources.push((path.clone(), bytes)),
						Err(err) => debug!("`{path}` has no source: {err}"),
					}
				}
			}
		}
		// each body decoded and held under every path naming it, its schema
		// replacing its document's entry in the by-location index
		let package = self.schema_package();
		let documents =
			self.package.scenes().0.keys().cloned().collect::<Vec<_>>();
		world
			.with(move |world: &mut World| -> Result {
				let mut schemas =
					world.get_resource_or_init::<SchemaRegistry>();
				for path in documents {
					schemas.expect_located_in(package.clone(), path);
				}
				let parsers = DocParsers::of(world).clone();
				let mut sources = sources
					.into_iter()
					.filter_map(|(path, bytes)| {
						parsers
							.read(&bytes, Some(&path))
							.map(|source| (path, Arc::new(source)))
							.ok()
					})
					.collect::<HashMap<_, _>>();
				for (cid, paths, bytes) in bodies {
					let body = MediaType::Postcard
						.deserialize::<SceneBody>(&bytes)
						.map_err(|err| bevyhow!("`{}`: {err}", paths[0]))?;
					let body = Arc::new(body);
					for path in paths {
						let mut prefab = InstancePrefab::new(
							world,
							path.clone(),
							cid.clone(),
							body.clone(),
						)?;
						if let Some(source) = sources.remove(&path) {
							prefab = prefab.with_source(source);
						}
						prefab.locate(
							&mut world.get_resource_or_init::<SchemaRegistry>(),
							package.clone(),
						);
						world
							.get_resource_or_init::<PrefabCache>()
							.insert(prefab);
					}
				}
				Ok(())
			})
			.await?;
		report.xok()
	}

	/// Every document whose scene is the body `cid`, one in the usual case.
	fn paths_of(&self, cid: &Cid) -> Vec<FwdPath> {
		self.package
			.scenes()
			.0
			.iter()
			.filter(|(_, scene)| {
				scene.record.uri.rkey().as_str() == cid.as_str()
			})
			.map(|(path, _)| path.clone())
			.collect()
	}
}

/// Observer: load the set of each document a state document names as its
/// schema ([`SchemaRef::Document`]) where the linked package above names it
/// and its record has not landed, so its [`DocumentSchema`] reaches the
/// by-location index as any landed scene's do: a schema-only document no use
/// instantiates is still a shape a state document validates against. The
/// load parks on the state document's [`TemplatePending`] from the moment its
/// schema lands until every one has, so a surface paints it resolved, as a
/// server rendered it.
pub(crate) fn load_located_scenes(
	ev: On<Insert<DocumentSchema>>,
	registry: Option<Res<SchemaRegistry>>,
	schemas: Query<&DocumentSchema>,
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
			registry.is_a_package_document(&path).then_some(())?;
			linked.package().scene(document).ok().map(|(path, _)| path)
		})
		.collect::<Vec<_>>();
	if paths.is_empty() {
		return;
	}
	commands.queue(move |world: &mut World| {
		let guard = TemplatePending::park_on(
			world,
			entity,
			PendingKind::Passive,
			format!("the schema of {}", paths[0]),
		);
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let mut outcome = Ok(());
			for path in paths {
				if let Err(err) = linked.load(&world, &path).await {
					outcome = Err(err);
				}
			}
			world
				.with(move |world: &mut World| guard.resolve(world))
				.await;
			outcome
		});
	});
}

/// The package an entity's references bind to: the nearest [`LinkedPackage`]
/// at or above it.
#[derive(SystemParam)]
pub struct LinkedPackageQuery<'w, 's> {
	packages: AncestorQuery<'w, 's, &'static LinkedPackage>,
}

impl LinkedPackageQuery<'_, '_> {
	/// The package `entity`'s references bind to.
	///
	/// ## Errors
	/// Errors when nothing at or above `entity` links one.
	pub fn get(&self, entity: Entity) -> Result<LinkedPackage> {
		self.packages.get(entity).cloned().map_err(|_| {
			bevyhow!(
				"no package linked at or above {entity}: a runtime loads its \
				 package record first, which a tree built apart from it \
				 reaches through its `ScopeAnchor`"
			)
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A world activating instances and checking requirements.
	fn world() -> World {
		(
			AsyncPlugin,
			DocumentPlugin,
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
		let compiled = source.with_subdir(PackageLoader::PDS_DIR);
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
				let linked =
					LinkedPackage::open(pds, &name(), &variant, cache).await?;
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
		let releaser = PackageReleaser::new(pds.clone());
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

	/// A lazy use is outside its parent's set and loads its own, every scene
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
			space(&pds),
			&name(),
			&MAIN,
			BlobCache::new(BlobStore::temp()),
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
		let releaser = PackageReleaser::new(pds.clone());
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
			nsid!("com.example.plugin#tampered"),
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
}
