//! The cross-platform entry resolution and load core: every binary that runs
//! a beet entry goes through here, as do the `check`/`serve`/`export-static`
//! commands and the wasm Worker entry. A runtime runs from records alone.
//!
//! A launch splits into resolution ([`resolve_entry`]: the package store and
//! where its package comes from, honoring `--package`) and a load
//! ([`load_entry`]): a source directory's package compiled into its own
//! `.beet/pds/` and its package record read back, or a package already
//! compiled read from its PDS (`--package=at://..`), either way verified and
//! linked ([`LinkedPackage`]), the entry's declared secrets loaded, and the
//! entry activated onto a fresh root carrying the package store. A document
//! the entry uses loads its set as the tree builds, holding the root's
//! [`Ready`] until it has. The same path runs on the native async runtime and
//! the single-threaded wasm Worker, so a load never requires a filesystem.
//!
//! ```mermaid
//! flowchart TD
//!     resolve[resolve: the package store and its source] --> source{a source directory?}
//!     source -->|yes| compile[compile main into its .beet/pds]
//!     source -->|no, at://..| open[the package record or release on its PDS]
//!     compile --> link[read, verify and link the package record]
//!     open --> link
//!     link --> secrets[the entry's secrets into the environment]
//!     secrets --> activate[the entry activated onto the root]
//!     activate --> ready[Ready]
//! ```

// the router's own types are the native `--watch` reload's
#[cfg(any(test, all(feature = "client_io", not(target_arch = "wasm32"))))]
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Entry-document file names discovery looks for, in priority order. The native
/// binary walks the cwd and its ancestors for the first match; the `check`/`serve`/
/// `export-static` commands search a single given site dir for it. Shared so both
/// agree on what an entry document is named.
pub const ENTRY_NAMES: &[&str] = &["main.bsx", "main.json"];

/// A resolved entry: the package store its runtime reads plain files through,
/// where its package comes from, and the local dir to watch for dev live
/// reload (`None` for a store with no local root, and always `None` on wasm,
/// where there is no fs-watcher backend).
#[derive(Debug, Clone)]
pub struct ResolvedEntry {
	/// The package store: the source directory, or the package's records.
	pub package_store: BlobStore,
	/// Where the package comes from.
	pub source: EntrySource,
	#[cfg(not(target_arch = "wasm32"))]
	pub watch_dir: Option<AbsPath>,
}

/// On an entry's root: what it was loaded from, so a content reload compiles
/// the same package again and relinks it ([`relink_entry`]).
#[derive(Debug, Clone, Component)]
pub struct LoadedEntry(pub ResolvedEntry);

/// Where a launch's package comes from.
#[derive(Debug, Clone)]
pub enum EntrySource {
	/// A source directory, compiled as it loads: the entry document's path in
	/// the package store, its directory the package's root.
	Source(FwdPath),
	/// A package already compiled, on a PDS: its records alone.
	Records(PdsStore),
}

impl ResolvedEntry {
	/// A source directory's entry at `entry` in `package_store`.
	pub fn source(package_store: BlobStore, entry: FwdPath) -> Self {
		Self {
			#[cfg(not(target_arch = "wasm32"))]
			watch_dir: package_store.watch_dir(),
			package_store,
			source: EntrySource::Source(entry),
		}
	}

	/// A compiled package's records, read through `store`.
	pub fn records(store: PdsStore) -> Self {
		Self {
			package_store: BlobStore::new(store.clone()),
			source: EntrySource::Records(store),
			#[cfg(not(target_arch = "wasm32"))]
			watch_dir: None,
		}
	}

	/// The entry document's path in the package store, `None` for a package
	/// whose record names it.
	pub fn entry(&self) -> Option<&FwdPath> {
		match &self.source {
			EntrySource::Source(entry) => Some(entry),
			EntrySource::Records(_) => None,
		}
	}
}

/// Resolve the package store and where its package comes from. The one
/// launch resolution every world-owning driver runs: the binary's `Startup`
/// loader (native, and the browser the served page boots) and the wasm
/// Worker, each handing in the `--package`/`--store-fork`/`--entry` its
/// process config carries.
///
/// Resolution order:
/// 1. a package uri `package_uri` (`at://<did>/<name>`,
///    `at:space/<did>/<type>/<name>`): the package's records, read through a
///    [`PdsStore`], its entry the one its record names.
/// 2. any other self-rooted `package_uri` (`s3://<bucket>`, `r2://<binding>`,
///    `indexed-db://<db>`, `http:<prefix>`): the store roots itself, so `entry`
///    names the entry document *within* it, defaulting to an [`ENTRY_NAMES`]
///    probe. A deployed task passes `--package=s3://<bucket>` (deploy config as
///    args, not env); a served page's bootstrap passes `--package=http:package`.
/// 3. `entry=<path>`: the entry file itself (a recognized extension) or a
///    directory probed for [`ENTRY_NAMES`]; see [`resolve_entry_path`].
/// 4. otherwise: discovery walks the cwd and its ancestors through an `fs`
///    store for the first [`ENTRY_NAMES`] match.
///
/// The [`StoreUri`] selects the backend (default `fs`), and a `store_fork`
/// (else [`default_store_fork`]) forks a source store into a local one.
///
/// Target-agnostic: wasm runs the same walk wherever the runtime has a
/// filesystem (deno/node through the runner's fs globals); a fs-less runtime
/// (a browser tab) errors with guidance when handed a dir-rooted package store.
pub async fn resolve_entry(
	package_uri: Option<&StoreUri>,
	store_fork: Option<&StoreUri>,
	entry: Option<&str>,
) -> Result<ResolvedEntry> {
	// a compiled package names its own entry
	if let Some(StoreUri::Atproto(package)) = package_uri {
		if let Some(entry) = entry {
			bevybail!(
				"`--entry={entry}` names a document of `{package}`, whose \
				 record names its own entry: drop it"
			);
		}
		return ResolvedEntry::records(PdsStore::from_uri(package)?).xok();
	}
	// a self-rooted store: no local dir and no ancestor walk, so `entry` is a
	// key within the store, defaulting to the entry-name probe.
	if let Some(uri) = package_uri.filter(|uri| uri.is_self_rooted()) {
		let package_store = compose_package_store(uri, store_fork)?;
		let entry = self_rooted_entry_name(&package_store, entry).await?;
		return ResolvedEntry::source(package_store, FwdPath::new(entry)?)
			.xok();
	}

	// dir-rooted: an explicit `entry`, else the ancestor walk. On wasm the `fs`
	// store reads through the runner's fs globals, so a fs-less runtime cannot
	// resolve a dir-rooted entry at all.
	#[cfg(target_arch = "wasm32")]
	if !js_runtime::environment().has_fs() {
		bevybail!(
			"this runtime has no filesystem: pass a self-rooted `--package` \
			(at://<did>/<name>, http:<prefix>, s3://<bucket>, r2://<binding>, \
			indexed-db://<db>)"
		);
	}
	match entry {
		Some(entry) => resolve_entry_path(package_uri, store_fork, entry).await,
		None => discover_entry(package_uri, store_fork).await,
	}
}

/// The store fork a launch naming none gets: a browser reading a remote package
/// store forks into IndexedDB (`indexed-db://beet/<package prefix>`, one database
/// per origin with the package store's own prefix telling its forks apart), so a visitor's
/// first edit lands locally and every later boot reads it. Every other launch
/// reads its package store directly: a native process names its fork dir with
/// `--store-fork=fs:<dir>` when it wants one.
pub fn default_store_fork(package_uri: &StoreUri) -> Option<StoreUri> {
	#[cfg(target_arch = "wasm32")]
	if package_uri.is_remote()
		&& !matches!(package_uri, StoreUri::Atproto(_))
		&& js_runtime::environment() == js_runtime::JsEnvironment::Browser
	{
		return Some(StoreUri::IndexedDb {
			name: "beet".into(),
			path_prefix: package_uri.key_prefix().cloned(),
		});
	}
	let _ = package_uri;
	None
}

/// The package store `uri` names forked into `store_fork` (else
/// [`default_store_fork`]), see [`BlobStoreProvider::compose`].
fn compose_package_store(
	uri: &StoreUri,
	store_fork: Option<&StoreUri>,
) -> Result<BlobStore> {
	let default = store_fork
		.is_none()
		.then(|| default_store_fork(uri))
		.flatten();
	BlobStoreProvider::compose(uri, store_fork.or(default.as_ref()))
}

/// The entry document a self-rooted store serves: `entry` when the launch names
/// one, else the first [`ENTRY_NAMES`] match at the store's root, erroring with
/// guidance on none. Shared by [`resolve_entry`] and a driver that heads the
/// document between builds (the Worker's version check).
pub async fn self_rooted_entry_name(
	package_store: &BlobStore,
	entry: Option<&str>,
) -> Result<String> {
	match entry {
		Some(entry) => entry.to_string(),
		None => probe_entry_names(package_store).await?.ok_or_else(|| {
			bevyhow!(
				"no entry document found in the `--package` backend: looked \
				for {ENTRY_NAMES:?}. Seed one, or pass `--entry=<name>`."
			)
		})?,
	}
	.xok()
}

/// Walk the cwd and its ancestors for the first [`ENTRY_NAMES`] match, resolving
/// through an `fs` [`BlobStore`] at each candidate dir (consistent with the store
/// API and async, rather than a raw `fs_ext` probe). Discovery is the only place
/// a filesystem walk makes sense; no match errors with guidance.
async fn discover_entry(
	package_uri: Option<&StoreUri>,
	store_fork: Option<&StoreUri>,
) -> Result<ResolvedEntry> {
	let start = AbsPath::new(".")?;
	let mut dir = Some(start.clone());
	while let Some(current) = dir {
		let package_store = BlobStore::new(FsStore::new(current.clone()));
		if let Some(entry) = probe_entry_names(&package_store).await? {
			let package_store =
				resolve_package_store(package_uri, store_fork, current)?;
			return ResolvedEntry::source(package_store, FwdPath::new(entry)?)
				.xok();
		}
		dir = current.parent();
	}
	bevybail!(
		"no entry document found: looked for {ENTRY_NAMES:?} in `{start}` and \
		its ancestors. Create a `main.bsx` or pass `--entry=<path>`."
	)
}

/// Resolve an explicit entry path (the binary's `--entry`, a command's `<entry>`
/// positional): a path with an extension names the entry file itself, anything
/// else is a directory probed for the first [`ENTRY_NAMES`] match. Either way
/// the store roots at the entry's directory, the package's root; the
/// `--package` param picks the backend and `--store-fork` forks it into a
/// local store.
pub async fn resolve_entry_path(
	package_uri: Option<&StoreUri>,
	store_fork: Option<&StoreUri>,
	entry: &str,
) -> Result<ResolvedEntry> {
	let path = AbsPath::new(entry)?;
	if path.extension().is_some() {
		// an entry file: its parent is the package's root
		let dir = path.parent().ok_or_else(|| {
			bevyhow!("entry `{path}` has no parent directory")
		})?;
		let entry = path
			.file_name()
			.ok_or_else(|| bevyhow!("entry `{path}` has no file name"))?;
		ResolvedEntry::source(
			resolve_package_store(package_uri, store_fork, dir)?,
			FwdPath::new(entry)?,
		)
		.xok()
	} else {
		// a directory: probe it for an entry document
		let package_store =
			resolve_package_store(package_uri, store_fork, path.clone())?;
		let entry =
			probe_entry_names(&package_store).await?.ok_or_else(|| {
				bevyhow!(
					"no entry document found in `{path}`: looked for {ENTRY_NAMES:?}. \
				Create one, or name the entry file itself."
				)
			})?;
		ResolvedEntry::source(package_store, FwdPath::new(entry)?).xok()
	}
}

/// The first [`ENTRY_NAMES`] match at the store's root, if any.
pub async fn probe_entry_names(
	package_store: &BlobStore,
) -> Result<Option<String>> {
	for name in ENTRY_NAMES {
		if package_store.exists(&FwdPath::new(*name)?).await? {
			return Ok(Some(name.to_string()));
		}
	}
	Ok(None)
}

/// Build the [`BlobStore`] a `--package` [`StoreUri`] names, its filesystem root
/// pinned to `dir` (the resolved entry directory, see [`StoreUri::rooted_at`])
/// and defaulting to a filesystem store there, forked into the `--store-fork`
/// store (likewise pinned). Shared by the binary's entry resolution
/// (the launch config's `--package`) and the `check`/`serve`/`export-static`
/// commands (each command's own `--entry-package` param) so every entry load is
/// store-driven rather than filesystem-bound.
pub fn resolve_package_store(
	package_uri: Option<&StoreUri>,
	store_fork: Option<&StoreUri>,
	dir: AbsPath,
) -> Result<BlobStore> {
	let store = package_uri.cloned().unwrap_or_default().rooted_at(&dir);
	let store_fork = store_fork.map(|fork| fork.rooted_at(&dir));
	compose_package_store(&store, store_fork.as_ref())
}

/// Link the package a resolved entry names, every fetch through `cache`:
///
/// - a source store the process owns (a directory, memory) compiles into the
///   PDS it keeps its compiled form in ([`compile_pds`]), its `main` package
///   record read back, so an edit is always the next load's;
/// - a source store it only reads (a bucket, an http mount, a browser's fork
///   of one) holds the compiled form its publisher wrote beside the sources,
///   read without fetching a source ([`open_compiled`]), and compiles only
///   where it holds none;
/// - a compiled package's record is read from its PDS.
///
/// ## Errors
/// Errors when the package does not compile, or its record does not read.
pub async fn link_entry(
	world: &AsyncWorld,
	resolved: &ResolvedEntry,
	cache: BlobCache,
) -> Result<LinkedPackage> {
	match &resolved.source {
		#[cfg(feature = "compile")]
		EntrySource::Source(entry) => {
			let store = &resolved.package_store;
			if !matches!(store.id(), "fs" | "memory")
				&& let Some(linked) =
					open_compiled(store, entry, cache.clone()).await?
			{
				return linked.xok();
			}
			let parsers = world
				.with(|world: &mut World| DocParsers::of(world).clone())
				.await;
			let pds = compile_pds(store);
			let compiler = PackageCompiler::new(parsers, pds.clone());
			let report = compiler.compile_current(store, entry).await?;
			let name = report.package.name.clone();
			LinkedPackage::open(
				pds.package_space(name.as_str())?,
				&name,
				&PackageVariant::Branch(report.branch),
				cache,
			)
			.await?
			.with_sources(PackageFiles::of_entry(store, entry))
			.xok()
		}
		#[cfg(not(feature = "compile"))]
		EntrySource::Source(entry) => bevybail!(
			"`{entry}` is a source document and this runtime has no compiler: \
			 load a package someone compiled, `--package=at://<did>/<name>`"
		),
		EntrySource::Records(store) => {
			LinkedPackage::open(
				store.pds().clone(),
				store.name(),
				store.variant(),
				cache,
			)
			.await
		}
	}
}

/// The package record of `main` a source store's compiled form holds for the
/// entry at `entry`, `None` where it holds none, or several packages entered
/// by a document of that name: the form a runtime publishing the store wrote
/// at its own launch, so it is current with the sources beside it.
///
/// ## Errors
/// Errors when the compiled form holds the package but its record does not
/// read or verify.
#[cfg(feature = "compile")]
pub async fn open_compiled(
	store: &BlobStore,
	entry: &FwdPath,
	cache: BlobCache,
) -> Result<Option<LinkedPackage>> {
	let pds = PackageCompiler::local_pds(store);
	let Ok(spaces) = pds.list_spaces(&SpaceRef::PACKAGE).await else {
		return Ok(None);
	};
	let entry_name = entry.file_name().unwrap_or_default();
	let mut found = Vec::new();
	for space in spaces {
		let name = PackageName::parse(space.key.as_str())?;
		let branch = PackageVariant::Branch(BranchName::MAIN);
		let Some(record) = pds
			.package_space(name.as_str())?
			.get_record(&PackageRecord::COLLECTION, &branch.rkey(&name))
			.await?
		else {
			continue;
		};
		let named = EntityBodyRecord::try_from(Value::from(record.value))?
			.try_get::<EntryDocument>()?
			.is_some_and(|document| document.0.as_str() == entry_name);
		if named {
			found.push(name);
		}
	}
	let [name] = found.as_slice() else {
		return Ok(None);
	};
	LinkedPackage::open(
		pds.package_space(name.as_str())?,
		name,
		&PackageVariant::Branch(BranchName::MAIN),
		cache,
	)
	.await?
	.xsome()
	.xok()
}

/// Where a source directory's package compiles to: the store's own
/// `.beet/pds/` when the process owns the store (a directory, memory, a
/// local fork), else an emulated PDS in memory, since a bucket or an http
/// store is read, never written.
#[cfg(feature = "compile")]
pub fn compile_pds(store: &BlobStore) -> Pds {
	match store.id() {
		"fs" | "memory" | "fork" => PackageCompiler::local_pds(store),
		_ => Pds::new(EmulatorPds::new(
			Did::parse(PackageCompiler::LOCAL_DID).expect("a valid did"),
			BlobStore::temp(),
		)),
	}
}

/// Load a resolved entry: link its package ([`link_entry`]), load the
/// secrets its entry declares into the process environment, then build the
/// entry onto a fresh root carrying `extra`, the package store, its files
/// ([`PackageFiles`]) and the linked package, answering the root.
///
/// The entry runs itself: its own `CallOnReady` verbs act on their `Ready`, so
/// a render-only command (`check`, `export-static`, the Worker) passes
/// [`DisableCallOnReady`] in `extra` to build the tree disarmed. A driver
/// passes [`PackageStore`] in `extra` to claim the store as the process's
/// canonical one. The root carries no table store: an entry keeping rows, ie a
/// thread's records, declares one.
///
/// A build that fails leaves the root behind, carrying `extra` and the store
/// but no tree: the `--watch` driver's root stays a live-reload site the fix
/// latches onto, and the next build's teardown clears it like any other.
///
/// ## Errors
/// Errors when the package does not link, its entry's set is refused or does
/// not load, or the entry does not build.
pub async fn load_entry(
	world: &AsyncWorld,
	resolved: &ResolvedEntry,
	cache: BlobCache,
	extra: impl Bundle,
) -> Result<Entity> {
	let package_store = resolved.package_store.clone();
	let root = world
		.with(move |world: &mut World| world.spawn((extra, package_store)).id())
		.await;
	load_into(world, resolved, cache, root).await?;
	root.xok()
}

/// [`load_entry`] into `root`, already spawned.
async fn load_into(
	world: &AsyncWorld,
	resolved: &ResolvedEntry,
	cache: BlobCache,
	root: Entity,
) -> Result {
	let linked = link_entry(world, resolved, cache).await?;
	let entry = linked.package().entry().clone();
	let package_store = resolved.package_store.clone();
	load_secrets(&linked, &package_store).await;
	let files = PackageFiles::of_entry(&package_store, &entry);
	let loaded = LoadedEntry(resolved.clone());
	world
		.with(move |world: &mut World| {
			world.entity_mut(root).insert((files, loaded));
		})
		.await;
	linked
		.build_entry(world, root)
		.await
		.map_err(|err| bevyhow!("failed to load entry `{entry}`: {err}"))
}

/// Compile the package the entry at `root` was loaded from again and swap
/// its [`LinkedPackage`], through the same cache, so the next request and
/// every use activated from now on bind the scenes the source now holds.
/// What is built stays built; a structural change reloads the whole entry.
/// A root loaded from records, or from no [`LoadedEntry`], is left alone.
///
/// ## Errors
/// Errors when the package no longer compiles, leaving the previous link.
pub async fn relink_entry(world: &AsyncWorld, root: Entity) -> Result {
	let found = world
		.with(move |world: &mut World| {
			let entity = world.get_entity(root).ok()?;
			(
				entity.get::<LoadedEntry>()?.0.clone(),
				entity.get::<LinkedPackage>()?.loader().cache().clone(),
			)
				.xsome()
		})
		.await;
	let Some((resolved, cache)) = found else {
		return Ok(());
	};
	if !matches!(resolved.source, EntrySource::Source(_)) {
		return Ok(());
	}
	let linked = link_entry(world, &resolved, cache).await?;
	world
		.with(move |world: &mut World| {
			if let Ok(mut entity) = world.get_entity_mut(root) {
				entity.insert(linked);
			}
		})
		.await;
	Ok(())
}

/// Load every [`EntrySecrets`] the entry declared into the process
/// environment, existing wins, before anything in it builds. A document that
/// cannot be opened (no identity, an identity in none of its groups, a
/// corrupt file) is one warning and nothing set, never an error: a cloud
/// box's package store carries no identity, and a contributor without one
/// must still build and run.
async fn load_secrets(linked: &LinkedPackage, package_store: &BlobStore) {
	#[cfg(feature = "vault")]
	{
		let declared = linked
			.package()
			.body()
			.try_get::<EntrySecrets>()
			.ok()
			.flatten()
			.unwrap_or_default();
		for secrets in declared.0 {
			let loaded = async {
				SecretsHandle::in_store(package_store.clone(), &secrets)?
					.load_env_vars()
					.await
			};
			if let Err(err) = loaded.await {
				warn!("secrets `{}`: {err}", secrets.label);
			}
		}
	}
	#[cfg(not(feature = "vault"))]
	let _ = (linked, package_store);
}

/// Load a resolved entry into an owned world and settle it to readiness, so
/// the documents its uses load land before the caller serves. The
/// world-owning driver path (the wasm Worker, a one-shot build); an in-app
/// caller settles via [`TemplatePending::settle`] instead. Returns the entry
/// root.
///
/// The build is disarmed ([`DisableCallOnReady`]): this driver serves each
/// request itself, so the entry's declared servers must not start.
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
pub async fn load_entry_owned(
	world: &mut World,
	resolved: ResolvedEntry,
) -> Result<Entity> {
	let root = world
		.run_async_local_then(async move |world| {
			load_entry(
				&world,
				&resolved,
				BlobCache::local(),
				(DisableCallOnReady, PackageStore),
			)
			.await
		})
		.await?;
	TemplatePending::settle_owned(world).await;
	Ok(root)
}

/// The `--watch` entry load (native-only): install the live-reload driver
/// ([`EntryReloader`]), then do the first load through the same
/// [`reload_watched`] path a structural change re-runs (which also recomputes
/// the structural source set per load).
///
/// So editing the entry document or a document it uses recompiles the
/// package and tears the old scene down, loading it again with no leaked
/// entities (servers rebind, sockets reconnect), while a markdown or layout
/// edit keeps the light content re-fire. The whole of what `beet --watch` runs
/// after resolving its entry, so a test boots the exact driver path.
#[cfg(all(feature = "client_io", not(target_arch = "wasm32")))]
pub async fn load_watched(
	world: &AsyncWorld,
	resolved: ResolvedEntry,
	cache: BlobCache,
) -> Result {
	// the driver's reload callback, re-cloning the entry per load (it is an
	// `Fn`, re-run on every structural change). The structural source set
	// starts empty; the first load below populates it.
	let reload = {
		let (resolved, cache) = (resolved.clone(), cache.clone());
		move |world: AsyncWorld| -> LocalBoxedFuture<'static, Result> {
			let (resolved, cache) = (resolved.clone(), cache.clone());
			Box::pin(
				async move { reload_watched(&world, resolved, cache).await },
			)
		}
	};
	world
		.with(move |world: &mut World| {
			world.insert_resource(EntryReloader::new(default(), reload));
		})
		.await;
	// the first load: a no-op teardown, then the fresh `BeetSceneRoot`.
	reload_watched(world, resolved, cache).await
}

/// Load the `--watch` entry into a fresh [`BeetSceneRoot`], the shared path the
/// first load and every structural reload run: tear down the previous entry
/// scene via [`BeetSceneRoot::despawn_all`] (servers close, sockets drop; a
/// no-op the first time), compile and link the package again, and build a
/// fresh root marked [`BeetSceneRoot`] + [`LiveReload`] with its own entry
/// [`WatchDir`]. The fresh root's server children re-boot (rebinding their
/// ports), so a browser's dropped `/__client_io` socket reconnects and reloads
/// into the new tree.
///
/// Once the tree settles, the structural source set is read off it
/// (`entry_source_paths`) and handed to the [`EntryReloader`], so a document this
/// very edit uses is structural on the next one without a restart. A load
/// that fails leaves the previous set in place, the entry in it, so the fix
/// reloads.
///
/// Gated on `client_io`: live reload is the browser channel plus the fs watcher,
/// so a binary that links neither simply has no `--watch`.
#[cfg(all(feature = "client_io", not(target_arch = "wasm32")))]
pub async fn reload_watched(
	world: &AsyncWorld,
	resolved: ResolvedEntry,
	cache: BlobCache,
) -> Result {
	let entry = resolved
		.entry()
		.cloned()
		.ok_or_else(|| bevyhow!("a compiled package has no source to watch"))?;
	// the entry is known before the load, so a first load that fails is
	// reloaded by its fix
	let known = entry.clone();
	let package_store = resolved.package_store.clone();
	let root = world
		.with(move |world: &mut World| -> Entity {
			if let Some(mut reloader) =
				world.get_resource_mut::<EntryReloader>()
			{
				reloader.add_source(known);
			}
			// the entry's own dir, watched for edits to the entry doc and what
			// it uses; on the root from the start, so a failed load's fix is
			// still seen.
			let entry_watch =
				WatchDir::for_entry(&package_store, entry.as_str());
			// tear down the previous entry scene so servers close and sockets
			// drop before the fresh tree binds (a no-op the first time).
			BeetSceneRoot::despawn_all(world);
			world
				.spawn((
					BeetSceneRoot,
					LiveReload::new(),
					PackageStore,
					OnSpawn::insert_option(entry_watch),
					package_store,
				))
				.id()
		})
		.await;
	load_into(world, &resolved, cache, root).await?;
	// a document activates asynchronously, so the tree names every one it
	// uses only once it has settled.
	TemplatePending::settle(world).await;
	let entry = resolved.entry().cloned().unwrap_or_default();
	world
		.with(move |world: &mut World| {
			let structural = entry_source_paths(world, root, &entry);
			if let Some(mut reloader) =
				world.get_resource_mut::<EntryReloader>()
			{
				reloader.set_sources(structural);
			}
		})
		.await;
	Ok(())
}

/// The structural entry sources whose change triggers a full reload (versus
/// the light content re-fire a markdown or layout edit gets), each
/// store-root-relative (matching the [`BlobEvent`] paths the watcher emits):
/// the entry document and every document the built tree under `root` used,
/// read off its [`Activation`]s. One inside an excluded `bx:cfg` branch was
/// never activated, so is never among them.
///
/// The walk stops at a [`RoutesDir`]: a page's document activates per request
/// into a detached tree, recorded nowhere, so what it uses is a content source
/// and an edit to it must never promote to a full reload.
#[cfg(all(feature = "client_io", not(target_arch = "wasm32")))]
fn entry_source_paths(
	world: &mut World,
	root: Entity,
	entry: &FwdPath,
) -> HashSet<FwdPath> {
	let package = entry.parent().unwrap_or_default();
	let used = world.with_state::<(
		Query<&Activation>,
		Query<&Children>,
		Query<(), With<RoutesDir>>,
	), _>(|(activations, children, routes_dirs)| {
		let mut stack = vec![root];
		let mut paths = Vec::new();
		while let Some(entity) = stack.pop() {
			paths.extend(
				activations
					.get(entity)
					.map(|activation| package.join(&activation.path)),
			);
			if routes_dirs.contains(entity) {
				continue;
			}
			stack.extend(children.get(entity).into_iter().flatten());
		}
		paths
	});
	used.into_iter().chain([entry.clone()]).collect()
}

/// Linking a hand-built tree in a test, and loading a package as a launch
/// does.
#[cfg(all(test, feature = "compile"))]
pub(crate) mod test_package {
	use super::*;

	/// A store holding `files`.
	pub async fn store(files: &[(&str, &str)]) -> BlobStore {
		let store = BlobStore::temp();
		for (path, text) in files {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		store
	}

	/// A store holding `files` and the package they compile to, for the root
	/// of a tree a test builds by hand.
	pub async fn link_files(
		world: &mut World,
		files: &[(&str, &str)],
	) -> (BlobStore, LinkedPackage) {
		let store = store(files).await;
		let linked = link(world, &store).await;
		(store, linked)
	}

	/// The `main.bsx` entry of `store` compiled, loaded disarmed and settled,
	/// as a launch loads it, answering its root.
	pub async fn load(world: &mut World, store: &BlobStore) -> Entity {
		let resolved =
			ResolvedEntry::source(store.clone(), fwd_path!("main.bsx"));
		let root = world
			.run_async_local_then(async move |world| {
				load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					DisableCallOnReady,
				)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(world).await;
		root
	}

	/// [`load`] a store of `files`.
	pub async fn load_files(
		world: &mut World,
		files: &[(&str, &str)],
	) -> Entity {
		let store = store(files).await;
		load(world, &store).await
	}

	/// The documents of `store` compiled and linked as one package, through
	/// [`LinkedPackage::compile_documents`]: insert the answer beside the store
	/// on the root of a tree a test builds by hand.
	pub async fn link(world: &mut World, store: &BlobStore) -> LinkedPackage {
		let store = store.clone();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile_documents(&world, &store).await
			})
			.await
			.unwrap()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Load `resolved` into `world` disarmed, through a cache of its own.
	async fn load(
		world: &mut World,
		resolved: ResolvedEntry,
	) -> Result<Entity> {
		world
			.run_async_local_then(async move |world| {
				load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					(),
				)
				.await
			})
			.await
	}

	/// Compile and load `source` as the `main.bsx` entry of an in-memory store,
	/// through the same resolve and load a launch runs.
	async fn build_source(world: &mut World, source: &str) -> Result<Entity> {
		let store = test_package::store(&[("main.bsx", source)]).await;
		load(world, ResolvedEntry::source(store, fwd_path!("main.bsx"))).await
	}

	/// The shared core loads an entry from any store: an in-memory store here, so
	/// it runs storage-agnostic (on wasm too), no filesystem involved. The entry's
	/// `<Status/>` lands on the built router root.
	#[beet_core::test]
	async fn builds_an_entry_from_an_in_memory_store() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = build_source(&mut world, "<Router><Status/></Router>")
			.await
			.unwrap();
		// its store is bytes alone: an entry keeping rows declares a table store
		world.entity(root).contains::<BlobStore>().xpect_true();
		world.entity(root).contains::<TableStore>().xpect_false();
		// linked to the package record it compiled to
		world.entity(root).contains::<LinkedPackage>().xpect_true();
		// the entry built into a router root carrying the route it declares
		world.entity(root).contains::<Router>().xpect_true();
		world
			.entity(root)
			.get::<RouteTree>()
			.unwrap()
			.find(&["status"])
			.xpect_some();
	}

	/// The readiness gate settles and returns once the entry has nothing pending.
	/// This entry has no `<RoutesDir>` and uses nothing, so it is ready the
	/// moment the load returns; the gate must return rather than hang.
	#[beet_core::test]
	async fn gate_settles_when_ready() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		build_source(&mut world, "<Router/>").await.unwrap();
		// returns rather than hanging, nothing being pending on this entry.
		TemplatePending::settle_owned(&mut world).await;
	}

	/// An unmet `<RequireCfg>` refuses the load before the tree builds, nested
	/// in the root element or beside it: the loader checks the entry's load
	/// set first, so nothing it declares spawns and no `CallOnReady` action
	/// runs in a binary that cannot support it (the windowed `wgpu-action.bsx`
	/// drove its fox on a headless binary).
	#[beet_core::test]
	async fn unmet_requirement_refuses_the_build() {
		for source in [
			r#"<Router><RequireCfg cfg="feature:nosuch"/><Status/></Router>"#,
			r#"<RequireCfg cfg="feature:nosuch"/><Router><Status/></Router>"#,
		] {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			build_source(&mut world, source)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("feature:nosuch");
			world
				.query_filtered::<(), Or<(With<Router>, With<RequireCfg>)>>()
				.iter(&world)
				.count()
				.xpect_eq(0);
		}
	}

	/// An entry is a document like any other, so it may have several roots, a
	/// declaration beside the rest among them, each built under a bare root.
	#[beet_core::test]
	async fn several_roots_build() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.spawn(
			CrateRegistration::new(
				"beet-cli",
				Version::parse("0.0.9").unwrap(),
			)
			.with_feature("extra")
			.with_skip_prefix(),
		);
		let root = build_source(
			&mut world,
			r#"<RequireCfg cfg="feature:extra"/>
			<Router><Status/></Router>
			<Sequence/>
			<RequireCfg cfg="version:0.0.1" bx:cfg="version:0.0.1"/>"#,
		)
		.await
		.unwrap();
		world.entity(root).contains::<Router>().xpect_false();
		world.get::<Children>(root).unwrap().len().xpect_eq(4);
		// the site is found under the root however many it has
		RouteTree::of(&world, root)
			.unwrap()
			.find(&["status"])
			.xpect_some();
	}

	/// Every root declaring `CallOnReady` runs: nothing calls an entry's root.
	#[beet_core::test]
	async fn each_armed_root_runs() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		build_source(
			&mut world,
			"<Sequence {CallOnReady}/><Sequence/><Sequence {CallOnReady}/>",
		)
		.await
		.unwrap();
		let calls = world
			.query_filtered::<(), With<CallOnReady>>()
			.iter(&world)
			.count();
		calls.xpect_eq(2);
		// frame by frame rather than a settle, which stops at the first exit
		// while the other root's call may still be running, read through a
		// cursor since the message buffer drops what two updates have passed
		let mut cursor = world.resource::<Messages<AppExit>>().get_cursor();
		let mut exits = 0;
		for _ in 0..1_000 {
			exits += cursor.read(world.resource::<Messages<AppExit>>()).count();
			if exits >= calls {
				break;
			}
			world.update_local();
			AsyncRunner::tick(&world).await;
		}
		exits.xpect_eq(calls);
	}

	/// The entry's declared document lands in the process environment as the
	/// entry loads, before anything builds: an identity handed in through the
	/// environment opens it, and a record already set is left alone.
	#[cfg(all(feature = "vault", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn loading_sets_the_entry_secrets() {
		let identity = AgeIdentity::generate();
		let mut identities = AgeIdentityFile::default();
		identities.push(identity.clone());
		let mut document = SecretsDocument::default();
		for name in ["BEET_TEST_LAUNCH_LOADED", "BEET_TEST_LAUNCH_KEPT"] {
			document
				.set(
					&identities,
					"default",
					name,
					"from-document",
					SecretRecord {
						role: Some(SecretRole::EnvVar),
						..default()
					},
				)
				.unwrap();
		}
		let package_store =
			test_package::store(&[("main.bsx", "<Router><Secrets/></Router>")])
				.await;
		SecretsHandle::new(package_store.clone(), "secrets.toml")
			.unwrap()
			.write(&document)
			.await
			.unwrap();
		// SAFETY: test-only, names no other test reads; the identity is the
		// process's for the load
		let previous = env_ext::var(AgeIdentityFile::ENV_VAR).ok();
		unsafe {
			env_ext::set_var(AgeIdentityFile::ENV_VAR, &identity.to_string())
				.unwrap();
			env_ext::set_var("BEET_TEST_LAUNCH_KEPT", "from-shell").unwrap();
		}
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		load(
			&mut world,
			ResolvedEntry::source(package_store, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		env_ext::var("BEET_TEST_LAUNCH_LOADED")
			.unwrap()
			.xpect_eq("from-document");
		env_ext::var("BEET_TEST_LAUNCH_KEPT")
			.unwrap()
			.xpect_eq("from-shell");
		unsafe {
			match previous {
				Some(value) => {
					env_ext::set_var(AgeIdentityFile::ENV_VAR, &value)
				}
				None => env_ext::remove_var(AgeIdentityFile::ENV_VAR),
			}
			.unwrap();
			env_ext::remove_var("BEET_TEST_LAUNCH_LOADED").unwrap();
			env_ext::remove_var("BEET_TEST_LAUNCH_KEPT").unwrap();
		}
	}

	/// An entry file roots its store at its own directory, the package's
	/// root.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn an_entry_file_roots_its_package() {
		let tmp = TempDir::new().unwrap();
		let entry_dir = tmp.path().join("app");
		fs_ext::create_dir_all(&entry_dir).unwrap();
		fs_ext::write(entry_dir.join("main.bsx"), "<Router/>").unwrap();
		let resolved =
			resolve_entry_path(None, None, entry_dir.join("main.bsx").as_str())
				.await
				.unwrap();
		resolved.entry().unwrap().as_str().xpect_eq("main.bsx");
		resolved.watch_dir.xpect_eq(Some(entry_dir));
	}

	/// A store fork composes over the resolved package store: a launch on a
	/// remote one with `--store-fork` composes the pair, reading the entry
	/// through the upstream and holding the fork locally.
	#[beet_core::test]
	async fn a_store_fork_composes_over_the_package() {
		let upstream = StoreUri::parse("memory://fork-upstream").unwrap();
		let local = StoreUri::parse("memory://fork-local").unwrap();
		let seeded = BlobStore::from_uri(&upstream).unwrap();
		seeded
			.insert(&fwd_path!("main.bsx"), "<Router/>")
			.await
			.unwrap();
		let resolved = resolve_entry(Some(&upstream), Some(&local), None)
			.await
			.unwrap();
		resolved.entry().unwrap().as_str().xpect_eq("main.bsx");
		resolved.package_store.id().xpect_eq("fork");
		resolved
			.package_store
			.insert(&fwd_path!("fork.json"), "{}")
			.await
			.unwrap();
		BlobStore::from_uri(&local)
			.unwrap()
			.exists(&fwd_path!("fork.json"))
			.await
			.unwrap()
			.xpect_true();
		seeded
			.exists(&fwd_path!("fork.json"))
			.await
			.unwrap()
			.xpect_false();
		// no store fork natively: the package store is read directly
		resolve_entry(Some(&upstream), None, None)
			.await
			.unwrap()
			.package_store
			.id()
			.xpect_eq("memory");
	}

	/// A package someone compiled boots from its records alone through
	/// `--package=at://..`, a `PdsStore` over an emulated PDS: from the
	/// package's space at its branch, and from the public repo at its
	/// published release, its plain files read through the same records.
	#[beet_core::test]
	async fn boots_from_a_package_uri() {
		let source = StoreUri::parse("memory://package-uri-source").unwrap();
		let store = BlobStore::from_uri(&source).unwrap();
		for (path, text) in [
			(
				"main.bsx",
				r#"<Package name="todos" version="1.0.0"/><Router><Instance document="./hello"/></Router>"#,
			),
			("hello.bsx", r#"<Route path="hello"/>"#),
			("notes.txt", "kept"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		// compiled by one runtime, released and published
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		load(
			&mut world,
			ResolvedEntry::source(store.clone(), fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		let pds = PackageCompiler::local_pds(&store);
		let package = pds
			.package_space("todos")
			.unwrap()
			.get_record(
				&PackageRecord::COLLECTION,
				&PackageVariant::Branch(BranchName::MAIN)
					.rkey(&PackageName::parse("todos").unwrap()),
			)
			.await
			.unwrap()
			.unwrap();
		let releaser = PackageReleaser::new(pds);
		let release = releaser.release(&package.strong_ref()).await.unwrap();
		releaser.publish(&release.record, false).await.unwrap();
		// booted by another from its records alone, both ways
		for uri in [
			"at:space/did:web:localhost/org.beet.space.package/todos?pds=memory://package-uri-source/.beet/pds",
			"at://did:web:localhost/todos?pds=memory://package-uri-source/.beet/pds",
		] {
			let uri = StoreUri::parse(uri).unwrap();
			let resolved = resolve_entry(Some(&uri), None, None).await.unwrap();
			resolved.package_store.id().xpect_eq(PdsStore::ID);
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = load(&mut world, resolved.clone()).await.unwrap();
			TemplatePending::settle_owned(&mut world).await;
			world.get::<TemplateError>(root).xpect_none();
			world
				.with_state::<Query<&Activation>, _>(|query| {
					query.iter().any(|activation| {
						activation.path.as_str() == "hello.bsx"
					})
				})
				.xpect_true();
			resolved
				.package_store
				.get(&fwd_path!("notes.txt"))
				.await
				.unwrap()
				.to_vec()
				.xpect_eq(b"kept".to_vec());
		}
		resolve_entry(
			Some(
				&StoreUri::parse("at://did:web:localhost/todos?pds=memory://x")
					.unwrap(),
			),
			None,
			Some("main.bsx"),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("names its own entry");
	}

	/// A store the process only reads (a fork of a published one here) loads
	/// the compiled form its publisher wrote beside the sources, compiling
	/// nothing, so a browser reading a served package fetches no source.
	#[beet_core::test]
	async fn a_read_store_loads_its_compiled_form() {
		let upstream = StoreUri::parse("memory://compiled-upstream").unwrap();
		let local = StoreUri::parse("memory://compiled-local").unwrap();
		let published = BlobStore::from_uri(&upstream).unwrap();
		published
			.insert(&fwd_path!("main.bsx"), "<Router/>")
			.await
			.unwrap();
		// the publisher compiles at its own launch
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		load(
			&mut world,
			ResolvedEntry::source(published, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		// a reader over a fork of it links the same record, writing nothing
		let resolved = resolve_entry(Some(&upstream), Some(&local), None)
			.await
			.unwrap();
		resolved.package_store.id().xpect_eq("fork");
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = load(&mut world, resolved).await.unwrap();
		world.entity(root).contains::<Router>().xpect_true();
		BlobStore::from_uri(&local)
			.unwrap()
			.list()
			.await
			.unwrap()
			.xpect_empty();
	}

	/// Every `--watch` reload fires a fresh [`Ready`] on its fresh entry root,
	/// so a reloaded tree boots exactly as the first one did: nothing is
	/// retained between loads.
	#[cfg(all(feature = "client_io", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn reload_fires_ready_every_time() {
		let package_store =
			test_package::store(&[("main.bsx", "<Router/>")]).await;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let readies = Store::new(0);
		let recorder = readies.clone();
		// the entry root is the one marked `BeetSceneRoot`.
		world.add_observer(
			move |ev: On<Ready>, entries: Query<(), With<BeetSceneRoot>>| {
				if entries.contains(ev.entity) {
					recorder.set(recorder.get() + 1);
				}
			},
		);
		let resolved =
			ResolvedEntry::source(package_store, fwd_path!("main.bsx"));
		world
			.run_async_local_then(move |world| async move {
				for _ in 0..2 {
					reload_watched(
						&world,
						resolved.clone(),
						BlobCache::new(BlobStore::temp()),
					)
					.await
					.unwrap();
				}
			})
			.await;
		readies.get().xpect_eq(2);
	}

	/// A reload that fails (a typo in the entry) still leaves exactly one
	/// [`LiveReload`] site carrying the store, so the fix latches a reload on
	/// it and the next one tears it down: the dev loop survives a broken
	/// save rather than needing a restart.
	#[cfg(all(feature = "client_io", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn failed_reload_keeps_the_site_reloadable() {
		let package_store = BlobStore::temp();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		// per reload: whether it loaded, and the live sites it left behind
		let outcomes = Store::new(Vec::new());
		let recorder = outcomes.clone();
		let store = package_store.clone();
		world
			.run_async_local_then(move |world| async move {
				for source in ["<Router/>", "<Router {", "<Router/>"] {
					store.insert(&fwd_path!("main.bsx"), source).await.unwrap();
					let built = reload_watched(
						&world,
						ResolvedEntry::source(
							store.clone(),
							fwd_path!("main.bsx"),
						),
						BlobCache::new(BlobStore::temp()),
					)
					.await
					.is_ok();
					let sites = world
						.with(|world| {
							world.with_state::<Query<
								(),
								(
									With<LiveReload>,
									With<BlobStore>,
									With<BeetSceneRoot>,
								),
							>, _>(|query| query.iter().count())
						})
						.await;
					recorder.push((built, sites));
				}
			})
			.await;
		outcomes
			.get()
			.xpect_eq(vec![(true, 1), (false, 1), (true, 1)]);
	}

	/// The structural set is read off the built tree: the entry and every
	/// document it used, transitively. A `Layout.bsx` only a per-request
	/// route uses is never in the tree, so it stays a content source, as does the
	/// route it wraps.
	#[cfg(all(feature = "client_io", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn structural_sources_include_entry_documents() {
		let files = [
			(
				"app/main.bsx",
				r#"<Router {Layout(Document("templates/Layout.bsx"))}><Instance document="templates/Styles.bsx"/><RoutesDir src="app/routes"/></Router>"#,
			),
			(
				"app/templates/Styles.bsx",
				r#"<Instance document="./widgets/Swatch"/>"#,
			),
			("app/templates/widgets/Swatch.bsx", "<i class=\"a\"/>"),
			("app/templates/Layout.bsx", "<html><slot/></html>"),
			("app/routes/index.md", "# Home"),
		];
		let package_store = test_package::store(&files).await;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(EntryReloader::new(default(), |_| {
			Box::pin(async { Ok(()) })
		}));
		world
			.run_async_local_then(move |world| async move {
				reload_watched(
					&world,
					ResolvedEntry::source(
						package_store,
						fwd_path!("app/main.bsx"),
					),
					BlobCache::new(BlobStore::temp()),
				)
				.await
				.unwrap();
			})
			.await;
		let reloader = world.resource::<EntryReloader>();
		files
			.iter()
			.map(|(path, _)| FwdPath::new(*path).unwrap())
			.filter(|path| reloader.is_structural(path))
			.collect::<HashSet<_>>()
			.xpect_eq(
				[
					"app/main.bsx",
					"app/templates/Styles.bsx",
					"app/templates/widgets/Swatch.bsx",
				]
				.into_iter()
				.map(|path| FwdPath::new(path).unwrap())
				.collect::<HashSet<_>>(),
			);
	}

	/// An entry using a document: the document resolves from the entry's
	/// directory and its use is recorded, beside the entry's own activation.
	#[beet_core::test]
	async fn an_entry_uses_documents() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = test_package::store(&[
			(
				"main.bsx",
				r#"<Router><Instance document="./routes"/></Router>"#,
			),
			("routes.bsx", r#"<Route path="hello"/>"#),
		])
		.await;
		let root = load(
			&mut world,
			ResolvedEntry::source(store, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		world.get::<TemplateError>(root).xpect_none();
		world
			.with_state::<Query<&Activation>, _>(|query| {
				query
					.iter()
					.map(|activation| activation.path.to_string())
					.collect::<HashSet<_>>()
			})
			.xpect_eq(
				["main.bsx", "routes.bsx"]
					.into_iter()
					.map(String::from)
					.collect::<HashSet<_>>(),
			);
	}
}
