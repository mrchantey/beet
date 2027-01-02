//! The cross-platform entry resolution and load core: every binary that runs
//! a beet entry goes through here, as do the `check`/`serve`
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

// read only by the cases gated on `compile`
use super::PackageRepo;
#[cfg(test)]
#[allow(unused_imports)]
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Entry-document file names discovery looks for, in priority order. The native
/// binary walks the cwd and its ancestors for the first match; the `check`/`serve`
/// commands search a single given site dir for it. Shared so both
/// agree on what an entry document is named.
pub const ENTRY_NAMES: &[&str] = &["main.bsx", "main.json"];

/// A launch naming no entry, from a folder holding none and with none in any
/// folder above it: there is nothing to run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
	"no entry document found: looked for {ENTRY_NAMES:?} in `{start}` and its \
	 ancestors. Create a `main.bsx` or pass `--entry=<path>`."
)]
pub struct NoEntryFound {
	/// The folder the launch started from.
	pub start: AbsPath,
}

/// A resolved entry: the package store its runtime reads plain files through,
/// and where its package comes from.
#[derive(Debug, Clone)]
pub struct ResolvedEntry {
	/// The package store: the source directory, or the package's records.
	pub package_store: BlobStore,
	/// Where the package comes from.
	pub source: EntrySource,
	/// The cid a compiled package's record must have (`--package-cid`), so a
	/// deployed process runs exactly the release its deploy published.
	pub pin: Option<Cid>,
	/// The package uri a launch from records named, where its records are an
	/// emulated repo's a page can publish ([`PackageRepo`]).
	pub repo: Option<PackageUri>,
	/// Each address the package was at before the one it is read from
	/// ([`followed`](Self::followed)).
	pub moves: PackageMoves,
}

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
			package_store,
			source: EntrySource::Source(entry),
			pin: None,
			repo: None,
			moves: default(),
		}
	}

	/// A compiled package's records, read through `store`.
	pub fn records(store: PdsStore) -> Self {
		Self {
			package_store: BlobStore::new(store.clone()),
			source: EntrySource::Records(store),
			pin: None,
			repo: None,
			moves: default(),
		}
	}

	/// The compiled package `uri` names, its records read through a
	/// [`PdsStore`] and, where they are an emulated repo's, the repo kept for
	/// a page to publish.
	///
	/// ## Errors
	/// Errors where `uri`'s PDS does not build.
	pub fn package(uri: &PackageUri) -> Result<Self> {
		Self {
			repo: uri.pds.is_some().then(|| uri.clone()),
			..Self::records(PdsStore::from_uri(uri)?)
		}
		.xok()
	}

	/// Keep every file a compiled package's store reads in `cache`, where its
	/// scenes are kept too, so one read twice, or by a later launch, is fetched
	/// once. A source directory's files are read where they are.
	pub fn kept_in(mut self, cache: &BlobCache) -> Self {
		if let EntrySource::Records(store) = &mut self.source {
			*store = store.clone().with_cache(cache.clone());
			self.package_store = BlobStore::new(store.clone());
		}
		self
	}

	/// [`kept_in`](Self::kept_in) `cache` in a browser, whose every file comes
	/// over the network. Anywhere else a file is read from its PDS each time:
	/// a server passes a long one on as it arrives, and a Cloudflare Worker's
	/// cache would hold every one in its memory.
	pub(crate) fn kept_in_browser(self, cache: &BlobCache) -> Self {
		match is_browser() {
			true => self.kept_in(cache),
			false => self,
		}
	}

	/// Pin a compiled package's record to `cid`, the `--package-cid` a
	/// deploy hands its process.
	///
	/// ## Errors
	/// Errors on a pin of a source directory, which has no record until it
	/// compiles.
	pub fn pinned(mut self, cid: Option<&Cid>) -> Result<Self> {
		let Some(cid) = cid else {
			return self.xok();
		};
		if let EntrySource::Source(entry) = &self.source {
			bevybail!(
				"`--package-cid={cid}` pins a compiled package, and `{entry}` \
				 is a source directory's: name its record, \
				 `--package=at://<did>/<name>@<version>`"
			);
		}
		self.pin = Some(cid.clone());
		self.xok()
	}

	/// This entry read from the account its package is at now, where the one
	/// named says it moved ([`MovedRecord`]). One that names a release, pins a
	/// cid or reads an emulated repo runs exactly what it names, moved or not,
	/// and so does one whose new address does not read, with a warning, since
	/// what a package released where it was stays readable.
	pub async fn followed(mut self, directory: &PdsDirectory) -> Self {
		let EntrySource::Records(store) = &self.source else {
			return self;
		};
		if self.pin.is_some()
			|| self.repo.is_some()
			|| matches!(store.variant(), PackageVariant::Version(_))
		{
			return self;
		}
		let followed: Result<Option<(FollowedPackage, PdsStore)>> = async {
			let found = directory
				.follow(store.pds().clone(), store.name().clone())
				.await?;
			if found.moved_from.is_empty() {
				return Ok(None);
			}
			let moved = PdsStore::new(
				found.pds.clone(),
				found.name.clone(),
				store.variant().clone(),
			);
			moved.refresh().await?;
			let moved = match store.cache() {
				Some(cache) => moved.with_cache(cache.clone()),
				None => moved,
			};
			Ok(Some((found, moved)))
		}
		.await;
		match followed {
			Ok(None) => self,
			Ok(Some((found, moved))) => {
				if let Ok(address) = found.address() {
					info!(
						"`{}` moved to `{address}`, which this opens",
						found.moved_from[0]
					);
				}
				self.moves.0.extend(found.moved_from);
				Self {
					moves: self.moves,
					..Self::records(moved)
				}
			}
			Err(err) => {
				warn!(
					"where `{}` moved does not open, so it opens where it \
					 was: {err}",
					store.record_uri()
				);
				self
			}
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
/// Worker, each handing in the `--package`/`--replica`/`--entry` its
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
/// The [`StoreUri`] selects the backend (default `fs`), and a `replica`
/// (else [`default_replica`]) replicates a source store into a local one.
///
/// Target-agnostic: wasm runs the same walk wherever the runtime has a
/// filesystem (deno/node through the runner's fs globals); a fs-less runtime
/// (a browser tab) errors with guidance when handed a dir-rooted package store.
pub async fn resolve_entry(
	package_uri: Option<&StoreUri>,
	replica: Option<&StoreUri>,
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
		return ResolvedEntry::package(package);
	}
	// a self-rooted store: no local dir and no ancestor walk, so `entry` is a
	// key within the store, defaulting to the entry-name probe.
	if let Some(uri) = package_uri.filter(|uri| uri.is_self_rooted()) {
		let package_store = compose_package_store(uri, replica)?;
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
		Some(entry) => resolve_entry_path(package_uri, replica, entry).await,
		None => discover_entry(package_uri, replica).await,
	}
}

/// The replica a launch naming none gets: a browser reading a remote package
/// store replicates into IndexedDB (`indexed-db://beet/<package prefix>`, one database
/// per origin with the package store's own prefix telling its replicas apart), so a visitor's
/// first edit lands locally and every later boot reads it. A tab and its
/// origin's service worker resolve the same replica, the tab writing it and the
/// worker reading it. Every other launch reads its package store directly: a
/// native process names its replica dir with `--replica=fs:<dir>` when it
/// wants one.
pub fn default_replica(package_uri: &StoreUri) -> Option<StoreUri> {
	(is_browser()
		&& package_uri.is_remote()
		&& !matches!(package_uri, StoreUri::Atproto(_)))
	.then(|| StoreUri::IndexedDb {
		name: "beet".into(),
		path_prefix: package_uri.key_prefix().cloned(),
	})
}

/// Whether this runtime is a browser's, its tab or its service worker.
fn is_browser() -> bool {
	cfg_if! {
		if #[cfg(target_arch = "wasm32")] {
			matches!(
				js_runtime::environment(),
				js_runtime::JsEnvironment::Browser
					| js_runtime::JsEnvironment::ServiceWorker
			)
		} else {
			false
		}
	}
}

/// The package store `uri` names replicated into `replica` (else
/// [`default_replica`]), see [`BlobStoreProvider::compose`].
fn compose_package_store(
	uri: &StoreUri,
	replica: Option<&StoreUri>,
) -> Result<BlobStore> {
	let default = replica.is_none().then(|| default_replica(uri)).flatten();
	BlobStoreProvider::compose(uri, replica.or(default.as_ref()))
}

/// The entry document a self-rooted store serves: `entry` when the launch names
/// one, else the first [`ENTRY_NAMES`] match at the store's root, erroring with
/// guidance on none. Shared by [`resolve_entry`] and a driver that heads the
/// document between builds (the Worker's version check).
async fn self_rooted_entry_name(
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
	replica: Option<&StoreUri>,
) -> Result<ResolvedEntry> {
	let start = AbsPath::new(".")?;
	let mut dir = Some(start.clone());
	while let Some(current) = dir {
		let package_store = BlobStore::new(FsStore::new(current.clone()));
		if let Some(entry) = probe_entry_names(&package_store).await? {
			let package_store =
				resolve_package_store(package_uri, replica, current)?;
			return ResolvedEntry::source(package_store, FwdPath::new(entry)?)
				.xok();
		}
		dir = current.parent();
	}
	Err(NoEntryFound { start }.into())
}

/// Resolve an explicit entry path (the binary's `--entry`, a command's `<entry>`
/// positional): a path with an extension names the entry file itself, anything
/// else is a directory probed for the first [`ENTRY_NAMES`] match. Either way
/// the store roots at the entry's directory, the package's root; the
/// `--package` param picks the backend and `--replica` replicates it into a
/// local store.
pub async fn resolve_entry_path(
	package_uri: Option<&StoreUri>,
	replica: Option<&StoreUri>,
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
			resolve_package_store(package_uri, replica, dir)?,
			FwdPath::new(entry)?,
		)
		.xok()
	} else {
		// a directory: probe it for an entry document
		let package_store =
			resolve_package_store(package_uri, replica, path.clone())?;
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
/// and defaulting to a filesystem store there, replicated into the `--replica`
/// store (likewise pinned). Shared by the binary's entry resolution
/// (the launch config's `--package`) and the `check`/`serve`
/// commands (each command's own `--entry-package` param) so every entry load is
/// store-driven rather than filesystem-bound.
pub fn resolve_package_store(
	package_uri: Option<&StoreUri>,
	replica: Option<&StoreUri>,
	dir: AbsPath,
) -> Result<BlobStore> {
	let store = package_uri.cloned().unwrap_or_default().rooted_at(&dir);
	let replica = replica.map(|replica| replica.rooted_at(&dir));
	compose_package_store(&store, replica.as_ref())
}

/// How the package a resolved entry names is linked, every fetch through
/// `cache`:
///
/// - a source store the process owns (a directory, memory) compiles into the
///   PDS it keeps its compiled form in ([`compile_pds`]), through a
///   [`SourceCompile`] that compiles it again as a source changes. A form its
///   sources still compile to is opened as it is, beside any other process,
///   and one they do not is written once another's write has ended, or beside
///   a process serving the package compiled in memory ([`apart_pds`]), until
///   that one ends and this one takes the package over;
/// - a source store it only reads (a bucket, an http mount, a browser's replica
///   of one) holds the compiled form its publisher wrote beside the sources,
///   read without fetching a source ([`open_compiled`]), and compiles only
///   where it holds none ([`compile_pds`]); a replica, whose writes land in its
///   local half, compiles again there as a source changes, so a document a
///   browser's editor creates joins its package;
/// - a compiled package's record is read from its PDS.
#[derive(Debug)]
pub struct EntryLink {
	/// The compile following the package's sources, where this runtime
	/// compiles it, landed on the root before the first link so a launch
	/// whose sources do not compile yet builds once they do.
	#[cfg(feature = "compile")]
	pub compile: Option<SourceCompile>,
	/// What the first compile found, `None` where the package is read from a
	/// compiled form.
	#[cfg(feature = "compile")]
	prepared: Option<PreparedCompile>,
	/// The package read from a compiled form, `None` where it compiles first.
	linked: Option<LinkedPackage>,
}

impl EntryLink {
	/// How many compiles a load tries where an edit overtakes each, so a file
	/// that never stops changing is reported rather than waited on for ever.
	#[cfg(feature = "compile")]
	const COMPILES: usize = 5;
	/// How long an overtaken load waits for the process serving its package to
	/// compile the edit.
	#[cfg(feature = "compile")]
	const FOLLOW: Duration = Duration::from_millis(500);

	/// Decide how `resolved` links, reading a compiled form a read-only
	/// source store holds.
	///
	/// ## Errors
	/// Errors when a compiled form does not read or verify, or a source
	/// entry reaches a runtime with no compiler.
	pub async fn of(
		world: &AsyncWorld,
		resolved: &ResolvedEntry,
		cache: BlobCache,
	) -> Result<Self> {
		match &resolved.source {
			#[cfg(feature = "compile")]
			EntrySource::Source(entry) => {
				let store = &resolved.package_store;
				let linked = match matches!(store.id(), "fs" | "memory") {
					true => None,
					false => open_compiled(store, entry, cache.clone()).await?,
				};
				// a store the process writes, its own or a replica's local half,
				// compiles there as its sources change
				let compiles = linked.is_none()
					|| matches!(store.id(), "fs" | "memory" | "replica");
				let (compile, prepared) = match compiles {
					true => {
						let compile = async |pds: Pds, lock| {
							SourceCompile::new(
								world
									.with(|world: &mut World| {
										PackageCompiler::of_world(world, pds)
									})
									.await,
								store.clone(),
								entry.clone(),
								cache.clone(),
							)
							.with_lock(lock)
						};
						let (pds, lock) = compile_pds(store).await?;
						let shared = compile(pds, lock).await;
						// one read compiled has nothing to prepare
						let prepared = match linked {
							Some(_) => None,
							None => Some(shared.prepare().await),
						};
						match prepared {
							None => (Some(shared), None),
							Some(Ok(prepared)) => {
								(Some(shared), Some(prepared))
							}
							Some(Err(err)) => {
								let compile = match PdsHeld::of(&err) {
									Some(held) => shared.with_apart(
										apart_pds(store, entry, held.clone())
											.await?,
									),
									None => {
										compile(
											read_only_pds(store, err)?,
											None,
										)
										.await
									}
								};
								(
									Some(compile),
									Some(PreparedCompile::Due(None)),
								)
							}
						}
					}
					false => (None, None),
				};
				debug!(
					"`{entry}` links {} {}",
					match linked.is_some() {
						true => "from its compiled form",
						false => "by compiling",
					},
					match compile.is_some() {
						true => "and compiles as its sources change",
						false => "alone",
					}
				);
				Self {
					compile,
					prepared,
					linked,
				}
				.xok()
			}
			// no compiler: the compiled form its publisher wrote beside the
			// sources is the only way in, a service worker's
			#[cfg(not(feature = "compile"))]
			EntrySource::Source(entry) => {
				let _ = world;
				match open_compiled(&resolved.package_store, entry, cache)
					.await?
				{
					Some(linked) => Self {
						linked: Some(linked),
					}
					.xok(),
					None => bevybail!(
						"`{entry}` is a source document with no compiled form \
						 beside it, and this runtime has no compiler: load a \
						 package someone compiled, `--package=at://<did>/<name>`"
					),
				}
			}
			EntrySource::Records(store) => {
				let _ = world;
				// beside whatever else uses the directory it is kept in, and one
				// reader with the package store, so neither fetches what the
				// other has
				let store = store.clone().shared().await?;
				let loader = PackageLoader::of_store(&store)
					.with_cache(cache)
					.with_directory(PdsDirectory::network_or_offline());
				let package =
					loader.read(store.name(), store.variant()).await?;
				if let Some(pin) = &resolved.pin
					&& &package.record().cid != pin
				{
					bevybail!(
						"{} is {}, but this process is pinned to {pin} \
						 (`--package-cid`): refusing to run anything but the \
						 release its deploy published",
						package.record().uri,
						package.record().cid
					);
				}
				let linked = LinkedPackage::link(loader, package).await?;
				Self {
					#[cfg(feature = "compile")]
					compile: None,
					#[cfg(feature = "compile")]
					prepared: None,
					linked: Some(linked),
				}
				.xok()
			}
		}
	}

	/// The linked package, compiling first where it was not read compiled, and
	/// again where a source was edited beneath the compile.
	///
	/// ## Errors
	/// Errors when the package does not compile, or its record does not read.
	pub async fn link(self) -> Result<LinkedPackage> {
		match self.linked {
			Some(linked) => linked.xok(),
			#[cfg(feature = "compile")]
			None => match self.compile {
				Some(compile) => {
					let mut prepared = self.prepared;
					for attempt in 1..Self::COMPILES {
						let linked = match prepared.take() {
							Some(prepared) => {
								compile.link_prepared(prepared).await
							}
							None => compile.link().await,
						};
						if attempt > 1
							&& let Err(err) = &linked
							&& PdsHeld::of(err).is_some()
						{
							time_ext::sleep(Self::FOLLOW).await;
							continue;
						}
						let Some(path) = SourceMoved::of(&linked) else {
							return linked;
						};
						debug!(
							"`{path}` was edited as its package loaded, \
							 compiling again"
						);
					}
					compile.link().await
				}
				None => bevybail!("no compiled form and no compile to link"),
			},
			#[cfg(not(feature = "compile"))]
			None => bevybail!("no compiled form to link"),
		}
	}
}

/// The package record of `main` a source store's compiled form holds for the
/// entry at `entry`, `None` where it holds none: the form a runtime
/// publishing the store wrote at its own launch, so it is current with the
/// sources beside it.
///
/// ## Errors
/// Errors when the store does not answer, or its compiled form holds the
/// package but its record does not read or verify.
pub async fn open_compiled(
	store: &BlobStore,
	entry: &FwdPath,
	cache: BlobCache,
) -> Result<Option<LinkedPackage>> {
	let entry = FwdPath::new(entry.file_name().unwrap_or_default())?;
	let Some(name) = CompiledEntries::read(store, &entry).await? else {
		return Ok(None);
	};
	let space = PackageLoader::local_pds(store).package_space(name.as_str())?;
	let branch = PackageVariant::Branch(BranchName::MAIN);
	let loader = PackageLoader::new(space)
		.with_cache(cache)
		.with_directory(PdsDirectory::network_or_offline());
	let package = match loader.read(&name, &branch).await {
		Ok(package) => package,
		// it may have compiled into another PDS, ie an account's
		Err(err) if err.downcast_ref::<MissingPackage>().is_some() => {
			return Ok(None);
		}
		Err(err) => return Err(err),
	};
	LinkedPackage::link(loader, package).await?.xsome().xok()
}

/// Where a source directory's package compiles to, and this process's place
/// among those using it: the store's own `.beet/pds/` when the process owns
/// the store (a directory, memory, a local replica), else an emulated PDS in
/// memory, since a store this process only reads, ie a bucket, an http store
/// or a directory on a read-only root, is never written.
///
/// ## Errors
/// Errors when the store holds a `.beet/pds/` this process may not write.
#[cfg(feature = "compile")]
pub async fn compile_pds(store: &BlobStore) -> Result<(Pds, Option<PdsLock>)> {
	match PackageLoader::is_owned(store) {
		true => match PackageLoader::shared_pds(store).await {
			Err(refusal) => (read_only_pds(store, refusal)?, None).xok(),
			shared => shared,
		},
		false => (PackageLoader::local_pds(&BlobStore::temp()), None).xok(),
	}
}

/// The form in memory the package of `entry` compiles to where its sources
/// moved from the `.beet/pds/` of `store`, which the process `held` names
/// serves from. Nothing in it outlives this process, so whatever a page writes
/// there, an edit or a person's record, is refused until this process serves
/// the package from the `.beet/pds/` instead ([`ServedPackages`]).
///
/// ## Errors
/// Errors with `held` where the package holds edits saved from a page:
/// compiled past them, it would show the package without them.
#[cfg(feature = "compile")]
async fn apart_pds(
	store: &BlobStore,
	entry: &FwdPath,
	held: PdsHeld,
) -> Result<ApartCompile> {
	let entry = FwdPath::new(entry.file_name().unwrap_or_default())?;
	// a package that never compiled has no edits to lose
	if let Some(name) = CompiledEntries::read(store, &entry).await?
		&& !PackageLoader::local_pds(store)
			.package_space(name.as_str())?
			.list_records(&PatchRecord::COLLECTION)
			.await?
			.is_empty()
	{
		return Err(held.into());
	}
	warn!(
		"`{}` is open in another process{}, so this one compiled it for itself \
		 and takes no edit in its own pages until that one has ended and it \
		 has taken the package over",
		store.describe(),
		held.holder
	);
	PackageLoader::apart_pds(store, held).await
}

/// The PDS in memory a `store` this process may only read compiles to, where
/// `refusal` is what writing to it met.
///
/// ## Errors
/// Errors with any other `refusal`, and where the store already holds a
/// `.beet/pds/`: a user's edits are kept there, and compiling past them would
/// drop what they saved.
#[cfg(feature = "compile")]
fn read_only_pds(store: &BlobStore, refusal: BevyError) -> Result<Pds> {
	let refused = refusal
		.downcast_ref::<FsError>()
		.is_some_and(FsError::is_access_refused);
	let compiled = store.with_subfolder(PackageLoader::PDS_FOLDER);
	let holds_one = match compiled.base_dir() {
		Some(base) => fs_ext::exists(base.join(compiled.subfolder().as_str()))?,
		None => false,
	};
	if !refused || holds_one {
		return Err(refusal);
	}
	info!("compiling `{}` in memory: {refusal}", store.describe());
	PackageLoader::local_pds(&BlobStore::temp()).xok()
}

/// Load a resolved entry: link its package ([`EntryLink`]), load the secrets
/// its entry declares into the process environment, then build the entry
/// onto a fresh root carrying `extra`, the package store, its files
/// ([`PackageFiles`]) and the linked package, answering the root. A package
/// that moved is opened where it is now ([`ResolvedEntry::followed`]), its
/// user asked before what they keep for it goes too ([`MoveRequest`]).
///
/// The entry runs itself: its own `CallOnReady` verbs act on their `Ready`, so
/// a render-only command (`check`, the Worker) passes
/// [`Inert`] in `extra` to build the tree to render, not run. A driver
/// passes [`PackageStore`] in `extra` to claim the store as the process's
/// canonical one, and a `--watch` launch a [`WatchDir`]. The root carries no
/// table store: an entry keeping rows, ie a thread's records, declares one.
///
/// The root follows its package: a change to its sources compiles it again
/// where it compiles here ([`SourceCompile`], landed before the first
/// compile), and a change to its record reloads every instance of what changed
/// (`beet_scene`'s `PackageWatchPlugin`), the entry among them. A change made
/// while it loads is followed once it has ([`PackageLoading`]). A build that
/// fails leaves the root behind carrying `extra` and the store, so a fix
/// builds it.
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
	let resolved = resolved
		.clone()
		.followed(&PdsDirectory::network_or_offline())
		.await;
	let resolved = &resolved;
	let moves = resolved.moves.clone();
	let package_store = resolved.package_store.clone();
	// the repo a launch from records read, which its pages publish
	let repo = resolved
		.repo
		.clone()
		.map(|uri| PackageRepo::new(uri, resolved.pin.clone()))
		.transpose()?;
	// before the store is first read, so no change to it is missed
	let root = world
		.with(move |world: &mut World| {
			world
				.spawn((
					extra,
					package_store,
					PackageLoading,
					moves,
					OnSpawn::insert_option(repo),
				))
				.id()
		})
		.await;
	let loaded = load_onto(world, resolved, cache, root).await;
	world
		.with(move |world: &mut World| {
			if let Ok(mut root) = world.get_entity_mut(root) {
				root.remove::<PackageLoading>();
			}
		})
		.await;
	loaded?;
	root.xok()
}

/// Link the package of `resolved` and build its entry onto `root`, see
/// [`load_entry`]. A package that cannot be opened leaves no root behind.
async fn load_onto(
	world: &AsyncWorld,
	resolved: &ResolvedEntry,
	cache: BlobCache,
	root: Entity,
) -> Result {
	let link = match EntryLink::of(world, resolved, cache).await {
		Ok(link) => link,
		Err(err) => {
			world
				.with(move |world: &mut World| world.despawn(root))
				.await;
			return Err(err);
		}
	};
	#[cfg(feature = "compile")]
	{
		let compile = link.compile.clone();
		world
			.with(move |world: &mut World| {
				world
					.entity_mut(root)
					.insert(OnSpawn::insert_option(compile));
			})
			.await;
	}
	let linked = link.link().await?;
	let entry = linked.package().entry().clone();
	load_secrets(&linked, &resolved.package_store).await;
	let files =
		linked.mount(PackageFiles::of_entry(&resolved.package_store, &entry));
	world
		.with(move |world: &mut World| {
			world.entity_mut(root).insert(files);
		})
		.await;
	linked
		.build_entry(world, root)
		.await
		.map_err(|err| bevyhow!("failed to load entry `{entry}`: {err}"))?;
	// asked once the entry's own stores are declared, and waited on by nobody
	#[cfg(feature = "records")]
	world
		.with(move |world: &mut World| {
			world.entity_mut(root).run_async_local(
				async |root: AsyncEntity| PackageMoves::offer(&root).await,
			);
		})
		.await;
	OK
}

/// Open what this device keeps of its one user, before a package reads anything
/// of theirs: a browser's home, under every package it opens, and the account
/// they are signed in to. Answers whether to go on and load the package, see
/// [`UserSignIn::open`]. Nothing in a runtime that is no one person's.
///
/// ## Errors
/// Errors as [`HomeTableStore::device`] does.
pub async fn open_user(world: &AsyncWorld) -> Result<bool> {
	if let Some(home) = HomeTableStore::device()? {
		world
			.with(move |world: &mut World| {
				world.global_mut().insert(home);
			})
			.await;
	}
	cfg_if! {
		if #[cfg(feature = "atproto")] {
			UserSignIn::open(world).await.xok()
		} else {
			true.xok()
		}
	}
}

/// What a launch loads, the whole of what `beet` runs after resolving its
/// entry, so a test boots the exact launch path: the entry onto a root
/// claiming the package store ([`PackageStore`]), and where `watch` asks
/// (`--watch`) the entry's directory watched ([`WatchDir`]), so an edit
/// there, or to its compiled form, is the store's [`BlobEvent`] and the
/// package follows it. A package with no source directory to watch, a
/// record's or a bucket's, watches nothing. A watched launch is the dev loop,
/// so once its entry settles it logs the render diagnostics a reload would,
/// and is loud from its first load rather than its first edit. An unwatched one
/// from a source directory, in a runtime with every default feature, still
/// warns of a name nothing registers ([`UnregisteredReport`]).
///
/// ## Errors
/// Errors as [`load_entry`] does.
pub async fn load_launch(
	world: &AsyncWorld,
	resolved: &ResolvedEntry,
	cache: BlobCache,
	watch: bool,
) -> Result<Entity> {
	let watch_dir =
		watch.then(|| resolved.entry()).flatten().and_then(|entry| {
			WatchDir::for_entry(&resolved.package_store, entry.as_str())
		});
	// the watch reports it otherwise, and a deployed or a small runtime leaves
	// types out on purpose
	if !watch
		&& resolved.entry().is_some()
		&& resolved.package_store.id() == "fs"
	{
		world
			.with(|world: &mut World| {
				if let Some(registration) = CrateRegistration::primary(world)
					.filter(CrateRegistration::has_default_features)
				{
					world
						.insert_resource(UnregisteredReport::new(registration));
				}
			})
			.await;
	}
	let root = load_entry(
		world,
		resolved,
		cache,
		(PackageStore, OnSpawn::insert_option(watch_dir)),
	)
	.await?;
	if watch {
		world.with(crate::prelude::PageReloadTail::launched).await;
	}
	root.xok()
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
/// the documents its instances load land before the caller serves. The
/// world-owning driver path of a [`FetchWorld`]; an in-world caller settles
/// via [`TemplatePending::settle`] instead. Returns the entry root.
///
/// The build is held [`Inert`] and a [`RequestHost`]: this driver serves
/// each request itself, so the entry's declared servers must not start,
/// while what each request does is live.
pub async fn load_entry_owned(
	world: &mut World,
	resolved: ResolvedEntry,
) -> Result<Entity> {
	let cache = BlobCache::local();
	let resolved = resolved.kept_in_browser(&cache);
	let root = world
		.run_async_local_then(async move |world| {
			load_entry(
				&world,
				&resolved,
				cache,
				(Inert, RequestHost, PackageStore),
			)
			.await
		})
		.await?;
	TemplatePending::settle_owned(world).await;
	Ok(root)
}

/// Linking a hand-built tree in a test, and loading a package as a launch
/// does.
#[cfg(all(any(test, feature = "testing"), feature = "compile"))]
pub mod test_package {
	use super::*;
	#[allow(unused_imports)]
	use crate::prelude::*;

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

	/// `text` kept as an edit of the document at `path` in the package linked at
	/// `root`: the patches an edit made as text needs over its compiled scene,
	/// then the package reloaded, off its records and compiled again.
	pub async fn edit(world: &mut World, root: Entity, path: &str, text: &str) {
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let parsers = DocParsers::of(world);
		let body = parsers.body(&MediaBytes::new_bsx(text)).unwrap();
		let path = FwdPath::new(path).unwrap();
		world
			.run_async_local_then(async move |world| {
				linked.write_patches(&parsers, &path, &body).await?;
				LinkedPackage::reload(&world, root, false).await?;
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
	}

	/// The `main.bsx` entry of `store` compiled, loaded inert and settled,
	/// as a launch loads it, answering its root.
	pub async fn load(world: &mut World, store: &BlobStore) -> Entity {
		load_as(world, store, Inert).await
	}

	/// `files` written to the store `source` names, compiled by one runtime
	/// as its launch compiles it, released and published into its own
	/// `.beet/pds/` as its account's home, answering the store.
	pub async fn published(
		source: &StoreUri,
		name: &str,
		files: &[(&str, &str)],
	) -> BlobStore {
		let store = BlobStore::from_uri(source).unwrap();
		publish(&store, name, files).await;
		store
	}

	/// `files` written to `store`, compiled, released and published as
	/// [`published`] does, a store already published taking a newer release.
	pub async fn publish(
		store: &BlobStore,
		name: &str,
		files: &[(&str, &str)],
	) {
		for (path, text) in files {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		load(&mut (AsyncPlugin, RouterPlugin).into_world(), store).await;
		let pds = PackageLoader::local_pds(store);
		let package = pds
			.package_space(name)
			.unwrap()
			.get_record(
				&PackageRecord::COLLECTION,
				&PackageVariant::Branch(BranchName::MAIN)
					.rkey(&PackageName::parse(name).unwrap()),
			)
			.await
			.unwrap()
			.unwrap();
		let releaser = PackageReleaser::new(default(), pds);
		let release = releaser.release(&package.strong_ref()).await.unwrap();
		releaser.publish(&release.record, true).await.unwrap();
	}

	/// [`load`] a store of `files` as the runtime's own package, the one
	/// reaching its package tables.
	pub async fn load_own_files(
		world: &mut World,
		files: &[(&str, &str)],
	) -> Entity {
		load_own_files_as(world, files, (Inert, PackageStore)).await
	}

	/// [`load_own_files`] with `root` landing on the entry's root.
	pub async fn load_own_files_as(
		world: &mut World,
		files: &[(&str, &str)],
		root: impl 'static + Send + Bundle,
	) -> Entity {
		let store = store(files).await;
		load_as(world, &store, root).await
	}

	/// [`load`] with `root` landing on the entry's root.
	async fn load_as(
		world: &mut World,
		store: &BlobStore,
		root: impl 'static + Send + Bundle,
	) -> Entity {
		let resolved =
			ResolvedEntry::source(store.clone(), fwd_path!("main.bsx"));
		load_resolved(world, resolved, root).await
	}

	/// `resolved` loaded and settled, `root` landing on its root.
	pub async fn load_resolved(
		world: &mut World,
		resolved: ResolvedEntry,
		root: impl 'static + Send + Bundle,
	) -> Entity {
		let root = world
			.run_async_local_then(async move |world| {
				load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					root,
				)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(world).await;
		root
	}

	/// The `main.bsx` entry of `store` compiled again into its compiled
	/// form, as a publisher compiles a store a runtime only reads.
	#[cfg(feature = "markdown")]
	pub async fn recompile(world: &mut World, store: &BlobStore) {
		PackageCompiler::new(
			DocParsers::of(world).clone(),
			PackageLoader::local_pds(store),
		)
		.compile(store, &fwd_path!("main.bsx"))
		.await
		.unwrap();
	}

	/// Why a store of `files` does not [`load`].
	pub async fn load_failure(
		world: &mut World,
		files: &[(&str, &str)],
	) -> String {
		let resolved =
			ResolvedEntry::source(store(files).await, fwd_path!("main.bsx"));
		world
			.run_async_local_then(async move |world| {
				load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					Inert,
				)
				.await
			})
			.await
			.unwrap_err()
			.to_string()
	}

	/// [`load`] a store of `files`.
	pub async fn load_files(
		world: &mut World,
		files: &[(&str, &str)],
	) -> Entity {
		let store = store(files).await;
		load(world, &store).await
	}

	/// The documents of `store` compiled and linked as one package, with the
	/// compile that follows them: insert both beside the store on the root of
	/// a tree a test builds by hand, which then reloads as a launch's does
	/// ([`LinkedPackage::reload`]).
	#[cfg(feature = "site_images")]
	pub async fn compile(
		world: &mut World,
		store: &BlobStore,
	) -> (SourceCompile, LinkedPackage) {
		let linked = link(world, store).await;
		let compile = SourceCompile::new(
			PackageCompiler::new(
				DocParsers::of(world).clone(),
				PackageLoader::local_pds(store),
			),
			store.clone(),
			fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		);
		(compile, linked)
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

	/// Load `resolved` into `world` inert, through a cache of its own.
	#[cfg(feature = "compile")]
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
	#[cfg(feature = "compile")]
	async fn build_source(world: &mut World, source: &str) -> Result<Entity> {
		let store = test_package::store(&[("main.bsx", source)]).await;
		load(world, ResolvedEntry::source(store, fwd_path!("main.bsx"))).await
	}

	/// REGRESSION: two routes neither of which answers before the other left
	/// every command of the entry waiting, the error lost. They fail the load,
	/// which names both routes and where each is written.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn clashing_routes_fail_the_load() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		test_package::load_failure(&mut world, &[
			("board.md", "one"),
			("board.html", "<p>two</p>"),
			(
				"main.bsx",
				"<Router>\n\t<RoutesFolder src=\".\"/>\n</Router>",
			),
		])
		.await
		.xpect_contains("both answer `/board`")
		.xpect_contains(
			"the page `board.md` of `<RoutesFolder>` at main.bsx:2:2",
		)
		.xpect_contains("the page `board.html`");
		test_package::load_failure(&mut world, &[(
			"main.bsx",
			"<Router>\n\t<Route path=\"files\" {ServeBlobs}/>\n\t<Route path=\"files/:name\" {Status}/>\n</Router>",
		)])
		.await
		.xpect_contains("`/files/*store-path?`, `<Route>` at main.bsx:2:2")
		.xpect_contains("`/files/:name`, `<Route>` at main.bsx:3:2");
	}

	/// An edit that makes two routes clash is warned of, the route that stood
	/// still served beside everything the edit brought.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_clash_after_an_edit_serves_on() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		RaisedErrors::record(&mut world);
		let store = test_package::store(&[
			("board.md", "the first board"),
			("main.bsx", r#"<Router><RoutesFolder src="."/></Router>"#),
		])
		.await;
		let root = test_package::load(&mut world, &store).await;
		for (path, text) in [
			("board.html", "<p>the second board</p>"),
			("about.md", "all about it"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
		RaisedErrors::take_one().xpect_contains("both answer `/board`");
		for (path, text) in
			[("board", "the first board"), ("about", "all about it")]
		{
			world
				.entity_mut(root)
				.exchange(Request::get(path))
				.await
				.unwrap_str()
				.await
				.xpect_contains(text);
		}
	}

	/// A folder's pages and files are served at one path, the page answering
	/// where both could.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_folder_serves_its_pages_beside_its_files() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = test_package::load_files(&mut world, &[
			("designs/board.md", "the board"),
			("designs/board.txt", "a sketch"),
			("designs/board/plan.txt", "a plan"),
			(
				"main.bsx",
				r#"<Router>
	<RoutesFolder src="."/>
	<Route path="designs" {ServeBlobs} {FolderPath("designs")}/>
</Router>"#,
			),
		])
		.await;
		for (path, text) in [
			("designs/board", "the board"),
			("designs/board.txt", "a sketch"),
			("designs/board/plan.txt", "a plan"),
		] {
			world
				.entity_mut(root)
				.exchange(Request::get(path))
				.await
				.unwrap_str()
				.await
				.xpect_contains(text);
		}
	}

	/// A package in a directory this process may only read, ie an image's
	/// read-only root, compiles in memory and leaves the directory as it was.
	/// A process running as root writes there whatever its mode, so it may
	/// keep the compiled form beside the sources.
	#[cfg(all(feature = "compile", unix, not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn builds_an_entry_from_a_read_only_directory() {
		use std::os::unix::fs::PermissionsExt;
		let dir = TempDir::new().unwrap();
		fs_ext::write(dir.join("main.bsx"), "<Router/>").unwrap();
		let set_mode = |mode: u32| {
			std::fs::set_permissions(
				dir.as_str(),
				std::fs::Permissions::from_mode(mode),
			)
			.unwrap();
		};
		set_mode(0o555);
		let writable = fs_ext::write(dir.join("probe"), "").is_ok();

		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let root = load(
			&mut world,
			ResolvedEntry::source(store, fwd_path!("main.bsx")),
		)
		.await;
		set_mode(0o755);

		world
			.entity(root.unwrap())
			.contains::<LinkedPackage>()
			.xpect_true();
		fs_ext::exists(dir.join(".beet"))
			.unwrap()
			.xpect_eq(writable);
	}

	/// Only a directory this process may not write, holding nothing compiled
	/// before, compiles in memory.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	fn compiles_past_no_saved_edits() {
		use std::io::ErrorKind;
		let dir = TempDir::new().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let compiles_in_memory = |kind: ErrorKind| {
			read_only_pds(&store, FsError::io(dir.path(), kind.into()).into())
				.is_ok()
		};
		compiles_in_memory(ErrorKind::ReadOnlyFilesystem).xpect_true();
		compiles_in_memory(ErrorKind::PermissionDenied).xpect_true();
		compiles_in_memory(ErrorKind::StorageFull).xpect_false();
		read_only_pds(&store, bevyhow!("another process writes there"))
			.is_ok()
			.xpect_false();

		fs_ext::create_dir_all(dir.join(".beet/pds")).unwrap();
		compiles_in_memory(ErrorKind::ReadOnlyFilesystem).xpect_false();
		compiles_in_memory(ErrorKind::PermissionDenied).xpect_false();
	}

	/// A directory holding `main.bsx`, and another process's hold on one of
	/// the lock files of its compiled form.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	struct SharedPackage {
		dir: TempDir,
	}

	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	impl SharedPackage {
		fn new() -> Self {
			let this = Self {
				dir: TempDir::new().unwrap(),
			};
			this.author("first");
			this
		}

		/// Writes the entry, its one route named `route`.
		fn author(&self, route: &str) {
			fs_ext::write(
				self.dir.join("main.bsx"),
				format!(
					r#"<Router><Route path="{route}" {{Status}}/></Router>"#
				),
			)
			.unwrap();
		}

		fn store(&self) -> BlobStore {
			BlobStore::new(FsStore::new(self.dir.path().clone()))
		}

		/// Another process's hold on the package's `file`, `pds.lock` as it
		/// writes it and `pds.serving` as it serves it.
		fn held(&self, file: &str) -> std::fs::File {
			held_elsewhere(self.dir.join(".beet").join(file))
		}

		/// A launch of the entry: its world and its root.
		async fn launch(&self) -> Result<(World, Entity)> {
			self.launch_over(self.store()).await
		}

		/// [`launch`](Self::launch) reading and writing through `store`.
		async fn launch_over(
			&self,
			store: BlobStore,
		) -> Result<(World, Entity)> {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = load(
				&mut world,
				ResolvedEntry::source(store, fwd_path!("main.bsx")),
			)
			.await?;
			(world, root).xok()
		}
	}

	/// The PDS the package at `root` was linked from, and whether it has a
	/// route at `path`.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	fn linked_from(world: &World, root: Entity, path: &str) -> (String, bool) {
		(
			world
				.get::<LinkedPackage>(root)
				.unwrap()
				.loader()
				.pds()
				.describe(),
			world
				.get::<RouteTree>(root)
				.unwrap()
				.find(&[path])
				.is_some(),
		)
	}

	/// An entry its sources still compile to opens beside whatever holds it,
	/// from the form it keeps, and holds nothing itself.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn an_unchanged_entry_opens_beside_any_other() {
		let package = SharedPackage::new();
		drop(package.launch().await.unwrap());
		for file in ["pds.lock", "pds.serving"] {
			let held = package.held(file);
			let (world, root) = package.launch().await.unwrap();
			let (pds, has_route) = linked_from(&world, root, "first");
			pds.xpect_contains(package.dir.as_str());
			has_route.xpect_true();
			held.unlock().unwrap();
			// the launch lives, and another process may still write
			held.try_lock().unwrap();
		}
	}

	/// An entry whose sources moved waits for another process's compile, then
	/// writes its own.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_changed_entry_waits_for_a_compile() {
		use std::sync::Arc;
		use std::sync::atomic::AtomicBool;
		use std::sync::atomic::Ordering;
		let package = SharedPackage::new();
		drop(package.launch().await.unwrap());
		package.author("second");
		let held = package.held("pds.lock");
		let released = Arc::new(AtomicBool::new(false));
		let compiling = std::thread::spawn({
			let released = released.clone();
			move || {
				std::thread::sleep(Duration::from_millis(300));
				released.store(true, Ordering::SeqCst);
				held.unlock().unwrap();
			}
		});
		let (world, root) = package.launch().await.unwrap();
		released.load(Ordering::SeqCst).xpect_true();
		compiling.join().unwrap();
		let (pds, has_route) = linked_from(&world, root, "second");
		pds.xpect_contains(package.dir.as_str());
		has_route.xpect_true();
	}

	/// What a launch opened stays whole while another process compiles the
	/// package again and prunes what that replaced: every blob its form names
	/// is still there, until no process reads.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_reader_keeps_the_form_it_opened() {
		let package = SharedPackage::new();
		drop(package.launch().await.unwrap());
		let name =
			CompiledEntries::read(&package.store(), &fwd_path!("main.bsx"))
				.await
				.unwrap()
				.unwrap();
		let space = PackageLoader::local_pds(&package.store())
			.package_space(name.as_str())
			.unwrap();
		// launches the entry named `route`, then prunes every version before it
		let replace = async |route: &str| {
			package.author(route);
			let (world, _root) = package.launch().await.unwrap();
			let (pds, _lock) =
				PackageLoader::shared_pds(&package.store()).await.unwrap();
			let pruned = PackageReleaser::new(DocParsers::of(&world), pds)
				.prune(&name, 0)
				.await
				.unwrap();
			(
				pruned.folders.len(),
				space.list_blobs().await.unwrap(),
				space.list_refs().await.unwrap(),
			)
		};
		let opened = space.list_blobs().await.unwrap();
		// every record but the branch's own, which each compile rewrites
		let records = async || {
			let mut records = Vec::new();
			for collection in
				[&FolderRecord::COLLECTION, &SceneRecord::COLLECTION]
			{
				records.extend(space.list_records(collection).await.unwrap());
			}
			records
				.iter()
				.map(RecordEntry::strong_ref)
				.collect::<Vec<_>>()
		};
		let named = records().await;
		named.is_empty().xpect_false();
		// another process that opened the first form
		let reader =
			std::fs::File::open(package.dir.join(".beet/pds.readers")).unwrap();
		reader.try_lock_shared().unwrap();
		let (folders, kept, refs) = replace("second").await;
		folders.xpect_eq(0);
		opened.iter().all(|blob| kept.contains(blob)).xpect_true();
		named
			.iter()
			.all(|record| refs.contains(record))
			.xpect_true();

		reader.unlock().unwrap();
		let (folders, left, _) = replace("third").await;
		folders.xpect_greater_than(0);
		opened.iter().all(|blob| left.contains(blob)).xpect_false();
	}

	/// Let `world` run until this process claims its package, as it `claims`,
	/// or has let it go. A parked server never settles, so nothing here waits
	/// for the world to.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	async fn until_claimed(world: &mut World, claims: bool) {
		world
			.run_async_local_then(async move |world| {
				poll_ext::poll_async(async || {
					let is_empty = world
						.with(|world: &mut World| {
							world.resource::<ServedPackages>().is_empty()
						})
						.await;
					Ok(match is_empty != claims {
						true => ControlFlow::Break(()),
						false => ControlFlow::Continue(()),
					})
				})
				.await
			})
			.await
			.unwrap();
	}

	/// Let `world` run for `duration`.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	async fn run_for(world: &mut World, duration: Duration) {
		world
			.run_async_local_then(async move |_| {
				time_ext::sleep(duration).await
			})
			.await;
	}

	/// A process showing pages claims its package until it stops, so another is
	/// refused as a second writer, while a listener for something else claims
	/// none.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_served_package_refuses_a_second_writer() {
		let package = SharedPackage::new();
		let (mut world, _root) = package.launch().await.unwrap();
		let path = package.dir.join(".beet/pds.serving");

		test_server::serve(&mut world, "proxy").await;
		run_for(&mut world, Duration::from_millis(200)).await;
		fs_ext::exists(&path).unwrap().xpect_false();

		let server = test_server::serve_pages(&mut world, "http").await;
		until_claimed(&mut world, true).await;
		let other = std::fs::File::open(&path).unwrap();
		other.try_lock().is_err().xpect_true();
		world.entity_mut(server).despawn();
		until_claimed(&mut world, false).await;
		other.try_lock().unwrap();
	}

	/// A process starting to serve a package another serves takes no edit
	/// until that one ends, then claims it, still saying of an edit refused
	/// meanwhile that it was not kept.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_second_server_takes_over() {
		let package = SharedPackage::new();
		let (mut world, root) = package.launch().await.unwrap();
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let main = DocPath::from(fwd_path!("main.bsx"));
		let prefab = linked.held(&mut world, &main).unwrap().unwrap();
		let host = world.spawn(ChildOf(root)).id();
		SceneDocument::open(&mut world, host, &prefab).unwrap();
		let (_, lock) =
			PackageLoader::shared_pds(&package.store()).await.unwrap();
		let lock = lock.unwrap();
		let first = package.held("pds.serving");
		test_server::serve_pages(&mut world, "http").await;
		run_for(&mut world, Duration::from_millis(200)).await;
		world.resource::<ServedPackages>().is_empty().xpect_true();
		let err = lock.write().await.unwrap_err();
		let refusal = PdsHeld::of(&err).unwrap().clone();
		SceneDocument::refuse(&mut world, host, refusal).unwrap();
		let refusal = |world: &World| {
			world
				.get::<SceneDocument>(host)
				.unwrap()
				.refusal()
				.unwrap()
				.to_string()
		};
		refusal(&world).xpect_contains("(pid 7) serves this package");

		first.unlock().unwrap();
		until_claimed(&mut world, true).await;
		refusal(&world).xpect_contains("has ended since, so make it again");
		lock.write().await.xpect_ok();
	}

	/// A watched launch beside the process serving its package checks every
	/// page though its sources change meanwhile, which it leaves to that
	/// process, and once that one ends takes over and shows the change.
	#[cfg(all(
		feature = "compile",
		feature = "markdown",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn a_launch_check_ends_beside_another_server() {
		const PAGES: usize = 10;
		const EDITED: &str = "routes/page-7.md";
		let package = SharedPackage::new();
		let write = |path: &str, text: &str| {
			fs_ext::write(package.dir.join(path), text).unwrap();
		};
		write(
			"main.bsx",
			r#"<Router><RoutesFolder src="routes"/></Router>"#,
		);
		for idx in 0..PAGES {
			write(&format!("routes/page-{idx}.md"), &format!("page {idx}"));
		}
		drop(package.launch().await.unwrap());
		let first = package.held("pds.serving");

		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		// whether the edit was noted, and what each finished pass checked
		let noted = Store::<Option<bool>>::default();
		let passes = Store::<Vec<Vec<FwdPath>>>::default();
		let (edit_noted, source) = (noted.clone(), package.store());
		let edited = package.dir.join(EDITED);
		world.add_observer(
			move |_: On<Add<PageRoot>>, mut commands: Commands| {
				// the first page the check builds brings the edit
				if edit_noted.get().is_some() {
					return;
				}
				edit_noted.set(Some(false));
				fs_ext::write(&edited, "edited").unwrap();
				let (edit_noted, source) = (edit_noted.clone(), source.clone());
				commands.queue(move |world: &mut World| {
					world.trigger(BlobEvent::new(
						source,
						FwdPath::new(EDITED).unwrap(),
						BlobEventKind::Changed,
					));
					world.flush();
					edit_noted
						.set(Some(!PackageWatchPlugin::is_settled(world)));
				});
			},
		);
		let collected = passes.clone();
		world.add_observer(move |ev: On<RoutesChecked>| {
			collected.push(ev.event().0.checked.clone());
		});
		// a parked server never settles, so each step waits for its own pass
		let until_passes = async |world: &mut World, count: usize| {
			let passes = passes.clone();
			world
				.run_async_local_then(async move |_| {
					poll_ext::poll(|| {
						Ok(match passes.get().len() >= count {
							true => ControlFlow::Break(()),
							false => ControlFlow::Continue(()),
						})
					})
					.await
				})
				.await
				.unwrap();
		};

		// serving from the start, so it waits as the check runs
		test_server::serve_pages(&mut world, "http").await;
		let resolved =
			ResolvedEntry::source(package.store(), fwd_path!("main.bsx"));
		world
			.run_async_local_then(async move |world| {
				load_launch(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					true,
				)
				.await
			})
			.await
			.unwrap();
		until_passes(&mut world, 1).await;
		noted.get().xpect_eq(Some(true));
		passes.get()[0].len().xpect_eq(PAGES);
		world.resource::<ServedPackages>().is_empty().xpect_true();

		first.unlock().unwrap();
		until_claimed(&mut world, true).await;
		until_passes(&mut world, 2).await;
		passes.get()[1].clone().xpect_eq(vec![fwd_path!("page-7")]);
	}

	/// A package renamed beside the process serving it is followed once that
	/// process has compiled it, though it is another record than the one linked.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_rename_is_followed_beside_another_server() {
		let package = SharedPackage::new();
		let (mut world, _root) = package.launch().await.unwrap();
		let first = package.held("pds.serving");
		test_server::serve_pages(&mut world, "http").await;
		let name = |world: &mut World| {
			world
				.query_filtered::<&LinkedPackage, With<SourceCompile>>()
				.single(world)
				.unwrap()
				.package()
				.package()
				.name
				.to_string()
		};
		let settle = async |world: &mut World| {
			world
				.run_async_local_then(async move |world| {
					PackageWatchPlugin::settle(&world).await
				})
				.await;
		};
		let former = name(&mut world);

		fs_ext::write(
			package.dir.join("main.bsx"),
			r#"<Package name="todos"/><Router><Route path="first" {Status}/></Router>"#,
		)
		.unwrap();
		world.trigger(BlobEvent::new(
			package.store(),
			fwd_path!("main.bsx"),
			BlobEventKind::Changed,
		));
		world.flush();
		PackageWatchPlugin::is_settled(&mut world).xpect_false();
		settle(&mut world).await;
		name(&mut world).xpect_eq(former);

		// the serving process compiles it, its hold let go for the write alone
		first.unlock().unwrap();
		drop(package.launch().await.unwrap());
		let _first = package.held("pds.serving");
		let root = world
			.query_filtered::<Entity, With<SourceCompile>>()
			.single(&world)
			.unwrap();
		PackageWatchPlugin::changed_above(&mut world, root);
		settle(&mut world).await;
		world.resource::<ServedPackages>().is_empty().xpect_true();
		name(&mut world).xpect_eq("todos".to_string());
	}

	/// What another process saves is shown by one that linked the package
	/// before it, as that one claims the package and while it only follows.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 10_000)]
	async fn what_another_process_saves_is_followed() {
		for serves_beside in [false, true] {
			let package = SharedPackage::new();
			let entry = "<Router><i>one</i></Router>";
			fs_ext::write(package.dir.join("main.bsx"), entry).unwrap();
			let (mut world, root) = package.launch().await.unwrap();
			let path = fwd_path!("main.bsx");
			let name = CompiledEntries::read(&package.store(), &path)
				.await
				.unwrap()
				.unwrap();
			// the other process's own handle on the folder, saving as its edit
			// does
			let other = LinkedPackage::open(
				PackageLoader::new(
					PackageLoader::local_pds(&package.store())
						.package_space(name.as_str())
						.unwrap(),
				),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap();
			let parsers = DocParsers::of(&world);
			let edited = parsers
				.body(&MediaBytes::new_bsx(entry.replace("one", "saved")))
				.unwrap();
			let save = async |world: &mut World| {
				let (other, parsers, path, edited) = (
					other.clone(),
					parsers.clone(),
					path.clone(),
					edited.clone(),
				);
				world
					.run_async_local_then(async move |_| {
						other.write_patches(&parsers, &path, &edited).await
					})
					.await
					.unwrap();
			};
			let server = match serves_beside {
				true => {
					let server = package.held("pds.serving");
					test_server::serve_pages(&mut world, "http").await;
					run_for(&mut world, Duration::from_millis(200)).await;
					save(&mut world).await;
					Some(server)
				}
				false => {
					save(&mut world).await;
					test_server::serve_pages(&mut world, "http").await;
					until_claimed(&mut world, true).await;
					None
				}
			};
			// read again each second, so shown as soon as it is next read
			let path = DocPath::from(path);
			world
				.run_async_local_then(async move |world| {
					poll_ext::poll_async(async || {
						let path = path.clone();
						let shown = world
							.with(move |world: &mut World| {
								let root = world
									.query_filtered::<Entity, With<SourceCompile>>(
									)
									.single(world)
									.unwrap_or(root);
								let linked = world
									.get::<LinkedPackage>(root)
									.unwrap()
									.clone();
								let shown =
									linked.held(world, &path).unwrap().unwrap();
								format!(
									"{:?}",
									shown.body().to_value().unwrap()
								)
							})
							.await;
						Ok(match shown.contains("saved") {
							true => ControlFlow::Break(()),
							false => ControlFlow::Continue(()),
						})
					})
					.await
				})
				.await
				.unwrap();
			world
				.resource::<ServedPackages>()
				.is_empty()
				.xpect_eq(server.is_some());
		}
	}

	/// An edit made as a process takes over, from a page it has yet to reload,
	/// is laid over what the first process saved.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn an_edit_at_a_takeover_keeps_the_first_servers() {
		let package = SharedPackage::new();
		fs_ext::write(
			package.dir.join("main.bsx"),
			"<Router><i>one</i><b>two</b></Router>",
		)
		.unwrap();
		let (mut world, root) = package.launch().await.unwrap();
		let path = fwd_path!("main.bsx");
		let document = DocPath::from(path.clone());
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let prefab = linked.held(&mut world, &document).unwrap().unwrap();
		let host = world.spawn(ChildOf(root)).id();
		SceneDocument::open(&mut world, host, &prefab).unwrap();
		let base = world.get::<SceneDocument>(host).unwrap().cid().clone();
		let retype = |scene: &mut Value, from: &str, to: &str| {
			let value = DefId::of::<Value>();
			let entities = SceneEntities::of(scene).unwrap();
			let key = entities
				.keys()
				.unwrap()
				.into_iter()
				.find(|key| {
					entities.component(key.clone(), &value)
						== Some(&Value::from(from))
				})
				.unwrap();
			SceneEntities::of_mut(scene)
				.unwrap()
				.insert_component(key, &value, to)
				.unwrap();
		};

		// the first server's page saves an edit this process has not read
		let mut saved = world.get::<Record>(host).unwrap().value.clone();
		retype(&mut saved, "one", "first");
		let saved = SceneBody::from_value(saved).unwrap();
		let parsers = DocParsers::of(&world);
		let written = path.clone();
		world
			.run_async_local_then(async move |_| {
				linked.write_patches(&parsers, &written, &saved).await
			})
			.await
			.unwrap();
		// what it saved waits to be shown, so the page is edited before it
		world.entity_mut(root).insert(PackageLoading);
		let first = package.held("pds.serving");
		test_server::serve_pages(&mut world, "http").await;
		run_for(&mut world, Duration::from_millis(200)).await;
		world.resource::<ServedPackages>().is_empty().xpect_true();

		first.unlock().unwrap();
		until_claimed(&mut world, true).await;
		let scene = world.get::<SceneDocument>(host).unwrap();
		scene.cid().xpect_eq(base.clone());
		retype(
			&mut world.get_mut::<Record>(host).unwrap().value,
			"two",
			"second",
		);
		RecordSync::settle(&mut world);
		world
			.run_async_local_then(async move |world| {
				poll_ext::poll_async(async || {
					let written = world
						.with(move |world: &mut World| {
							let scene =
								world.get::<SceneDocument>(host).unwrap();
							(scene.is_written(), scene.cid().clone())
						})
						.await;
					Ok(match written.0 && written.1 != base {
						true => ControlFlow::Break(()),
						false => ControlFlow::Continue(()),
					})
				})
				.await
			})
			.await
			.unwrap();

		let (mut reader, root) = package.launch().await.unwrap();
		let linked = reader.get::<LinkedPackage>(root).unwrap().clone();
		let shown = linked.held(&mut reader, &document).unwrap().unwrap();
		let shown = format!("{:?}", shown.body().to_value().unwrap());
		shown.xpect_contains("first").xpect_contains("second");
	}

	/// What somebody is still typing as a process takes over, held by its field
	/// until they leave it, is saved over what the sources became meanwhile,
	/// and holds up neither the takeover nor its reload.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn an_edit_held_at_a_takeover_is_saved() {
		use beet_ui::prelude::*;
		let package = SharedPackage::new();
		let author = |entry: &str| {
			fs_ext::write(package.dir.join("main.bsx"), entry).unwrap()
		};
		author("<Router><i>one</i><b>two</b></Router>");
		let mut world = (AsyncPlugin, RouterPlugin, FormPlugin).into_world();
		let root = load(
			&mut world,
			ResolvedEntry::source(package.store(), fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		let document = DocPath::from(fwd_path!("main.bsx"));
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let prefab = linked.held(&mut world, &document).unwrap().unwrap();
		let host = world.spawn(ChildOf(root)).id();
		SceneDocument::open(&mut world, host, &prefab).unwrap();
		let value = DefId::of::<Value>();
		let mut path = {
			let scene = &world.get::<Record>(host).unwrap().value;
			let entities = SceneEntities::of(scene).unwrap();
			let key = entities
				.keys()
				.unwrap()
				.into_iter()
				.find(|key| {
					entities.component(key.clone(), &value)
						== Some(&Value::from("two"))
				})
				.unwrap();
			SceneEntities::entity_path(key)
		};
		path.push(FieldSegment::key(value.as_str()));
		let field = world
			.spawn((
				ChildOf(host),
				Value::default(),
				FieldRef::new(path),
				WritePolicy::Blur,
			))
			.id();
		RecordSync::settle(&mut world);
		world
			.get::<Value>(field)
			.unwrap()
			.xpect_eq(Value::str("two"));

		// the sources move while another process serves them
		let first = package.held("pds.serving");
		test_server::serve_pages(&mut world, "http").await;
		run_for(&mut world, Duration::from_millis(200)).await;
		world.resource::<ServedPackages>().is_empty().xpect_true();
		author("<Router><i>one</i><b>two</b><u>three</u></Router>");
		world.entity_mut(field).insert(Focus);
		*world.get_mut::<Value>(field).unwrap() = Value::str("second");
		run_for(&mut world, Duration::from_millis(200)).await;
		world.entity(field).contains::<WriteHeld>().xpect_true();
		world
			.get::<SceneDocument>(host)
			.unwrap()
			.cid()
			.xpect_eq(prefab.cid().clone());

		first.unlock().unwrap();
		until_claimed(&mut world, true).await;
		world
			.run_async_local_then(async move |world| {
				PackageWatchPlugin::settle(&world).await
			})
			.await;

		let (mut reader, root) = package.launch().await.unwrap();
		let linked = reader.get::<LinkedPackage>(root).unwrap().clone();
		let shown = linked.held(&mut reader, &document).unwrap().unwrap();
		format!("{:?}", shown.body().to_value().unwrap())
			.xpect_contains("second")
			.xpect_contains("three");
	}

	/// A launch of a package another process serves, whose sources moved since
	/// it compiled, so it runs on a form of its own: its world, its root and the
	/// other's hold.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	async fn launched_apart(
		package: &SharedPackage,
	) -> (World, Entity, std::fs::File) {
		launched_apart_with(package, package.store(), "<b>two</b>").await
	}

	/// [`launched_apart`] through `store`, `body` beside what its sources
	/// changed.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	async fn launched_apart_with(
		package: &SharedPackage,
		store: BlobStore,
		body: &str,
	) -> (World, Entity, std::fs::File) {
		let author = |text: &str| {
			fs_ext::write(
				package.dir.join("main.bsx"),
				format!(
					"<Router><PackageSpaceStore/><i>{text}</i>{body}</Router>"
				),
			)
			.unwrap();
		};
		author("one");
		drop(package.launch().await.unwrap());
		author("moved");
		let server = package.held("pds.serving");
		let (world, root) = package.launch_over(store).await.unwrap();
		(world, root, server)
	}

	/// A process running on a form of its own, beside the one serving its
	/// package, refuses an edit and says so, and goes on refusing once the
	/// other has ended where it serves nothing, so takes nothing over.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_form_of_its_own_keeps_no_edit_unsaid() {
		let package = SharedPackage::new();
		let (mut world, root, server) = launched_apart(&package).await;
		let document = DocPath::from(fwd_path!("main.bsx"));
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let prefab = linked.held(&mut world, &document).unwrap().unwrap();
		format!("{:?}", prefab.body().to_value().unwrap())
			.xpect_contains("moved");
		let host = world.spawn(ChildOf(root)).id();
		SceneDocument::open(&mut world, host, &prefab).unwrap();
		for has_ended in [false, true] {
			if has_ended {
				server.unlock().unwrap();
			}
			let value = DefId::of::<Value>();
			let mut document = world.get_mut::<Record>(host).unwrap();
			let entities = SceneEntities::of(&document.value).unwrap();
			let key = entities
				.keys()
				.unwrap()
				.into_iter()
				.find(|key| {
					entities.component(key.clone(), &value)
						== Some(&Value::from("two"))
				})
				.unwrap();
			SceneEntities::of_mut(&mut document.value)
				.unwrap()
				.insert_component(key, &value, "typed")
				.unwrap();
			RecordSync::settle(&mut world);
			run_for(&mut world, Duration::from_millis(200)).await;
			world
				.get::<SceneDocument>(host)
				.unwrap()
				.refusal()
				.unwrap()
				.to_string()
				.xpect_contains("started beside another (pid 7)")
				.xpect_contains("keeps no edit");
			format!("{:?}", world.get::<Record>(host).unwrap().value)
				.xnot()
				.xpect_contains("typed");
		}
	}

	/// What a person saves in a process running on a form of its own is refused
	/// as an edit is, where the package keeps its people's records itself.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_form_of_its_own_keeps_no_record_unsaid() {
		const NOTE: &str = "org.example.note";
		let package = SharedPackage::new();
		let (mut world, _root, server) = launched_apart(&package).await;
		let records = world
			.query::<&TableStore>()
			.iter(&world)
			.find(|store| store.provider().id() == PdsTableStore::ID)
			.expect("the package keeps its people's records")
			.clone();
		for has_ended in [false, true] {
			if has_ended {
				server.unlock().unwrap();
			}
			let note = Row::from_json_form(value!({
				"$type": NOTE,
				"text": "saved"
			}))
			.unwrap();
			let saved = records
				.put(
					NOTE,
					StoredRow::new("first", note).unwrap(),
					Precondition::Any,
				)
				.await;
			match saved {
				Ok(()) => {
					let on_disk = ReadDir::files_recursive(&package.dir)
						.unwrap()
						.iter()
						.any(|path| path.to_string_lossy().contains(NOTE));
					panic!("the record was taken, on disk: {on_disk}");
				}
				Err(err) => {
					PdsHeld::of(&err).unwrap().is_apart.xpect_true();
				}
			}
		}
	}

	/// A page of a [`launched_apart`] process open in an editor, and the store
	/// its people's records are kept in.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	struct ApartPage {
		host: Entity,
		records: TableStore,
	}

	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	impl ApartPage {
		const NOTE: &str = "org.example.note";

		fn open(world: &mut World, root: Entity) -> Self {
			let linked = world.get::<LinkedPackage>(root).unwrap().clone();
			let prefab = linked
				.held(world, &DocPath::from(fwd_path!("main.bsx")))
				.unwrap()
				.unwrap();
			let host = world.spawn(ChildOf(root)).id();
			SceneDocument::open(world, host, &prefab).unwrap();
			let records = world
				.query::<&TableStore>()
				.iter(world)
				.find(|store| store.provider().id() == PdsTableStore::ID)
				.expect("the package keeps its people's records")
				.clone();
			Self { host, records }
		}

		/// Retypes `from` as `to` and lets the edit be written, answering why it
		/// was not where it was refused.
		async fn retype(
			&self,
			world: &mut World,
			from: &str,
			to: &str,
		) -> Option<String> {
			let value = DefId::of::<Value>();
			let mut document = world.get_mut::<Record>(self.host).unwrap();
			let key = {
				let entities = SceneEntities::of(&document.value).unwrap();
				entities
					.keys()
					.unwrap()
					.into_iter()
					.find(|key| {
						entities.component(key.clone(), &value)
							== Some(&Value::from(from))
					})
					.unwrap()
			};
			SceneEntities::of_mut(&mut document.value)
				.unwrap()
				.insert_component(key, &value, to)
				.unwrap();
			RecordSync::settle(world);
			run_for(world, Duration::from_millis(300)).await;
			let scene = world.get::<SceneDocument>(self.host).unwrap();
			scene.is_written().xpect_true();
			scene.refusal().map(ToString::to_string)
		}

		/// Saves a person's record at `key`.
		async fn save(&self, key: &str) -> Result {
			let note = Row::from_json_form(value!({
				"$type": Self::NOTE,
				"text": "saved"
			}))?;
			self.records
				.put(Self::NOTE, StoredRow::new(key, note)?, Precondition::Any)
				.await
		}
	}

	/// The entry of `package` as a process started now shows it, so what is on
	/// disk.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	async fn on_disk(package: &SharedPackage) -> String {
		let (mut world, root) = package.launch().await.unwrap();
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		linked
			.loader()
			.pds()
			.describe()
			.xpect_contains(package.dir.path().as_str());
		let shown = linked
			.held(&mut world, &DocPath::from(fwd_path!("main.bsx")))
			.unwrap()
			.unwrap();
		format!("{:?}", shown.body().to_value().unwrap())
	}

	/// A server running on a form of its own takes the package over once the
	/// other has ended: refused until then, what its pages write after is on
	/// disk, through the pages and stores it had open.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_form_of_its_own_takes_its_package_over() {
		let package = SharedPackage::new();
		let (mut world, root, other) = launched_apart(&package).await;
		let page = ApartPage::open(&mut world, root);
		test_server::serve_pages(&mut world, "http").await;
		page.retype(&mut world, "two", "early")
			.await
			.unwrap()
			.xpect_contains("keeps no edit until");
		page.save("early").await.xpect_err();

		other.unlock().unwrap();
		until_claimed(&mut world, true).await;
		world
			.run_async_local_then(async move |world| {
				PackageWatchPlugin::settle(&world).await
			})
			.await;
		// what was refused still says so, no longer that it is refused
		world
			.get::<SceneDocument>(page.host)
			.unwrap()
			.refusal()
			.unwrap()
			.to_string()
			.xpect_contains("has ended since, so make it again");
		page.retype(&mut world, "two", "typed").await.xpect_none();
		page.save("late").await.unwrap();
		drop(world);

		on_disk(&package)
			.await
			.xpect_contains("moved")
			.xpect_contains("typed")
			.xnot()
			.xpect_contains("early");
		let files = ReadDir::files_recursive(&package.dir)
			.unwrap()
			.iter()
			.map(|path| path.to_string_lossy().to_string())
			.filter(|path| path.contains(ApartPage::NOTE))
			.collect::<Vec<_>>();
		files.iter().any(|path| path.contains("late")).xpect_true();
		files
			.iter()
			.any(|path| path.contains("early"))
			.xpect_false();
	}

	/// A person's record refused before a takeover is saved by it, or still
	/// shown and marked unsaved, never gone with nothing said.
	#[cfg(all(
		feature = "compile",
		feature = "records",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn a_takeover_drops_no_refused_record_unsaid() {
		let package = SharedPackage::new();
		let (mut world, _root, other) = launched_apart_with(
			&package,
			package.store(),
			"<p>{$record:count=0}</p>",
		)
		.await;
		test_server::serve_pages(&mut world, "http").await;
		// the record, what it counts and whether it is marked unsaved
		let counted = |world: &mut World| {
			world
				.query_once::<(
					Entity,
					&Record,
					&LayeredRecord,
					Has<UnsavedRecord>,
				)>()
				.into_iter()
				.find_map(|(entity, record, _, is_unsaved)| {
					let count = record
						.read_field::<i64>(&FieldPath::parse("count"))
						.ok()?;
					(entity, count, is_unsaved).xsome()
				})
				.unwrap()
		};
		RaisedErrors::record(&mut world);
		let (record, ..) = counted(&mut world);
		world
			.get_mut::<Record>(record)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("count")], 7)
			.unwrap();
		run_for(&mut world, Duration::from_millis(300)).await;
		let (_, count, is_unsaved) = counted(&mut world);
		(count, is_unsaved).xpect_eq((7, true));
		RaisedErrors::take_one();

		other.unlock().unwrap();
		until_claimed(&mut world, true).await;
		world
			.run_async_local_then(async move |world| {
				PackageWatchPlugin::settle(&world).await
			})
			.await;
		run_for(&mut world, Duration::from_millis(300)).await;
		let (_, count, is_unsaved) = counted(&mut world);
		count.xpect_eq(7);
		drop(world);

		// unmarked, a process started now shows it
		let (mut world, _root) = package.launch().await.unwrap();
		run_for(&mut world, Duration::from_millis(300)).await;
		let (_, kept, _) = counted(&mut world);
		(is_unsaved || kept == 7).xpect_true();
	}

	/// The files of `package` as the other process writes them.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	fn other_store(package: &SharedPackage) -> CountingBlobStore {
		CountingBlobStore::new(FsStore::new(package.dir.path().clone()))
	}

	/// A page of the other process, over `store`, saves an edit of the form it
	/// serves, that process stopped after `writes` of it.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	async fn save_theirs(
		world: &mut World,
		store: &CountingBlobStore,
		writes: usize,
	) -> Result {
		let blobs = BlobStore::new(store.clone());
		let path = fwd_path!("main.bsx");
		let name = CompiledEntries::read(&blobs, &path).await?.unwrap();
		let theirs = LinkedPackage::open(
			PackageLoader::new(
				PackageLoader::local_pds(&blobs)
					.package_space(name.as_str())?,
			),
			&name,
			&PackageVariant::Branch(BranchName::MAIN),
		)
		.await?;
		let parsers = DocParsers::of(world);
		let saved = parsers.body(&MediaBytes::new_bsx(
			"<Router><PackageSpaceStore/><i>one</i><b>theirs</b></Router>",
		))?;
		store.stop_after(writes);
		world
			.run_async_local_then(async move |_| {
				theirs.write_patches(&parsers, &path, &saved).await
			})
			.await?;
		OK
	}

	/// A server stopped anywhere in a write leaves a package the other takes
	/// over: with the edit where its write was answered, and keeping what is
	/// written after.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_takeover_after_a_write_cut_short() {
		// how many writes the save makes
		let writes = {
			let package = SharedPackage::new();
			let (mut world, _root, _other) = launched_apart(&package).await;
			let store = other_store(&package);
			save_theirs(&mut world, &store, usize::MAX).await.unwrap();
			store.total_writes()
		};
		(writes > 1).xpect_true();
		async_ext::join_all((0..=writes).map(async |stopped_at| {
			let package = SharedPackage::new();
			let (mut world, root, other) = launched_apart(&package).await;
			let page = ApartPage::open(&mut world, root);
			test_server::serve_pages(&mut world, "http").await;
			let saved =
				save_theirs(&mut world, &other_store(&package), stopped_at)
					.await;
			saved.is_ok().xpect_eq(stopped_at == writes);

			other.unlock().unwrap();
			until_claimed(&mut world, true).await;
			world
				.run_async_local_then(async move |world| {
					PackageWatchPlugin::settle(&world).await
				})
				.await;
			page.save("late").await.unwrap();
			drop(world);

			let shown = on_disk(&package).await;
			shown.as_str().xpect_contains("moved");
			if saved.is_ok() {
				shown.as_str().xpect_contains("theirs");
			}
			ReadDir::files_recursive(&package.dir)
				.unwrap()
				.iter()
				.any(|path| path.to_string_lossy().contains("late"))
				.xpect_true();
		}))
		.await;
	}

	/// Both servers stopped, the second anywhere in taking the package over,
	/// leave one a process started next serves whole: the edit the first saved
	/// and what the sources became.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_takeover_cut_short_is_made_again() {
		// the package the second left, stopped after `writes` of its takeover,
		// and how many it made
		let take_over = async |stopped_at: usize| {
			let package = SharedPackage::new();
			let store =
				CountingBlobStore::new(FsStore::new(package.dir.path().clone()));
			let (mut world, _root, other) = launched_apart_with(
				&package,
				BlobStore::new(store.clone()),
				"<b>two</b>",
			)
			.await;
			RaisedErrors::record(&mut world);
			test_server::serve_pages(&mut world, "http").await;
			save_theirs(&mut world, &other_store(&package), usize::MAX)
				.await
				.unwrap();
			let before = store.total_writes();
			store.stop_after(stopped_at);
			other.unlock().unwrap();
			until_claimed(&mut world, true).await;
			while !store.is_stopped()
				&& !world
					.query_once::<&SourceCompile>()
					.iter()
					.all(|compile| !compile.is_apart())
			{
				run_for(&mut world, Duration::from_millis(50)).await;
			}
			drop(world);
			(package, store.total_writes() - before)
		};
		let (_, writes) = take_over(usize::MAX).await;
		(writes > 1).xpect_true();
		async_ext::join_all((0..=writes).map(async |stopped_at| {
			let (package, _) = take_over(stopped_at).await;
			on_disk(&package)
				.await
				.xpect_contains("moved")
				.xpect_contains("theirs");
		}))
		.await;
		// each stopped process said what it could no longer do
		RaisedErrors::take();
	}

	/// A takeover keeps what the other saved and compiles what its sources
	/// became meanwhile, unheard where nothing watches them.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_takeover_keeps_what_was_saved_and_changed_meanwhile() {
		let package = SharedPackage::new();
		let (mut world, root, other) = launched_apart(&package).await;
		test_server::serve_pages(&mut world, "http").await;
		save_theirs(&mut world, &other_store(&package), usize::MAX)
			.await
			.unwrap();
		fs_ext::write(
			package.dir.join("main.bsx"),
			"<Router><PackageSpaceStore/><i>later</i><b>two</b></Router>",
		)
		.unwrap();

		other.unlock().unwrap();
		until_claimed(&mut world, true).await;
		world
			.run_async_local_then(async move |world| {
				PackageWatchPlugin::settle(&world).await
			})
			.await;
		let root = world
			.query_filtered::<Entity, With<SourceCompile>>()
			.single(&world)
			.unwrap_or(root);
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let shown = linked
			.held(&mut world, &DocPath::from(fwd_path!("main.bsx")))
			.unwrap()
			.unwrap();
		format!("{:?}", shown.body().to_value().unwrap())
			.xpect_contains("later")
			.xpect_contains("theirs");
		drop(world);
		on_disk(&package)
			.await
			.xpect_contains("later")
			.xpect_contains("theirs");
	}

	/// A server whose sources do not compile as the other ends goes on refusing,
	/// and takes the package over once they do.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_takeover_waits_for_sources_that_compile() {
		let package = SharedPackage::new();
		let (mut world, root, other) = launched_apart(&package).await;
		let page = ApartPage::open(&mut world, root);
		test_server::serve_pages(&mut world, "http").await;
		let main = package.dir.join("main.bsx");
		let whole = fs_ext::read_to_string(&main).unwrap();
		fs_ext::write(&main, "<Router><i>").unwrap();
		RaisedErrors::record(&mut world);

		other.unlock().unwrap();
		until_claimed(&mut world, true).await;
		run_for(&mut world, Duration::from_millis(1500)).await;
		page.retype(&mut world, "two", "early")
			.await
			.unwrap()
			.xpect_contains("keeps no edit until");
		page.save("early").await.xpect_err();
		// said once, however often it is tried again
		RaisedErrors::take_one().xpect_contains("is never closed");
		run_for(&mut world, Duration::from_millis(1500)).await;
		RaisedErrors::take().xpect_empty();

		fs_ext::write(&main, whole).unwrap();
		let mut saved = page.save("late").await;
		while saved.is_err() {
			run_for(&mut world, Duration::from_millis(100)).await;
			saved = page.save("late").await;
		}
		RaisedErrors::take().xpect_empty();
		page.retype(&mut world, "two", "typed").await.xpect_none();
		drop(world);
		on_disk(&package).await.xpect_contains("typed");
	}

	/// A package launched from the records a folder keeps is used as any
	/// process uses that folder: counted among its readers, and its edits
	/// refused while another serves it. One it may only read launches as well.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_launch_from_records_joins_its_folders_locks() {
		let package = SharedPackage::new();
		fs_ext::write(
			package.dir.join("main.bsx"),
			"<Router><i>one</i><b>two</b></Router>",
		)
		.unwrap();
		drop(package.launch().await.unwrap());
		let path = fwd_path!("main.bsx");
		let name = CompiledEntries::read(&package.store(), &path)
			.await
			.unwrap()
			.unwrap();
		let uri = PackageUri::parse(&format!(
			"at:space/{}/org.beet.space.package/{}?pds=fs:{}",
			LinkedRepo::LOCAL_DID,
			name.as_str(),
			package.dir.join(".beet/pds")
		))
		.unwrap();
		let open = async || {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = load(&mut world, ResolvedEntry::package(&uri).unwrap())
				.await
				.unwrap();
			(world, root)
		};
		// another process deleting what no other reads
		let deleter =
			std::fs::File::open(package.dir.join(".beet/pds.readers")).unwrap();
		deleter.try_lock().unwrap();
		deleter.unlock().unwrap();

		let (mut world, root) = open().await;
		deleter.try_lock().is_err().xpect_true();
		let document = DocPath::from(path.clone());
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let prefab = linked.held(&mut world, &document).unwrap().unwrap();
		let parsers = DocParsers::of(&world);
		let edited = parsers
			.body(&MediaBytes::new_bsx(
				"<Router><i>one</i><b>typed</b></Router>",
			))
			.unwrap();
		let write = async |world: &mut World| {
			let (linked, parsers, path, edited, prefab) = (
				linked.clone(),
				parsers.clone(),
				path.clone(),
				edited.clone(),
				prefab.clone(),
			);
			world
				.run_async_local_then(async move |_| {
					linked
						.write_edit(
							&parsers,
							&path,
							(prefab.body(), prefab.cid()),
							&edited,
						)
						.await
				})
				.await
		};
		let server = package.held("pds.serving");
		let err = write(&mut world).await.unwrap_err();
		PdsHeld::of(&err).unwrap().holder.xpect_eq(" (pid 7)");
		server.unlock().unwrap();
		write(&mut world).await.xpect_ok();
		drop((world, linked));

		// only read, as a deploy mounts it
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			let folder = package.dir.join(".beet");
			let allow = |mode: u32| {
				std::fs::set_permissions(
					&folder,
					std::fs::Permissions::from_mode(mode),
				)
				.unwrap();
			};
			std::fs::remove_file(folder.join("pds.readers")).unwrap();
			allow(0o555);
			let (world, root) = open().await;
			allow(0o755);
			world.get::<LinkedPackage>(root).xpect_some();
		}
	}

	/// A package another process serves compiles in memory where its sources
	/// moved, unless edits saved from a page would then go unseen.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn launches_beside_another_process() {
		let store = test_package::store(&[("main.bsx", "<Router/>")]).await;
		let entry = fwd_path!("main.bsx");
		let held = || {
			apart_pds(&store, &entry, PdsHeld {
				root: ".beet/pds".into(),
				holder: " (pid 7)".into(),
				is_apart: false,
			})
		};
		// never compiled, then compiled by the first process
		held().await.xpect_ok();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		load(
			&mut world,
			ResolvedEntry::source(store.clone(), entry.clone()),
		)
		.await
		.unwrap();
		held().await.xpect_ok();

		let name = CompiledEntries::read(&store, &entry)
			.await
			.unwrap()
			.unwrap();
		PackageLoader::local_pds(&store)
			.package_space(name.as_str())
			.unwrap()
			.put_record(
				&PatchRecord::COLLECTION,
				Rkeyed::new(
					Rkey::parse("saved").unwrap(),
					AtprotoValue::try_from(value!({ "saved": true })).unwrap(),
				),
			)
			.await
			.unwrap();
		held()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("another process (pid 7)");
	}

	/// A compile keeps its form in a store this process owns, never in one it
	/// only reads.
	#[beet_core::test]
	fn owns_a_directory_alone() {
		PackageLoader::is_owned(&BlobStore::new(InMemoryBlobStore::new()))
			.xpect_true();
		PackageLoader::is_owned(&BlobStore::new(HttpStore::new(
			"http://localhost:1",
		)))
		.xpect_false();
	}

	/// The shared core loads an entry from any store: an in-memory store here, so
	/// it runs storage-agnostic (on wasm too), no filesystem involved. The entry's
	/// `{Status}` lands on the built router root.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn builds_an_entry_from_an_in_memory_store() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = build_source(
			&mut world,
			r#"<Router><Route path="status" {Status}/></Router>"#,
		)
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

	/// The package an entry last compiled to is the one opened, whatever else
	/// its compiled form holds entered by a document of that name: the package
	/// as it was called before a rename, or a path dependency.
	///
	/// REGRESSION: beet.org's service worker, which has no compiler, refused a
	/// checkout holding the site compiled as `site` and as `beet-site`.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn opens_the_package_an_entry_last_compiled_to() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = test_package::store(&[(
			"kit/main.bsx",
			r#"<Package name="kit" version="0.1.0"/><p>kit</p>"#,
		)])
		.await;
		let entry = fwd_path!("main.bsx");
		let opened = async || {
			open_compiled(&store, &entry, BlobCache::new(BlobStore::temp()))
				.await
				.unwrap()
				.map(|linked| linked.package().package().name.to_string())
		};
		opened().await.xpect_none();
		for name in ["old", "new"] {
			store
				.insert(
					&entry,
					format!(
						r#"<Package name="{name}" version="0.1.0">
	<Dependency alias="kit" path="kit"/>
</Package>
<Router/>"#
					),
				)
				.await
				.unwrap();
			load(
				&mut world,
				ResolvedEntry::source(store.clone(), entry.clone()),
			)
			.await
			.unwrap();
			opened().await.xpect_eq(Some(name.to_string()));
		}
	}

	/// A package is told apart from its path dependency where both are entered
	/// by a document of one name.
	///
	/// REGRESSION: a browser runtime, which reads the compiled form alone,
	/// refused a package depending on another by path as two packages.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn opens_the_package_and_never_its_dependency() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = test_package::store(&[
			(
				"main.bsx",
				r#"<Package name="desk" version="0.1.0"><Dependency path="widgets"/></Package><Router/>"#,
			),
			(
				"widgets/main.bsx",
				r#"<Package name="widgets" version="0.1.0"/><Router/>"#,
			),
		])
		.await;
		load(
			&mut world,
			ResolvedEntry::source(store.clone(), fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		open_compiled(
			&store,
			&fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		)
		.await
		.unwrap()
		.unwrap()
		.package()
		.package()
		.name
		.as_str()
		.xpect_eq("desk");
	}

	/// The readiness gate settles and returns once the entry has nothing pending.
	/// This entry has no `<RoutesFolder>` and uses nothing, so it is ready the
	/// moment the load returns; the gate must return rather than hang.
	#[cfg(feature = "compile")]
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
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn unmet_requirement_refuses_the_build() {
		for source in [
			r#"<Router><RequireCfg cfg="feature:nosuch"/><Route path="status" {Status}/></Router>"#,
			r#"<RequireCfg cfg="feature:nosuch"/><Router><Route path="status" {Status}/></Router>"#,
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
	#[cfg(feature = "compile")]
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
			<Router><Route path="status" {Status}/></Router>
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
	#[cfg(feature = "compile")]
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
	#[cfg(feature = "compile")]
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
		let temp = TempDir::new().unwrap();
		let entry_dir = temp.path().join("app");
		fs_ext::create_dir_all(&entry_dir).unwrap();
		fs_ext::write(entry_dir.join("main.bsx"), "<Router/>").unwrap();
		let resolved =
			resolve_entry_path(None, None, entry_dir.join("main.bsx").as_str())
				.await
				.unwrap();
		resolved.entry().unwrap().as_str().xpect_eq("main.bsx");
		resolved.package_store.watch_dir().xpect_eq(Some(entry_dir));
	}

	/// A replica composes over the resolved package store: a launch on a
	/// remote one with `--replica` composes the pair, reading the entry
	/// through the upstream and holding the replica locally.
	#[beet_core::test]
	async fn a_replica_composes_over_the_package() {
		let upstream = StoreUri::parse("memory://replica-upstream").unwrap();
		let local = StoreUri::parse("memory://replica-local").unwrap();
		let seeded = BlobStore::from_uri(&upstream).unwrap();
		seeded
			.insert(&fwd_path!("main.bsx"), "<Router/>")
			.await
			.unwrap();
		let resolved = resolve_entry(Some(&upstream), Some(&local), None)
			.await
			.unwrap();
		resolved.entry().unwrap().as_str().xpect_eq("main.bsx");
		resolved.package_store.id().xpect_eq("replica");
		resolved
			.package_store
			.insert(&fwd_path!("edit.json"), "{}")
			.await
			.unwrap();
		BlobStore::from_uri(&local)
			.unwrap()
			.exists(&fwd_path!("edit.json"))
			.await
			.unwrap()
			.xpect_true();
		seeded
			.exists(&fwd_path!("edit.json"))
			.await
			.unwrap()
			.xpect_false();
		// no replica natively: the package store is read directly
		resolve_entry(Some(&upstream), None, None)
			.await
			.unwrap()
			.package_store
			.id()
			.xpect_eq("memory");
	}

	/// A launch from records asks its PDS for each record and each blob once:
	/// the package store reads what the loader read, and a file every part of a
	/// page wants, ie the script each of its pictures draws with, is fetched
	/// for the first alone.
	///
	/// REGRESSION: a page of pictures drawn in its visitor's tab asked for
	/// about 110 files, 64 of them for one it had already been given, most of
	/// them one after another.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn fetches_nothing_twice() {
		let script = fwd_path!("scripts/art/draw.js");
		let source = BlobStore::temp();
		test_package::publish(&source, "todos", &[
			(
				"main.bsx",
				r#"<Package name="todos" version="1.0.0"/><Router><Instance document="./hello"/></Router>"#,
			),
			("hello.bsx", r#"<Route path="hello"/>"#),
			(script.as_str(), "const draw = () => 1"),
		])
		.await;
		let counting = CountingBlobStore::new(source);
		let pds = PackageLoader::local_pds(&BlobStore::new(counting.clone()));
		let resolved = ResolvedEntry::records(PdsStore::new(
			pds,
			PackageName::parse("todos").unwrap(),
			PackageVariant::Version(Version::parse("1.0.0").unwrap()),
		))
		.kept_in(&BlobCache::new(BlobStore::temp()));
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = load(&mut world, resolved).await.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		world.get::<TemplateError>(root).xpect_none();
		let files = world.get::<PackageFiles>(root).unwrap().clone();
		for _ in 0..4 {
			files
				.resolve(&DocPath::from(script.clone()))
				.unwrap()
				.get()
				.await
				.unwrap()
				.xpect_eq("const draw = () => 1");
		}
		counting.repeated_reads().xpect_eq(vec![]);
	}

	/// Whoever runs a release that keeps a copy of a folder begins with that
	/// copy, in a store of their own, before what the package authors there.
	#[cfg(all(
		feature = "compile",
		feature = "sqlite",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn a_fork_begins_with_the_copy_released() {
		/// What a document says.
		#[derive(Reflect, LexiconDef, serde::Serialize, serde::Deserialize)]
		struct Words(String);
		let source = test_package::store(&[
			(
				"main.bsx",
				r#"
<Package name="todos" version="1.0.0"/>
<InMemoryTableStore bx:ref="posts"/>
<InMemoryBlobStore bx:ref="files" name="fork-blobs" subfolder=""/>
<DocFolder path="threads" store=$entity:posts blobs=$entity:files/>
<Router><Route path="backup"><BackupVerbs/></Route></Router>
"#,
			),
			("threads/seed.bsx", "<p>seed</p>"),
		])
		.await;
		let paths = ["threads/seed.bsx", "threads/then.md", "threads/since.md"]
			.map(|path| FwdPath::new(path).unwrap());
		let [seed, then, since] = paths.clone();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let resolved =
			ResolvedEntry::source(source.clone(), fwd_path!("main.bsx"));
		let root = load(&mut world, resolved).await.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		let router = world.query_filtered_once::<Entity, With<Router>>()[0];
		world
			.run_async_local_then(async move |world: AsyncWorld| -> Result {
				let documents =
					DocStoreQuery::resolve(&world.entity(root)).await?;
				documents.remove(&seed).await?;
				// too long for its row, so it is a blob of the folder's
				let words = "word ".repeat(DocumentRecord::INLINE_MAX / 4);
				let written = DocumentRecord::default().with(&Words(words))?;
				documents.create(&then, written.clone()).await?;
				world
					.entity(router)
					.exchange(Request::post("backup/now"))
					.await
					.into_result()
					.await?;
				documents.create(&since, written).await?;
				OK
			})
			.await
			.unwrap();

		let name = PackageName::parse("todos").unwrap();
		let pds = PackageLoader::local_pds(&source);
		let package = pds
			.package_space(name.as_str())
			.unwrap()
			.get_record(
				&PackageRecord::COLLECTION,
				&PackageVariant::Branch(BranchName::MAIN).rkey(&name),
			)
			.await
			.unwrap()
			.unwrap();
		let releaser = PackageReleaser::new(default(), pds.clone())
			.with_frozen_folders([fwd_path!("threads")]);
		let release = releaser.release(&package.strong_ref()).await.unwrap();
		releaser.publish(&release.record, true).await.unwrap();
		// the verb says who reads the copy, whatever the folder does
		for (is_published, readers) in [
			(
				false,
				"its copy of `threads` is read by did:web:localhost alone",
			),
			(true, "anyone reads it"),
		] {
			releaser
				.describe_copy_readers(&name, is_published)
				.await
				.unwrap()
				.xpect_contains(readers);
		}

		// whoever runs it has none of the folder's blobs
		let blobs = BlobStore::new(InMemoryBlobStore::named("fork-blobs"));
		let spilled = blobs.list().await.unwrap();
		// the seed's scene and the words
		spilled.len().xpect_eq(2);
		for path in &spilled {
			blobs.remove(path).await.unwrap();
		}
		let mut fork = (AsyncPlugin, RouterPlugin).into_world();
		let resolved = ResolvedEntry::records(PdsStore::new(
			pds,
			name,
			PackageVariant::Latest,
		))
		.kept_in(&BlobCache::new(BlobStore::temp()));
		let root = load(&mut fork, resolved).await.unwrap();
		TemplatePending::settle_owned(&mut fork).await;
		fork.run_async_local_then(async move |world: AsyncWorld| {
			let documents = DocStoreQuery::resolve(&world.entity(root)).await?;
			let mut found = Vec::new();
			for path in &paths {
				found.push(documents.get::<Words>(path).await?.is_some());
			}
			found.xok::<BevyError>()
		})
		.await
		.unwrap()
		.xpect_eq(vec![false, true, false]);
	}

	/// A runtime following a package reads each changed file as the release it
	/// moved to holds it, though every file is kept and the package store asks
	/// for no record itself, and fetches again only the record that moved.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn follows_a_changed_file() {
		let script = fwd_path!("scripts/art/draw.js");
		let source = BlobStore::temp();
		let publish = async |text: &str| {
			test_package::publish(&source, "todos", &[
				(
					"main.bsx",
					r#"<Package name="todos" version="1.0.0"/><Router/>"#,
				),
				(script.as_str(), text),
				("notes.txt", "kept"),
			])
			.await;
		};
		publish("first").await;
		let counting = CountingBlobStore::new(source.clone());
		let pds = PackageLoader::local_pds(&BlobStore::new(counting.clone()));
		let resolved = ResolvedEntry::records(PdsStore::new(
			pds,
			PackageName::parse("todos").unwrap(),
			PackageVariant::Latest,
		))
		.kept_in(&BlobCache::new(BlobStore::temp()));
		let store = resolved.package_store.clone();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = load(&mut world, resolved).await.unwrap();
		store.get(&script).await.unwrap().xpect_eq("first");
		store
			.get(&fwd_path!("notes.txt"))
			.await
			.unwrap()
			.xpect_eq("kept");
		publish("second").await;
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, false).await
			})
			.await
			.unwrap();
		store.get(&script).await.unwrap().xpect_eq("second");
		store
			.get(&fwd_path!("notes.txt"))
			.await
			.unwrap()
			.xpect_eq("kept");
		counting
			.repeated_reads()
			.into_iter()
			.map(|(path, _)| path.file_name().unwrap().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["todos@latest.cbor".to_string()]);
	}

	/// A package someone compiled boots from its records alone through
	/// `--package=at://..`, a `PdsStore` over an emulated PDS: from the
	/// package's space at its branch, and from the public repo at its
	/// published release, its plain files read through the same records.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn boots_from_a_package_uri() {
		let source = StoreUri::parse("memory://package-uri-source").unwrap();
		// held: a named memory store lives while a handle to it does
		let _source = test_package::published(&source, "todos", &[
			(
				"main.bsx",
				r#"<Package name="todos" version="1.0.0"/><Router><Instance document="./hello"/></Router>"#,
			),
			("hello.bsx", r#"<Route path="hello"/>"#),
			("notes.txt", "kept"),
		])
		.await;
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

	/// A package that went to another account opens there from the address it
	/// had, the theme its user saved for it and what they allowed it going
	/// too once they agree, and not before. A release named exactly, and one
	/// whose new address does not read, open where they were.
	// uses MoveRequest and CarrySpace, which the records feature carries
	#[cfg(all(feature = "compile", feature = "records"))]
	#[beet_core::test]
	async fn a_users_saved_theme_follows_a_moved_package() {
		const ENTRY: &str = r#"<Package name="site" version="1.0.0"/>
<PackageSpaceStore {UserTableStore}/>
<main>
	<Collection name="org.beet.beetmania.theme" key="any"><StringField name="primary"/></Collection>
	<ul bx:for="$collection:org.beet.beetmania.theme"><li>{$record:primary}</li></ul>
</main>"#;
		let account = |did: &str| {
			Pds::new(EmulatorPds::new(
				Did::parse(did).unwrap(),
				BlobStore::temp(),
			))
		};
		let ada = account("did:web:ada.example");
		let garden = account("did:web:garden.example");
		let user = account(EmulatorPds::TEST_DID);
		let home = TableStore::new(InMemoryTableStore::new());
		let directory = PdsDirectory::default()
			.with_account("ada.example", ada.clone())
			.with_account("garden.example", garden.clone());
		let name = PackageName::parse("site").unwrap();
		let theme = Nsid::parse("org.beet.beetmania.theme").unwrap();

		let publish = async |pds: &Pds| {
			let source = BlobStore::temp();
			source
				.insert(&fwd_path!("main.bsx"), ENTRY.to_string())
				.await
				.unwrap();
			let world = (AsyncPlugin, RouterPlugin).into_world();
			let compiler =
				PackageCompiler::new(DocParsers::of(&world), pds.clone());
			let compiled = compiler
				.compile(&source, &fwd_path!("main.bsx"))
				.await
				.unwrap();
			let releaser = compiler.releaser();
			let released =
				releaser.release(&compiled.package_record).await.unwrap();
			releaser.publish(&released.record, false).await.unwrap();
		};
		let open = async |variant: PackageVariant| {
			ResolvedEntry::records(PdsStore::new(
				ada.clone(),
				name.clone(),
				variant,
			))
			.followed(&directory)
			.await
		};
		let launch = async || {
			let resolved = open(PackageVariant::Latest).await;
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			world.global_mut().insert((
				user.clone(),
				home.clone(),
				HomeTableStore,
			));
			let root = load(&mut world, resolved).await.unwrap();
			TemplatePending::settle_owned(&mut world).await;
			AsyncRunner::settle_async_tasks(&mut world).await;
			(world, root)
		};
		let shown = |world: &mut World| {
			world
				.query_once::<(&Value, &ChildOf)>()
				.into_iter()
				.any(|(value, _)| *value == Value::str("rebecca"))
		};

		// her site, a theme saved for it and a permission given it
		publish(&ada).await;
		let (mut world, root) = launch().await;
		world.get::<PackageMoves>(root).unwrap().0.xpect_empty();
		let main = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "main")
			.unwrap()
			.0;
		world.entity_mut(main).trigger(|entity| CreateRecord {
			entity,
			collection: theme.clone(),
			value: value!({ "primary": "rebecca" }),
			key: Some(Rkey::parse("dusk").unwrap()),
		});
		AsyncRunner::settle_async_tasks(&mut world).await;
		shown(&mut world).xpect_true();
		let address = |pds: &Pds| {
			PackageAddress::parse(&format!("@{}/site", pds.did())).unwrap()
		};
		let authorizations = Authorizations::new(home.clone());
		authorizations
			.authorize(&address(&ada), &[Permission::new(
				&Nsid::parse("org.beet.profile").unwrap(),
				CollectionSource::Home,
				&[PermissionAction::Read],
			)
			.unwrap()])
			.await
			.unwrap();

		// it goes to the garden, whose release does not read yet
		ada.put(&Rkeyed::new(
			MovedRecord::rkey(&name),
			MovedRecord::new(address(&garden)).unwrap(),
		))
		.await
		.unwrap();
		open(PackageVariant::Latest).await.moves.0.xpect_empty();
		publish(&garden).await;
		open(PackageVariant::Version(Version::new(1, 0, 0)))
			.await
			.moves
			.0
			.xpect_empty();

		let (mut world, root) = launch().await;
		world
			.get::<LinkedPackage>(root)
			.unwrap()
			.address()
			.unwrap()
			.xpect_eq(address(&garden));
		shown(&mut world).xpect_false();
		let request = world.get::<MoveRequest>(root).unwrap().clone();
		request.from.xpect_eq(address(&ada));
		request.to.xpect_eq(address(&garden));
		authorizations
			.get(&address(&garden))
			.await
			.unwrap()
			.xpect_none();

		world
			.entity_mut(root)
			.trigger(|entity| CarrySpace { entity });
		AsyncRunner::settle_async_tasks(&mut world).await;
		shown(&mut world).xpect_true();
		world.get::<MoveRequest>(root).xpect_none();
		authorizations
			.get(&address(&garden))
			.await
			.unwrap()
			.xpect_some();

		// asked once
		let (mut world, root) = launch().await;
		shown(&mut world).xpect_true();
		world.get::<MoveRequest>(root).xpect_none();
	}

	/// A seed file of a package booted from its release reads the file's
	/// value through the release's records, never the scene the compiler
	/// made of the same file, its schema the fields of the document it names.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_seed_file_reads_its_file_never_its_scene() {
		let source = StoreUri::parse("memory://seed-file-source").unwrap();
		let _source = test_package::published(&source, "swatch", &[
			(
				"main.bsx",
				r#"<Package name="swatch" version="1.0.0"/><main><SeedFile path="design/red.json"/></main>"#,
			),
			(
				"design/Swatch.bsx",
				r#"<StringField name="fill" default="black"/>"#,
			),
			(
				"design/red.json",
				r#"{"schema":{"Ref":{"Document":"design/Swatch.bsx"}},"value":{"fill":"red"}}"#,
			),
		])
		.await;
		let uri = StoreUri::parse(
			"at://did:web:localhost/swatch?pds=memory://seed-file-source/.beet/pds",
		)
		.unwrap();
		let resolved = resolve_entry(Some(&uri), None, None).await.unwrap();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = load(&mut world, resolved).await.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		// the compiler made a scene of the file
		world
			.with_state::<LinkedPackageQuery, _>(|linked| linked.get(root))
			.unwrap()
			.package()
			.is_document(&fwd_path!("design/red.json"))
			.xpect_true();
		for _ in 0..10 {
			world.update_local();
			AsyncRunner::settle_async_tasks(&mut world).await;
		}
		let seed = world
			.query_filtered::<Entity, With<SeedFile>>()
			.single(&world)
			.unwrap();
		world
			.get::<Record>(seed)
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "fill": "red" }));
		world
			.get::<DocumentSchema>(seed)
			.unwrap()
			.schema
			.clone()
			.xpect_eq(ValueSchema::document(fwd_path!("design/Swatch.bsx")));
	}

	/// A runtime booted from its published release publishes the repo it
	/// read at `/package`, records and blobs by cid, so a page's tab boots
	/// the same release by record, where a source launch publishes its
	/// directory.
	///
	/// REGRESSION: the deployed box published its package's files with no
	/// compiled form beside them, so the counter's tab compiled the whole
	/// site in wasm over the network and never booted.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_release_publishes_its_repo() {
		let source = StoreUri::parse("memory://release-repo").unwrap();
		let store = test_package::published(&source, "shop", &[(
			"main.bsx",
			r#"<Package name="shop" version="1.0.0"/><Router><Route path="package" {ServePackage}/></Router>"#,
		)])
		.await;
		/// The status and body of `GET path` from the router under `root`.
		async fn get(
			world: &mut World,
			root: Entity,
			path: &str,
		) -> (StatusCode, Vec<u8>) {
			let router = world
				.run_system_cached_with::<_, Result<Entity>, _, _>(
					find_router,
					root,
				)
				.unwrap()
				.unwrap();
			let response =
				world.entity_mut(router).exchange(Request::get(path)).await;
			let status = response.status();
			let body = match response.into_result().await {
				Ok(response) => response.bytes_vec().await.unwrap(),
				Err(_) => Vec::new(),
			};
			(status, body)
		}
		// from its records, the repo
		let uri = StoreUri::parse(
			"at://did:web:localhost/shop?pds=memory://release-repo/.beet/pds",
		)
		.unwrap();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = load(
			&mut world,
			resolve_entry(Some(&uri), None, None).await.unwrap(),
		)
		.await
		.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		let repo = world.get::<PackageRepo>(root).unwrap().store().clone();
		let record = repo
			.list()
			.await
			.unwrap()
			.into_iter()
			.find(|key| key.as_str().starts_with("records/"))
			.unwrap();
		get(&mut world, root, &format!("/package/{record}"))
			.await
			.xpect_eq((
				StatusCode::OK,
				repo.get(&record).await.unwrap().to_vec(),
			));
		get(&mut world, root, "/package/main.bsx")
			.await
			.0
			.xpect_eq(StatusCode::NOT_FOUND);
		// from its source directory, the directory
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = load(
			&mut world,
			ResolvedEntry::source(store, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		world.get::<PackageRepo>(root).xpect_none();
		get(&mut world, root, "/package/main.bsx")
			.await
			.0
			.xpect_eq(StatusCode::OK);
	}

	/// A package run from its folder serves the package's files alone: one it
	/// ignores, one beside it, one reached by climbing out or through a link
	/// and a record its user keeps beside its compiled form are not found,
	/// nor listed, and its compiled form is, though the package is named as
	/// the folder of its records is.
	#[cfg(all(feature = "compile", unix))]
	#[beet_core::test]
	async fn a_folder_serves_the_packages_files_alone() {
		let folder = TempDir::new().unwrap();
		let package = folder.path().join("package");
		let write = |path: &str, text: &str| {
			fs_ext::write(folder.path().join(path), text).unwrap();
		};
		write("outside.txt", "outside");
		write("elsewhere/linked.txt", "outside");
		write("package/ignored/kept.txt", "kept");
		write("package/pages/index.html", "<p>page</p>");
		write(
			"package/main.bsx",
			r#"<Package name="records"/><PackageIgnore paths=["ignored/"]/><Router><Route path="package" {ServePackage}/></Router>"#,
		);
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = load(
			&mut world,
			ResolvedEntry::source(
				BlobStore::new(FsStore::new(package.clone())),
				fwd_path!("main.bsx"),
			),
		)
		.await
		.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		// what comes to the folder as it runs is no file of the package
		write("package/later.txt", "later");
		let records =
			".beet/pds/space/self/org.beet.space.package/records/self/records";
		let note = format!("{records}/com.example.note/a.cbor");
		write(&format!("package/{note}"), "note");
		std::os::unix::fs::symlink(
			folder.path().join("elsewhere"),
			package.join("link"),
		)
		.unwrap();
		std::os::unix::fs::symlink(
			folder.path().join("outside.txt"),
			package.join("link.txt"),
		)
		.unwrap();
		let router = world
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		for (path, status) in [
			("main.bsx", StatusCode::OK),
			("pages/index.html", StatusCode::OK),
			("pages", StatusCode::OK),
			("ignored/kept.txt", StatusCode::NOT_FOUND),
			("ignored", StatusCode::NOT_FOUND),
			("later.txt", StatusCode::NOT_FOUND),
			("link.txt", StatusCode::NOT_FOUND),
			("link/linked.txt", StatusCode::NOT_FOUND),
			("pages/../ignored/kept.txt", StatusCode::NOT_FOUND),
			(".beet/pds/../../ignored/kept.txt", StatusCode::NOT_FOUND),
			(".beet/pds/%2e%2e/%2e%2e/later.txt", StatusCode::NOT_FOUND),
			(".beet/pds.lock", StatusCode::NOT_FOUND),
			(note.as_str(), StatusCode::NOT_FOUND),
		] {
			let response = world
				.entity_mut(router)
				.exchange(Request::get(format!("/package/{path}")))
				.await;
			(path, response.status()).xpect_eq((path, status));
		}
		for path in ["../outside.txt", "%2e%2e/outside.txt", "..%2foutside.txt"]
		{
			world
				.entity_mut(router)
				.exchange(Request::get(format!("/package/{path}")))
				.await
				.status()
				.is_ok()
				.xpect_false();
		}
		for (path, listed) in [
			("package?list", true),
			("package/ignored?list", false),
			("package/link?list", false),
		] {
			let list = world
				.entity_mut(router)
				.exchange(Request::get(path))
				.await
				.unwrap_str()
				.await;
			list.contains("main.bsx").xpect_eq(listed);
			list.contains(&format!("{records}/org.beet.package/"))
				.xpect_eq(listed);
			for hidden in [
				"kept.txt",
				"later.txt",
				"link",
				"pds.lock",
				"com.example.note",
			] {
				(hidden, list.contains(hidden)).xpect_eq((hidden, false));
			}
		}
	}

	/// A store the process only reads (a replica of a published one here) loads
	/// the compiled form its publisher wrote beside the sources, compiling
	/// nothing, so a browser reading a served package fetches no source.
	#[cfg(feature = "compile")]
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
		// a reader over a replica of it links the same record, writing nothing
		let resolved = resolve_entry(Some(&upstream), Some(&local), None)
			.await
			.unwrap();
		resolved.package_store.id().xpect_eq("replica");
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

	/// An entry using a document: the document resolves from the entry's
	/// directory and its instance is recorded, beside the entry's own activation.
	#[cfg(feature = "compile")]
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

	/// The entry's theme, spread on the root it covers, reaches the page's
	/// stylesheet, and an edit to it reloads the entry onto a fresh root
	/// whose next page bakes the edited tones, as a `--watch` launch reloads
	/// it.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn an_entry_theme_edit_rebakes_the_stylesheet() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let entry = |color: &str| {
			format!(
				r#"<Router {{(Layout(Document("Layout.bsx")), Theme{{color:"{color}", primary:"{color}"}})}}>
	<Route path="/" {{FixedPage}}><p>home</p></Route>
</Router>"#
			)
		};
		let store = test_package::store(&[
			("main.bsx", &entry("#006c4f")),
			("Layout.bsx", "<PageShell><main><slot/></main></PageShell>"),
		])
		.await;
		let root = load(
			&mut world,
			ResolvedEntry::source(store.clone(), fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		TemplatePending::settle_owned(&mut world).await;
		/// The primary tone the router's page bakes.
		async fn tone(world: &mut World) -> String {
			let router = world
				.query_filtered::<Entity, (With<Router>, With<LinkedPackage>)>()
				.single(world)
				.unwrap();
			let html = world
				.entity_mut(router)
				.exchange_str(
					Request::get("/?color-scheme=light")
						.with_header::<header::Accept>(vec![MediaType::Html]),
				)
				.await;
			let (_, rest) = html
				.split_once(&format!(
					"{}: ",
					beet_ui::prelude::ThemeTones::variable(
						beet_ui::prelude::ThemePalette::Primary,
						40
					)
				))
				.unwrap_or_else(|| panic!("no primary tone in {html}"));
			rest.split(';').next().unwrap().to_string()
		}
		let before = tone(&mut world).await;
		store
			.insert(&fwd_path!("main.bsx"), entry("#1a4fff"))
			.await
			.unwrap();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
		world.update_local();
		AsyncRunner::settle_async_tasks(&mut world).await;
		TemplatePending::settle_owned(&mut world).await;
		tone(&mut world).await.xpect_not_eq(before);
	}

	/// An edit made at any moment of a load is what the entry shows once it
	/// settles, its package compiled here or read compiled through a replica of
	/// the server that compiled it, as a browser tab's is.
	///
	/// REGRESSION: a page edited while a tab was still reading its package kept
	/// its first paint for good, the change reaching no root.
	#[cfg(all(feature = "compile", feature = "markdown"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn an_edit_during_a_load_is_followed() {
		const FIRST: &[(&str, &str)] = &[("main.bsx", "<p>first</p>")];
		/// Every object of `store` with its bytes.
		async fn objects(store: &BlobStore) -> HashMap<FwdPath, Vec<u8>> {
			let mut objects = HashMap::default();
			for path in store.list().await.unwrap() {
				let bytes = store.get(&path).await.unwrap();
				objects.insert(path, bytes.to_vec());
			}
			objects
		}
		for replicated in [false, true] {
			// the edit lands with the load held at each of its calls in turn
			for calls in 0.. {
				// 1. the sources, compiled by their server where it serves them
				let memory = InMemoryBlobStore::new();
				let source = BlobStore::new(memory.clone());
				for (path, text) in FIRST {
					source
						.insert(&FwdPath::new(*path).unwrap(), *text)
						.await
						.unwrap();
				}
				let mut server = (AsyncPlugin, RouterPlugin).into_world();
				if replicated {
					test_package::recompile(&mut server, &source).await;
				}
				// 2. a load of them, held
				let counting = CountingBlobStore::new(memory);
				let served = BlobStore::new(counting.clone());
				let store = match replicated {
					true => BlobStore::new(StoreReplica::new(
						BlobStore::temp(),
						served.clone(),
					)),
					false => served.clone(),
				};
				let resolved =
					ResolvedEntry::source(store, fwd_path!("main.bsx"));
				let mut world = (AsyncPlugin, RouterPlugin).into_world();
				let loaded = Store::<bool>::default();
				let done = loaded.clone();
				let held = counting.hold_from(calls);
				world.run_async_local(async move |world| -> Result {
					let cache = BlobCache::new(BlobStore::temp());
					load_entry(&world, &resolved, cache, Inert).await?;
					done.set(true);
					Ok(())
				});
				for _ in 0..20 {
					world.update_local();
					AsyncRunner::tick(&world).await;
				}
				let load_was_over = loaded.get();
				// 3. the edit, announced once its server has compiled it
				let before = objects(&source).await;
				source
					.insert(&fwd_path!("main.bsx"), "<p>second</p>")
					.await
					.unwrap();
				if replicated {
					test_package::recompile(&mut server, &source).await;
				}
				for (path, bytes) in objects(&source).await {
					if before.get(&path) != Some(&bytes) {
						world.trigger(BlobEvent::new(
							served.clone(),
							path,
							BlobEventKind::Changed,
						));
					}
				}
				world.update_local();
				// 4. the load goes on, and what it built follows the edit
				drop(held);
				for _ in 0..5 {
					AsyncRunner::settle_async_tasks(&mut world).await;
					world.update_local();
				}
				if !loaded.get() {
					panic!(
						"replicated {replicated}, edited {calls} calls into the \
						 load, the load failed"
					);
				}
				let shown = world
					.query_once::<&Value>()
					.into_iter()
					.filter_map(|value| value.as_str().ok().map(str::to_string))
					.collect::<Vec<_>>();
				if shown != ["second"] {
					panic!(
						"replicated {replicated}, edited {calls} calls into the \
						 load, shows {shown:?}"
					);
				}
				// the last case edits a load already over
				if load_was_over {
					(calls > 1).xpect_true();
					break;
				}
			}
		}
	}

	/// A watched launch is loud from its first load: a tag its entry left
	/// unregistered is reported once the entry settles, before any edit,
	/// while an unwatched launch stays quiet.
	///
	/// REGRESSION: a `beet serve --watch` over an entry still naming
	/// `<RoutesDir>`, renamed `<RoutesFolder>`, answered every page 404 and
	/// logged nothing until an edit reloaded it.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_watched_launch_reports_its_first_load() {
		for watch in [true, false] {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let passes = Store::<Vec<CheckReport>>::default();
			let collected = passes.clone();
			world.add_observer(move |ev: On<RoutesChecked>| {
				collected.push(ev.event().0.clone())
			});
			let store = test_package::store(&[(
				"main.bsx",
				r#"<Router><RoutesDir src="."/></Router>"#,
			)])
			.await;
			let resolved = ResolvedEntry::source(store, fwd_path!("main.bsx"));
			world
				.run_async_local_then(async move |world| {
					load_launch(
						&world,
						&resolved,
						BlobCache::new(BlobStore::temp()),
						watch,
					)
					.await
				})
				.await
				.unwrap();
			world.update_local();
			AsyncRunner::settle_async_tasks(&mut world).await;
			let passes = passes.get();
			if !watch {
				passes.len().xpect_eq(0);
				continue;
			}
			passes
				.iter()
				.flat_map(|pass| &pass.diagnostics)
				.map(|diagnostic| diagnostic.message.clone())
				.collect::<Vec<_>>()
				.join("\n")
				.xpect_contains("this runtime has no `RoutesDir`");
		}
	}

	/// An edit made while a watched launch is still checking every page shows
	/// before that check goes any further, the package it changed being what a
	/// person waits on, and the check then finishes with the pages left.
	///
	/// REGRESSION: the compile of the first edit after a launch took a step for
	/// each page the check built, so on a package of a thousand pages it showed
	/// half a minute late, and the pages not checked by then never were.
	#[cfg(all(feature = "compile", feature = "markdown"))]
	#[beet_core::test]
	async fn an_edit_overtakes_the_launch_check() {
		const PAGES: usize = 40;
		const EDITED: &str = "routes/page-7.md";
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = BlobStore::new(InMemoryBlobStore::new());
		// each page the check builds, the first of them bringing the edit, those
		// built before its reload, and what each finished pass checked
		let built = Store::<usize>::default();
		let built_before_reload = Store::<Option<usize>>::default();
		let passes = Store::<Vec<Vec<FwdPath>>>::default();
		let (count, source) = (built.clone(), store.clone());
		world.add_observer(
			move |_: On<Add<PageRoot>>, mut commands: Commands| {
				count.set(count.get() + 1);
				if count.get() > 1 {
					return;
				}
				let source = source.clone();
				commands.queue_async(async move |world: AsyncWorld| {
					let edited = FwdPath::new(EDITED).unwrap();
					source.insert(&edited, "edited").await?;
					world
						.with(move |world: &mut World| {
							world.trigger(BlobEvent::new(
								source,
								edited,
								BlobEventKind::Changed,
							))
						})
						.await;
					Ok(())
				});
			},
		);
		let (count, before) = (built.clone(), built_before_reload.clone());
		world.add_observer(move |_: On<PackageReloaded>| {
			before.set(Some(count.get()));
		});
		let collected = passes.clone();
		world.add_observer(move |ev: On<RoutesChecked>| {
			collected.push(ev.event().0.checked.clone());
		});
		for (path, text) in (0..PAGES)
			.map(|idx| (format!("routes/page-{idx}.md"), format!("page {idx}")))
			.chain([(
				"main.bsx".to_string(),
				r#"<Router><RoutesFolder src="routes"/></Router>"#.to_string(),
			)]) {
			store
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		let resolved = ResolvedEntry::source(store, fwd_path!("main.bsx"));
		world
			.run_async_local_then(async move |world| {
				load_launch(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					true,
				)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(&mut world).await;

		// those the check was on as the edit landed, and no more
		built_before_reload.get().unwrap().xpect_less_than(5);
		// the edited page is checked first, then every page of the launch
		let passes = passes.get();
		passes[0].xpect_eq(vec![fwd_path!("page-7")]);
		passes
			.iter()
			.flatten()
			.collect::<HashSet<_>>()
			.len()
			.xpect_eq(PAGES);
	}
}
