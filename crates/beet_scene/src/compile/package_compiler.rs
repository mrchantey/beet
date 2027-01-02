//! [`PackageCompiler`]: a branch compiled into scenes and one package record,
//! in the package's space.
use super::entry_user_store::UserStoreHoist;
use super::*;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::platform::sync::Mutex;
use bevy_reflect::TypeRegistry;
use bytes::Bytes;

/// Compiles one branch of a package into the package's space: every document
/// into a scene record keyed by its content, then a branch record of its files
/// and a package record pointing at the scenes, both at `<package>:<branch>`.
///
/// The compile runs in two stages, as a build tool's does. Each document is
/// lowered by its parser, every [`DocPath`] it holds is resolved package
/// absolute with its extension, and its scene meta is hoisted in a compile
/// world to which no plugin was added ([`SceneMeta`]), so a scene is a
/// function of its document alone. Then package meta sees them all: every
/// instance's props are checked against its target's [`DocumentSchema`], an instance cycle
/// is refused, one [`LoadSet`] is computed per document, and every
/// [`PackageMeta`] runs.
///
/// A document that fails, by itself or by crediting an author who is no
/// [`Actor`], fails alone: the scene of its last good version stands in for it,
/// else a page saying why ([`StandIn`]), and one the package is refused with
/// is set aside, so no version kept is ever why a package fails.
///
/// Nothing is rewritten that did not change: a scene is keyed by its
/// content and carries no time, so an unchanged document keeps its record and
/// one commit compiles to the same scene records on every machine, and the
/// branch and package records are written only when their content moved,
/// each keeping the time it was first written. Compiling twice writes nothing
/// the second time.
///
/// An edit is kept: what an editor wrote is patch records on the branch
/// ([`LinkedPackage::write_patches`]), never a write to a source or a
/// scene, so a compile writes the scenes its sources compile to and derives
/// everything else on the package record (the load sets, the package meta,
/// each scene's frontmatter) from those scenes with the branch's patches
/// laid over them. What the patches raise (a patch the source moved under,
/// an orphaned one, an instance they leave failing) is a [`CompileWarning`],
/// until the patch is discarded ([`LinkedPackage::discard_patches`]).
///
/// Nothing is lowered that did not change either: a compiler and its clones
/// hold each document they compiled by its source's content, so compiling
/// again after an edit lowers the edited document alone, every other scene
/// reused. A file added or removed lowers again only the documents with a
/// reference it answers differently, ie one it makes ambiguous or one naming
/// the file removed ([`CompiledDocument::stands_in`]).
///
/// A package's files are what its folder holds and nothing else: no
/// hidden path, nothing its entry's [`PackageIgnore`] leaves out (the
/// workspace's `.gitignore` by default, and any paths it names), and no
/// folder holding a manifest of its own, another entry or a `Cargo.toml`,
/// each another package, so a source directory holding several (the
/// workspace root beside `site/` and `examples/`) lists only its own.
///
/// What a derivation declared in the entry made is a file of the package
/// however the workspace's `.gitignore` leaves it out, as a declared
/// runtime's build is: its output folder ([`DerivedFolder`]) holds its
/// manifest, and each file the manifest lists joins the listing, unless the
/// entry's own [`PackageIgnore::paths`] leave it out. A reference into an
/// output folder resolves before the first derive, recorded on the package
/// record as a [`MissingDerivedFiles`] warning, and once every manifest of an
/// output folder holding it exists, one naming a file none lists is refused.
///
/// A path dependency compiles first into its own space, and its documents are
/// named through its prefix. One beside this package shares its source
/// directory, and one in another checkout, ie `../beet_linux`, is a source
/// directory of its own, which only a filesystem store reaches.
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
/// let report = PackageCompiler::new(DocParsers::of(&world), pds)
/// 	.compile(&source, &fwd_path!("todos/main.json"))
/// 	.await?;
/// report.package.name.as_str().xpect_eq("todos");
/// report.package_record.uri.to_string().xpect_contains("/org.beet.package/todos:main");
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct PackageCompiler {
	parsers: DocParsers,
	pds: Pds,
	branch: BranchName,
	/// Where another account's repos are read, a dependency's.
	directory: PdsDirectory,
	/// Where a shape another package publishes is read.
	pub(super) lexicons: PublishedLexicons,
	/// Resolve every dependency by address again rather than keep its pin.
	update: bool,
	/// The compiling binary's own registration, which a declared runtime's
	/// crates are expanded through ([`Runtime::with_crates`]).
	registration: Option<CrateRegistration>,
	/// The platform the package runs on once compiled, `None` for a compile
	/// that may be released ([`Self::with_runs_on`]).
	runs_on: Option<Platform>,
	/// The account whose package spaces it compiles into, the handle's own
	/// when `None`.
	authority: Option<Did>,
	/// The member whose repo within each space it writes, the handle's own
	/// account when `None`.
	author: Option<Did>,
	/// What each package compiled so far left to compile it again from, shared
	/// by clones.
	compiled: Arc<Mutex<CompiledPackages>>,
}

/// What a [`PackageCompiler`] holds of each package it compiled, by the
/// package's entry in its source directory.
#[derive(Default)]
struct CompiledPackages {
	/// Each document, by its path and the cid of its source.
	documents: HashMap<PackageEntry, Arc<PackageDocuments>>,
	/// What each file of the package was named by, so the next compile reads
	/// what changed.
	files: HashMap<PackageEntry, Arc<KnownBlobRefs>>,
	/// The folders of each repo it compiled into, by its account and scope, so
	/// the next compile reads those that changed.
	folders: HashMap<(Did, RepoScope), FolderStore>,
	/// What the last compile of each package said of its documents, so the next
	/// says what changed: a package followed for days compiles at every edit,
	/// and one document nobody mends is no news.
	told: HashMap<PackageEntry, HashSet<String>>,
}

impl CompiledPackages {
	/// Which of `messages`, all a compile of `package` says, the last one did
	/// not.
	fn untold(
		&mut self,
		package: &PackageEntry,
		messages: HashSet<String>,
	) -> HashSet<String> {
		let told = self
			.told
			.insert(package.clone(), messages.clone())
			.unwrap_or_default();
		messages
			.into_iter()
			.filter(|message| !told.contains(message))
			.collect()
	}
}

/// One package's compiled documents, by path and source cid, each reused
/// while its references resolve alike and the package declares the types it
/// did.
#[derive(Default)]
struct PackageDocuments {
	/// The types the package declared, which every document was read against.
	declared: BTreeMap<DefId, ValueSchema>,
	documents: HashMap<(FwdPath, Cid), Arc<CompiledDocument>>,
}

impl PackageCompiler {
	/// How many times [`compile_current`](Self::compile_current) compiles
	/// before a conflict with another compile is the error.
	pub const MAX_ATTEMPTS: usize = 3;
	/// The stem an entry document is named by, ie `main.bsx`, which is how a
	/// dependency's and a sub package's entry are found.
	pub const ENTRY_STEM: &'static str = "main";
	/// The top level folders a package's file listing never holds beside
	/// its hidden paths: a cargo build.
	const EXCLUDED: &'static [&'static str] = &["target"];
	/// The committed pins of a package's dependencies, beside its entry:
	/// each release a version requirement resolved to, so a clone links
	/// what the commit linked. Never a file of the package.
	pub const PINS: FwdPath = fwd_path!("derived/dependencies.json");

	/// A compiler into `pds` reading what `world` holds for one: its parsers,
	/// the binary's own [`CrateRegistration`] and its [`PublishedLexicons`],
	/// other accounts read over the network where this build speaks atproto.
	/// What a launch, a verb and a deploy each compile by, so a package one
	/// takes the others do.
	pub fn of_world(world: &mut World, pds: Pds) -> Self {
		Self::new(DocParsers::of(world), pds)
			.with_directory(PdsDirectory::network_or_offline())
			.with_lexicons(
				world.get_resource_or_init::<PublishedLexicons>().clone(),
			)
			.with_registration(CrateRegistration::primary(world))
	}

	/// A compiler reading documents through `parsers`, whose types are the
	/// compiling binary's, and writing into `pds`, each package
	/// into its own space.
	pub fn new(parsers: DocParsers, pds: Pds) -> Self {
		Self {
			parsers,
			pds,
			branch: BranchName::MAIN,
			directory: default(),
			lexicons: PublishedLexicons::offline(),
			update: false,
			registration: None,
			runs_on: None,
			authority: None,
			author: None,
			compiled: default(),
		}
	}

	/// Compile into `authority`'s package spaces rather than the handle's
	/// own account's: a member's branch of another account's package.
	pub fn with_authority(mut self, authority: Did) -> Self {
		self.authority = Some(authority);
		self
	}

	/// Write `author`'s repo within each package space rather than the
	/// handle's own account's, so two members' branches of one name never
	/// meet in a repo.
	pub fn with_author(mut self, author: Did) -> Self {
		self.author = Some(author);
		self
	}

	/// The account whose packages it compiles.
	fn authority(&self) -> &Did {
		self.authority.as_ref().unwrap_or_else(|| self.pds.did())
	}

	/// The repo of the package `name` this compiler reads and writes: the
	/// author's within the authority's space of it, each the handle's own
	/// account unless set.
	///
	/// ## Errors
	/// Errors when `name` is no space key or the handle cannot reach the
	/// repo.
	pub fn space_of(&self, name: &str) -> Result<Pds> {
		let author = self
			.author
			.clone()
			.unwrap_or_else(|| self.pds.did().clone());
		self.pds.scoped(RepoScope::space(
			SpaceRef::package(self.authority().clone(), name)?,
			author,
		))
	}

	/// Expand each declared runtime's features through `registration`, the
	/// compiling binary's own ([`CrateRegistration::primary`]), so its
	/// crates are known before it is built. A runtime the compile cannot
	/// expand, with no registration or one of another crate, is written with
	/// no crates: unverified, its load set's requirement still refusing a
	/// binary that lacks it.
	pub fn with_registration(
		mut self,
		registration: Option<CrateRegistration>,
	) -> Self {
		self.registration = registration;
		self
	}

	/// Compile the package to run it on `platform` and never to release it,
	/// so a build that platform has no use for may be left out. A compile
	/// reads every build otherwise, whichever machine it is made on.
	pub fn with_runs_on(mut self, platform: Option<Platform>) -> Self {
		self.runs_on = platform;
		self
	}

	/// Whether this compile reads `runtime`'s build. Firmware is flashed and
	/// never served, so no compile does, and one that runs in a browser leaves
	/// a native one out, where a tab would fetch a whole server binary to hash
	/// it.
	fn reads_build(&self, runtime: &Runtime) -> bool {
		!runtime.platform.is_bare_metal()
			&& (self.runs_on != Some(Platform::Browser)
				|| !runtime.platform.is_native())
	}

	/// Read another account's repos, a dependency's, through `directory`.
	pub fn with_directory(mut self, directory: PdsDirectory) -> Self {
		self.directory = directory;
		self
	}

	/// Read each shape a field names by its def id
	/// (`<SchemaField schema="com.example.todo#item"/>`) from `lexicons`,
	/// without which only a dependency's and the last compile's are.
	pub fn with_lexicons(mut self, lexicons: PublishedLexicons) -> Self {
		self.lexicons = lexicons;
		self
	}

	/// Resolve every dependency by address again rather than keep the pin
	/// the last compile wrote: the explicit act that moves a pin.
	pub fn with_update(mut self, update: bool) -> Self {
		self.update = update;
		self
	}

	/// The PDS it compiles into.
	pub fn pds(&self) -> &Pds { &self.pds }

	/// The folders of the repo `space` is a handle on, kept across compiles.
	fn folders_of(&self, space: &Pds) -> FolderStore {
		self.compiled
			.lock()
			.unwrap()
			.folders
			.entry((space.did().clone(), space.scope().clone()))
			.or_insert_with(|| FolderStore::new(space.clone()))
			.through(space.clone())
	}

	/// This compiler over [`Pds::dry`], so a compile says what it would write
	/// and writes nothing, neither into the repo nor beside it
	/// ([`CompileReport::unkept`]). It shares every document compiled so far.
	pub fn dry(&self) -> Self { self.over(self.pds.dry()) }

	/// This compiler over `pds`, sharing every document compiled so far.
	pub(crate) fn over(&self, pds: Pds) -> Self {
		Self {
			pds,
			..self.clone()
		}
	}

	/// Compile `branch` rather than `main`.
	pub fn with_branch(mut self, branch: BranchName) -> Self {
		self.branch = branch;
		self
	}

	/// Compile the package whose entry is `entry` in the source directory
	/// `source`: the entry's folder is the package's root, which keeps the
	/// package's name for its entry ([`CompiledEntries`]) where the process
	/// owns it ([`PackageLoader::is_owned`]).
	pub async fn compile(
		&self,
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<CompileReport> {
		let _holding = self.pds.hold().await?;
		let mut report = self
			.compile_package(source.clone(), entry.clone(), Vec::new())
			.await?;
		let (root, root_entry) = Self::package_root(source, entry);
		if !PackageLoader::is_owned(&root) {
			return report.xok();
		}
		if self.pds.is_dry_run() {
			if !CompiledEntries::holds(&root, &root_entry, &report.package.name)
				.await
			{
				report
					.unkept
					.push(CompiledEntries::FOLDER.join(&root_entry));
			}
			return report.xok();
		}
		match CompiledEntries::record(&root, &root_entry, &report.package.name)
			.await
		{
			// a directory this process may only read compiles without it
			Err(err)
				if err
					.downcast_ref::<FsError>()
					.is_some_and(FsError::is_access_refused) =>
			{
				debug!("the package `{entry}` compiled to was not kept: {err}");
			}
			kept => kept?,
		}
		report.xok()
	}

	/// [`compile`](Self::compile), again where a compile of the same branch
	/// wrote between this one's read and its write, or retired a blob this one
	/// uploaded, up to
	/// [`MAX_ATTEMPTS`](Self::MAX_ATTEMPTS) times: two runtimes launched on
	/// one source directory compile it at once, and a compile of the sources
	/// another just compiled writes nothing the second time. A conflict past
	/// the last attempt is the error.
	pub async fn compile_current(
		&self,
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<CompileReport> {
		let _holding = self.pds.hold().await?;
		let mut attempt = 1;
		loop {
			match self.compile(source, entry).await {
				Err(err)
					if attempt < Self::MAX_ATTEMPTS
						&& (RecordConflict::of(&err).is_some()
							|| RecordBlobMissing::of(&err).is_some()) =>
				{
					debug!("compile of `{entry}` raced another, again: {err}");
					attempt += 1;
				}
				result => return result,
			}
		}
	}

	/// The entry `path` of `source` names: the document itself, or the one entry
	/// of the folder it names ([`ENTRY_STEM`](Self::ENTRY_STEM)).
	pub async fn entry_of(
		&self,
		source: &BlobStore,
		path: &FwdPath,
	) -> Result<FwdPath> {
		Self::entry_in(&self.parsers, source, path).await
	}

	/// [`entry_of`](Self::entry_of) read through `parsers`, before any
	/// compiler exists.
	pub async fn entry_in(
		parsers: &DocParsers,
		source: &BlobStore,
		path: &FwdPath,
	) -> Result<FwdPath> {
		match PackageSource::is_entry_like(path, parsers)
			&& source.exists(path).await?
		{
			true => path.clone().xok(),
			false => Self::find_entry(source, path, parsers).await,
		}
	}

	/// The folder of the package whose entry is `entry` in `source`, as a
	/// store of its own, and the entry within it: the root its compiled form
	/// lives under ([`PackageLoader::shared_pds`]), whoever compiles it, a
	/// launch, an editor or a verb.
	pub fn package_root(
		source: &BlobStore,
		entry: &FwdPath,
	) -> (BlobStore, FwdPath) {
		let folder = entry.parent().unwrap_or_default();
		match folder.is_empty() {
			true => (source.clone(), entry.clone()),
			false => (
				source.with_subfolder(folder.clone()),
				entry.strip_prefix(&folder).unwrap_or_else(|| entry.clone()),
			),
		}
	}

	/// The runtimes the package `path` of `source` names declares, read off
	/// its entry's declarations with nothing compiled, and the entry: what a
	/// build of them reads, since the builds are what a compile then lists.
	/// `path` is an entry or the folder holding one, as
	/// [`entry_of`](Self::entry_of) takes it, read through `parsers`.
	///
	/// ## Errors
	/// Errors when no entry is found or its declarations do not read.
	pub async fn declared_runtimes(
		parsers: &DocParsers,
		source: &BlobStore,
		path: &FwdPath,
	) -> Result<(FwdPath, ExportRuntimes)> {
		let entry = Self::entry_in(parsers, source, path).await?;
		let bytes = source.get_media(&entry).await?;
		let (declarations, _) =
			CompiledDocument::declarations(parsers, &entry, &bytes)?;
		let runtimes = declarations
			.try_get::<ExportRuntimes>()?
			.unwrap_or_default();
		(entry, runtimes).xok()
	}

	/// [`declared_runtimes`](Self::declared_runtimes), each at the features it
	/// builds with: one writing none has them derived by compiling the
	/// package as `world` compiles one ([`of_world`](Self::of_world)), into
	/// a store of its own that nothing else reads.
	///
	/// ## Errors
	/// Errors when the entry does not read, or a derived runtime's package
	/// does not compile.
	pub async fn buildable_runtimes(
		world: &AsyncWorld,
		source: &BlobStore,
		path: &FwdPath,
	) -> Result<(FwdPath, ExportRuntimes)> {
		let pds = PackageLoader::local_pds(&BlobStore::temp());
		let compiler = world
			.with(|world: &mut World| Self::of_world(world, pds))
			.await;
		let (entry, declared) =
			Self::declared_runtimes(&compiler.parsers, source, path).await?;
		if declared.0.iter().all(|runtime| {
			!runtime.features.is_empty() || runtime.platform.floor().is_none()
		}) {
			return (entry, declared).xok();
		}
		let report = compiler.compile(source, &entry).await?;
		let runtimes = compiler
			.space_of(report.package.name.as_str())?
			.get::<PackageRecord>(report.package_record.uri.rkey())
			.await?
			.ok_or_else(|| bevyhow!("`{entry}` compiled to no package record"))?
			.value
			.body()
			.get::<ExportRuntimes>()?;
		(entry, runtimes).xok()
	}

	/// The entry of the package holding `document` in `source`: the entry of
	/// the nearest folder at or above the document's holding one.
	///
	/// ## Errors
	/// Errors when no folder above holds an entry, or the nearest holds
	/// several.
	pub async fn entry_above(
		&self,
		source: &BlobStore,
		document: &FwdPath,
	) -> Result<FwdPath> {
		let mut folder = document.parent();
		while let Some(current) = folder {
			if !Self::entries_in(source, &current, &self.parsers)
				.await?
				.is_empty()
			{
				return Self::find_entry(source, &current, &self.parsers).await;
			}
			folder = current.parent();
		}
		bevybail!(
			"no package holds `{document}`: no folder above it holds an entry"
		)
	}

	/// Every branch of the package `name` across the members of its space,
	/// by author then branch: a member's branches are the branch records of
	/// their own repo within it, so two members' `main` are two branches.
	///
	/// ## Errors
	/// Errors when the space's writers or a member's repo cannot be read.
	pub async fn branches(&self, name: &str) -> Result<Vec<MemberBranch>> {
		let space = self.space_of(name)?;
		let mut branches = Vec::new();
		for writer in space.list_writers().await? {
			let repo = space.member(writer.repo.clone())?;
			for entry in repo.list::<BranchRecord>().await? {
				branches.push(MemberBranch {
					author: writer.repo.clone(),
					branch: entry.value.body().get::<Branch>()?,
					record: entry.strong_ref(),
				});
			}
		}
		branches.sort_by(|left, right| {
			(&left.author, left.branch.name.as_str())
				.cmp(&(&right.author, right.branch.name.as_str()))
		});
		branches.xok()
	}

	/// The sync of the source directory `source` with this compiler's
	/// branch of the package whose entry is `entry`, read from the entry's
	/// declarations alone, nothing compiled: a pull writes the branch back
	/// with no push first.
	///
	/// ## Errors
	/// Errors when the entry does not read.
	pub async fn sync(
		&self,
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<(SourceSync, Pds)> {
		let package = self.package(source, entry).await?;
		let space = self.space_of(package.name.as_str())?;
		(
			SourceSync::new(
				source,
				entry,
				Branch::new(package.name, self.branch.clone()),
			),
			space,
		)
			.xok()
	}

	/// Where the entry `source` keeps its package's rows
	/// ([`PackageTableStore`]) within the package in `store`, each a pattern
	/// ignoring it: beside the package's content, whichever folder that is in.
	///
	/// ## Errors
	/// Errors where the rows are kept at the package's root, among its files.
	fn table_paths(
		store: &BlobStore,
		source: &DocumentSource,
	) -> Result<Vec<SmolStr>> {
		let Some(root) = store
			.base_dir()
			.map(|base| base.join(store.subfolder().as_str()))
		else {
			return Vec::new().xok();
		};
		let mut paths = Vec::new();
		for entity in source.body().entities.values() {
			let path_of = |label: &str| {
				entity
					.iter()
					.find(|(key, _)| EntityBody::type_label(key) == label)
					.and_then(|(_, value)| value.get("path"))
					.and_then(|path| path.as_str().ok())
			};
			let holds = |label: &str| {
				entity
					.iter()
					.any(|(key, _)| EntityBody::type_label(key) == label)
			};
			if !holds("PackageTableStore") {
				continue;
			}
			let is_file = holds("SqliteStore");
			let Some(path) = path_of("SqliteStore").or_else(|| {
				holds("FsStore").then(|| path_of("FsStore").unwrap_or_default())
			}) else {
				continue;
			};
			let folder = ["JsonTableStore", "RowFileTableStore"]
				.into_iter()
				.find_map(path_of)
				.unwrap_or_default();
			let path = match path.starts_with('/') {
				true => AbsPath::new(path)?,
				false => AbsPath::new_workspace_rel(path)?,
			}
			.join(folder);
			match path.strip_prefix(&root) {
				Some(within) if within.as_str().is_empty() => bevybail!(
					"the package keeps its rows in `{path}`, among its own \
					 files: name a folder of their own, ie `path=\"data\"`"
				),
				// beside a database its write ahead log
				Some(within) if is_file => {
					paths.push(format!("/{within}*").into())
				}
				Some(within) => paths.push(format!("/{within}/").into()),
				None => {}
			}
		}
		paths.xok()
	}

	/// Every type the entry `source` declares by its schema alone, each a
	/// [`DynamicComponent`], so a document of the package writes it in its
	/// frontmatter, `[Approach]` for `com.example.crm#approach`, with no rust
	/// type behind it.
	///
	/// ## Errors
	/// Errors placed at the declaration when its name is no def id with a
	/// fragment, and when it would be written as another is: a type this
	/// binary registers, or one the entry declares already.
	fn declared_types(
		parsers: &DocParsers,
		source: &DocumentSource,
	) -> Result<BTreeMap<DefId, ValueSchema>> {
		let types = parsers.types().read();
		let mut declared = BTreeMap::<DefId, ValueSchema>::new();
		for (key, component) in SceneMetaHoist::components::<DynamicComponent>(
			&types,
			parsers.def_ids(),
			source.body(),
		)? {
			let placed = |err: BevyError| match source.position(&key) {
				Some(position) => bevyhow!("{position}: {err}"),
				None => err,
			};
			let def = DynamicComponent::parse_name(&component.name)
				.map_err(placed)?;
			let name = def.type_name();
			if reflect_ext::carried_registration_by_name(&types, &name)
				.is_some() || declared
				.keys()
				.any(|other| other.type_name() == name)
			{
				return Err(placed(bevyhow!(
					"`{def}` is written `{name}` in a document, which already \
					 names another type: name it otherwise"
				)));
			}
			declared.insert(def, component.schema);
		}
		declared.xok()
	}

	/// The package the entry `entry` of `source` declares, else one named by
	/// its folder, read without a compile.
	pub async fn package(
		&self,
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<Package> {
		let (store, entry_path) = Self::package_root(source, entry);
		let (declarations, _) = CompiledDocument::declarations(
			&self.parsers,
			&entry_path,
			&store.get_media(&entry_path).await?,
		)?;
		Self::declared_package(source, entry, &declarations)
	}

	/// The package the entry `entry` of `directory` declares, else one named
	/// by its folder.
	fn declared_package(
		directory: &BlobStore,
		entry: &FwdPath,
		declarations: &EntityBodyRecord,
	) -> Result<Package> {
		match declarations.try_get::<Package>()? {
			Some(package) => package,
			None => Package::implicit(
				entry
					.parent()
					.unwrap_or_default()
					.file_name()
					.map(str::to_string)
					.or_else(|| {
						directory
							.base_dir()
							.and_then(|dir| dir.file_name().map(str::to_string))
					})
					.unwrap_or_default()
					.as_str(),
			),
		}
		.xok()
	}

	/// Whether the package record of `branch` no longer matches the branch
	/// record beside it, or is missing, read from the package's space.
	pub async fn is_stale(&self, branch: &Branch) -> Result<bool> {
		let space = self.space_of(branch.package.as_str())?;
		let rkey = branch.rkey();
		let (Some(branch_record), Some(package)) = (
			space.get_record(&BranchRecord::COLLECTION, &rkey).await?,
			space.get::<PackageRecord>(&rkey).await?,
		) else {
			return true.xok();
		};
		package
			.value
			.body()
			.get::<SourceBranch>()?
			.is_stale(&branch_record.cid)
			.xok()
	}

	/// Compile one package, its path dependencies first; `visiting` holds the
	/// entries of the packages depending on it, refusing a cycle.
	fn compile_package(
		&self,
		directory: BlobStore,
		entry: FwdPath,
		mut visiting: Vec<PackageEntry>,
	) -> LifetimeSendBoxedFuture<'_, Result<CompileReport>> {
		Box::pin(async move {
			let visited = PackageEntry::new(&directory, &entry);
			if visiting.contains(&visited) {
				let first = visiting[0].directory.clone();
				visiting.push(visited);
				bevybail!(
					"a path dependency cycle: {}",
					visiting
						.iter()
						.map(|visited| visited.describe(&first))
						.collect::<Vec<_>>()
						.join(" depends on ")
				);
			}
			let package_entry = visited.clone();
			visiting.push(visited);
			let folder = entry.parent().unwrap_or_default();
			let (store, entry_path) = Self::package_root(&directory, &entry);
			// the entry's declarations, read before anything else, so they
			// say what the package holds and what it depends on
			let entry_bytes = store.get_media(&entry_path).await?;
			let (mut declarations, entry_source) =
				CompiledDocument::declarations(
					&self.parsers.clone().with_declared([]),
					&entry_path,
					&entry_bytes,
				)?;
			// every document from here on is read against the types it
			// declares, never another package's
			let parsers = self.parsers.clone().with_declared(
				Self::declared_types(&self.parsers, &entry_source)?,
			);
			let parsers = &parsers;
			let mut ignore =
				declarations.try_get::<PackageIgnore>()?.unwrap_or_default();
			// a declared secrets document never travels with its package,
			// sealed or not: a release is published whole
			ignore.paths.extend(
				declarations
					.try_get::<EntrySecrets>()?
					.unwrap_or_default()
					.0
					.iter()
					.filter_map(Secrets::within_store)
					.map(|path| SmolStr::from(format!("/{path}"))),
			);
			// nor do the rows it keeps, which are no content of a release,
			// unless the entry's own patterns name them
			ignore
				.paths
				.splice(0..0, Self::table_paths(&store, &entry_source)?);
			// the committed pins are the compile's to read and write, never
			// a file of the package
			let pins_path =
				entry_path.parent().unwrap_or_default().join(&Self::PINS);
			ignore.paths.push(format!("/{pins_path}").into());
			// a declared runtime's build is a file of the package however the
			// workspace ignores it, so what serves or runs it is verified
			let runtimes = declarations
				.try_get::<ExportRuntimes>()?
				.unwrap_or_default();
			let (built, unread): (Vec<_>, Vec<_>) = runtimes
				.0
				.iter()
				.partition(|runtime| self.reads_build(runtime));
			ignore.paths.extend(
				unread
					.iter()
					.flat_map(|runtime| runtime.files())
					.map(|path| SmolStr::from(format!("/{path}"))),
			);
			// so is what a declared derivation made, its manifest read first,
			// unless the entry's own patterns leave it out
			let derived_folders = declarations
				.try_get::<DerivedFolders>()?
				.unwrap_or_default();
			let derived = DerivedFiles::read(
				&store,
				&derived_folders,
				GitIgnore::parse(&ignore.paths.join("\n")),
			)
			.await?;
			let known = self
				.compiled
				.lock()
				.unwrap()
				.files
				.get(&package_entry)
				.cloned()
				.unwrap_or_default();
			let (mut source, known) = PackageSource::index(
				&known,
				store,
				parsers,
				&ignore,
				built.iter().flat_map(|runtime| runtime.files()).collect(),
				derived.files(),
			)
			.await?;
			self.compiled
				.lock()
				.unwrap()
				.files
				.insert(package_entry.clone(), Arc::new(known));
			// a declared runtime with no build is compiled without it, and
			// said so
			let mut warnings = built
				.into_iter()
				.filter_map(|runtime| {
					let missing = runtime
						.files()
						.into_iter()
						.filter(|path| !source.files.0.contains_key(path))
						.collect::<Vec<_>>();
					(!missing.is_empty()).then(|| {
						CompileWarning::UnbuiltRuntime {
							runtime: runtime.clone(),
							missing,
						}
					})
				})
				.collect::<Vec<_>>();
			let entry_blob = source
				.files
				.blob(&entry_path)
				.filter(|blob| parsers.reads(&blob.mime_type))
				.ok_or_else(|| {
					bevyhow!(
						"the entry `{entry}` is no document of its package"
					)
				})?;
			PackageSource::check_bytes(
				&entry_path,
				entry_blob,
				entry_bytes.bytes(),
			)?;
			drop(entry_bytes);
			let package =
				Self::declared_package(&directory, &entry, &declarations)?;

			// the branch as it stands and what this directory last synced
			// with it, each file held as Automerge applied as a change on
			// the heads it synced at, so an edit made in the branch since
			// merges rather than being reverted
			let branch = Branch::new(package.name.clone(), self.branch.clone());
			let space = self.space_of(package.name.as_str())?;
			let sync = SourceSync::new(&directory, &entry, branch.clone());
			let synced = sync.synced().await?;
			let mut writer = SpaceWriter::open(self.folders_of(&space)).await?;
			let previous_branch =
				writer.previous::<BranchRecord>(&branch.rkey()).await?;
			let previous_package =
				writer.previous::<PackageRecord>(&branch.rkey()).await?;
			sync.hold(
				&space,
				&mut source,
				declarations.try_get::<AutomergeFiles>()?.as_ref(),
				previous_branch.files(),
				&synced,
			)
			.await?;

			// what this package exports, every name over its own files
			let types = parsers.types().clone();
			{
				let registry = types.read();
				let mut names = ExportedNames::default();
				for (key, export) in SceneMetaHoist::components::<Export>(
					&registry,
					parsers.def_ids(),
					entry_source.body(),
				)? {
					export
						.check(&source.files, &derived_folders)
						.and_then(|()| names.insert(&export, &source.files))
						.map_err(|err| match entry_source.position(&key) {
							Some(position) => bevyhow!("{position}: {err}"),
							None => bevyhow!("{entry}: {err}"),
						})?;
				}
			}

			// every dependency resolved, pinned and read, a path dependency
			// compiled first into its own space
			let mut dependencies =
				declarations.try_get::<Dependencies>()?.unwrap_or_default();
			let previous = previous_package
				.try_get::<Dependencies>()?
				.unwrap_or_default();
			// the committed pins are read before the space's
			let committed = Self::read_pins(&source.store, &pins_path).await?;
			let previous = Dependencies(
				previous
					.0
					.into_iter()
					.chain(committed.clone().unwrap_or_default().0)
					.collect(),
			);
			let mut dependency_reports = Vec::new();
			let mut resolved =
				BTreeMap::<PackageName, DependencyPackage>::new();
			for (key, dependency) in dependencies.0.iter_mut() {
				let placed = |err: BevyError| {
					CompiledDocument::place_declaration::<Dependency>(
						parsers,
						&entry_source,
						&entry,
						|declared| declared.key().ok().as_ref() == Some(key),
						err,
					)
				};
				if source.files.0.keys().any(|path| {
					path.as_str().split('/').next() == Some(key.as_str())
						&& path.as_str().contains('/')
				}) {
					return Err(placed(bevyhow!(
						"the dependency `{key}` collides with the folder \
						 `{key}/` of `{}`: both claim the first segment of a \
						 path, so alias the dependency",
						package.name
					)));
				}
				let opened = match &dependency.path {
					Some(path) => {
						self.path_dependency(
							&directory, &folder, key, path, &visiting,
						)
						.await
					}
					None => {
						self.address_dependency(
							key,
							dependency,
							previous.0.get(key),
						)
						.await
					}
				}
				.map_err(placed)?;
				dependency.resolved = Some(opened.pin.clone());
				if let Some(report) = opened.report.clone() {
					dependency_reports.push(report);
				}
				resolved.insert(key.clone(), opened);
			}
			// each release a requirement resolved to, committed beside the
			// entry where it moved, a source that will not take the write
			// warned of
			let mut unkept = Vec::new();
			let pins = Self::release_pins(&dependencies);
			let pins_moved = pins != committed.clone().unwrap_or_default();
			if pins_moved && space.is_dry_run() {
				unkept.push(pins_path.clone());
			} else if pins_moved
				&& let Err(err) =
					Self::write_pins(&source.store, &pins_path, &pins).await
			{
				warnings.push(CompileWarning::UnwrittenPins {
					path: pins_path.clone(),
					reason: err.to_string().into(),
				});
			}

			// every name a reference may take: own files and the derivations'
			// output folders, each dependency's exports under its prefix,
			// and the preludes
			let mut namespace = Namespace::new(
				source.files.clone(),
				derived,
				resolved
					.iter()
					.map(|(key, opened)| {
						let body = opened.package.body();
						(key.clone(), DependencyNames {
							names: opened.names.clone(),
							files: opened.package.files().clone(),
							drafts: opened.package.drafts().clone(),
							is_release: !matches!(
								opened.package.variant(),
								PackageVariant::Branch(_)
							),
							exports: body
								.try_get::<Exports>()?
								.unwrap_or_default(),
							derived: body
								.try_get::<DerivedFolders>()?
								.unwrap_or_default(),
						})
							.xok()
					})
					.collect::<Result<_>>()?,
			);
			namespace.backed =
				declarations.try_get::<BackedFolders>()?.unwrap_or_default();
			for import in &package.imports {
				namespace.import(import).map_err(|err| {
					CompiledDocument::place_declaration::<Import>(
						parsers,
						&entry_source,
						&entry,
						|declared| declared == import,
						err,
					)
				})?;
			}

			// every document into a scene, then what needs them all, each that
			// failed stood in for by what the package takes
			let previous_warnings =
				match previous_package.try_get::<CompileWarnings>() {
					Ok(warnings) => Some(warnings.unwrap_or_default()),
					Err(err) => {
						warn!(
							"what `{entry}` last failed to compile does not read, \
						 so no last version of a document stands in: {err}"
						);
						None
					}
				};
			let derivation = PackageDerivation {
				compiler: self,
				last: LastCompiled {
					parsers,
					namespace: &namespace,
					space: &space,
					files: previous_package.files(),
					warnings: previous_warnings,
				},
				source: &source,
				entry: &entry_path,
				declarations: &declarations,
				dependencies: &resolved,
				previous_defs: previous_package
					.try_get::<SchemaDefs>()?
					.unwrap_or_default(),
				patches: BranchPatches::read(&space, &self.branch).await?,
			};
			let documents = self
				.compile_documents(
					&package_entry,
					&source,
					&entry_path,
					&derivation.last,
				)
				.await?;
			let DerivedPackage {
				documents,
				failed,
				missing,
				patched,
				mut load_sets,
				package_meta,
				declarations: derived_declarations,
				warnings: derived_warnings,
			} = derivation.settle(documents).await?;
			let untold = self.compiled.lock().unwrap().untold(
				&package_entry,
				failed
					.iter()
					.map(ToString::to_string)
					.chain(missing.messages())
					.collect(),
			);
			for warning in failed.iter().map(ToString::to_string) {
				if untold.contains(&warning) {
					error!("{warning}");
				}
			}
			for message in missing.messages() {
				if untold.contains(&message) {
					warn!("{message}");
				}
			}
			PatchedScenes::log(&derived_warnings);
			warnings.extend(failed);
			warnings.extend(derived_warnings);
			declarations = derived_declarations;
			let entry_record = documents
				.iter()
				.find(|document| document.path == entry_path)
				.map(|document| document.record.clone())
				.expect("the entry is a document");

			// the writes, each only where its content moved, and none where the
			// server would refuse one part way through
			writer
				.check_sizes(
					&source,
					previous_branch.files(),
					&documents,
					&patched,
				)
				.await?;
			writer
				.upload_files(&source, previous_branch.files())
				.await?;
			let mut written = patched.write(&space).await?;
			let records = writer
				.write_scenes(&documents, previous_package.files())
				.await?;
			// what the package ships, its crates known, and what its entry
			// runs on per platform
			let runtimes = {
				let registry = types.read();
				let needs =
					Self::needs(&registry, self.parsers.def_ids(), &documents)?;
				self.runtimes(runtimes, &needs)
			};
			let entry_runtimes = Self::entry_runtimes(
				parsers,
				&entry_source,
				&entry,
				&runtimes,
				&resolved,
				load_sets[&entry_path].requires.as_ref(),
			)?;
			let browser = entry_runtimes
				.get(Platform::Browser)
				.map(|chosen| Self::runtime_of(chosen, &runtimes, &resolved))
				.transpose()?
				.flatten();
			let entry_user_store = UserStoreHoist {
				body: entry_source.body(),
				runtime: browser.as_ref(),
			}
			.store(&types, parsers.def_ids())?;

			// every file of the package, each document with what it compiled
			// to
			let mut package_files = source.files.clone();
			for (document, record) in documents.iter().zip(records) {
				let registry = types.read();
				let file = package_files
					.0
					.get_mut(&document.path)
					.expect("a document is a file of its package");
				file.scene = Some(SceneRef {
					record,
					meta: patched
						.frontmatter(
							&registry,
							parsers.def_ids(),
							&document.path,
						)
						.unwrap_or_else(|| document.metadata(parsers)),
					heads: document.heads.clone(),
					patched: written.remove(&document.path),
				});
				file.load = load_sets.remove(&document.path);
			}

			let entry_document = EntryDocument(entry_path.clone());
			let mut branch_body =
				EntityBodyRecord::new(BranchRecord::COLLECTION)
					.with(&branch)?
					.with(&entry_document)?;
			Self::copy::<Package>(
				&declarations,
				&mut branch_body,
				Some(&package),
			)?;
			Self::copy::<Exports>(&declarations, &mut branch_body, None)?;
			Self::copy::<Dependencies>(&declarations, &mut branch_body, None)?;
			Self::copy::<ExportRuntimes>(
				&declarations,
				&mut branch_body,
				None,
			)?;
			Self::copy::<DerivedFolders>(
				&declarations,
				&mut branch_body,
				None,
			)?;
			Self::copy::<Collections>(&declarations, &mut branch_body, None)?;
			Self::copy::<SchemaDefs>(&declarations, &mut branch_body, None)?;
			Self::copy::<Background>(&declarations, &mut branch_body, None)?;
			let branch_ref = writer
				.write(previous_branch, branch_body, &source.files, &default())
				.await?;

			let mut package_body = package_meta
				.with(&branch)?
				.with(&SourceBranch(branch_ref.clone()))?
				.with(&package)?
				.with(&entry_document)?;
			if !dependencies.0.is_empty() {
				package_body.insert(&dependencies)?;
			}
			Self::copy::<Exports>(&declarations, &mut package_body, None)?;
			Self::copy::<DerivedFolders>(
				&declarations,
				&mut package_body,
				None,
			)?;
			Self::copy::<Collections>(&declarations, &mut package_body, None)?;
			Self::copy::<SchemaDefs>(&declarations, &mut package_body, None)?;
			Self::copy::<Background>(&declarations, &mut package_body, None)?;
			if !missing.0.is_empty() {
				package_body.insert(&missing)?;
			}
			if !runtimes.0.is_empty() {
				package_body.insert(&runtimes)?;
			}
			if !entry_runtimes.0.is_empty() {
				package_body.insert(&entry_runtimes)?;
			}
			if let Some(store) = &entry_user_store {
				package_body.insert(store)?;
			}
			let type_schemas = Self::type_schemas(
				&types.read(),
				parsers.def_ids(),
				&documents,
			)?;
			if !type_schemas.0.is_empty() {
				package_body.insert(&type_schemas)?;
			}
			Self::copy::<RequireCfg>(&entry_record, &mut package_body, None)?;
			Self::copy::<EntrySecrets>(&entry_record, &mut package_body, None)?;
			if !warnings.is_empty() {
				package_body.insert(&CompileWarnings(warnings))?;
			}
			if !patched.kept.0.is_empty() {
				package_body.insert(&patched.kept)?;
			}
			let source_commit = Self::source_commit(&source.store).await;
			if let Some(commit) = &source_commit {
				package_body.insert(commit)?;
			}
			let package_ref = writer
				.write(
					previous_package,
					package_body,
					&package_files,
					&declarations
						.try_get::<BackedFolders>()?
						.unwrap_or_default()
						.backings(&package.name),
				)
				.await?;
			// what this directory now syncs as, kept where the source takes
			// the write, a read only one compiling without it
			let synced = SourceSync::synced_of(&source)?;
			if space.is_dry_run() {
				unkept.extend(sync.unkept(&synced).await?);
			} else {
				let recorded = match sync.record(&synced).await {
					Ok(()) => sync.clear_merged().await,
					err => err,
				};
				if let Err(err) = recorded {
					debug!("the sync state of `{entry}` was not kept: {err}");
				}
			}

			writer
				.report(
					package,
					self.branch.clone(),
					branch_ref,
					package_ref,
					source_commit,
					source.ignored,
					unkept,
					dependency_reports,
				)
				.xok()
		})
	}

	/// The pins committed at `path` in `store`, `None` where none are.
	async fn read_pins(
		store: &BlobStore,
		path: &FwdPath,
	) -> Result<Option<Dependencies>> {
		let Some(bytes) = store.try_get(path).await? else {
			return Ok(None);
		};
		MediaType::Json
			.deserialize::<EntityBody>(&bytes)?
			.get_typed::<Dependencies>()
			.map_err(|err| bevyhow!("the pins `{path}` do not read: {err}"))?
			.xsome()
			.xok()
	}

	/// The pins of `dependencies` its package commits: each release a version
	/// requirement resolved to, never a path dependency's.
	fn release_pins(dependencies: &Dependencies) -> Dependencies {
		Dependencies(
			dependencies
				.0
				.iter()
				.filter(|(_, dependency)| {
					dependency.path.is_none()
						&& dependency.resolved.as_ref().is_some_and(|pin| {
							pin.record.uri.collection()
								== &ReleaseRecord::COLLECTION
						})
				})
				.map(|(key, dependency)| (key.clone(), dependency.clone()))
				.collect(),
		)
	}

	/// Commit `pins` at `path`, leaving no file where there are none.
	async fn write_pins(
		store: &BlobStore,
		path: &FwdPath,
		pins: &Dependencies,
	) -> Result {
		if pins.0.is_empty() {
			return store.remove(path).await;
		}
		// each pin's address as the source it was resolved from
		let sources = pins.0.iter().filter_map(|(key, dependency)| {
			dependency.package.as_ref().map(|address| {
				ProvenanceSource::Value(ProvenanceValue::new(
					key.as_str(),
					address.to_string().as_bytes(),
				))
			})
		});
		let body = EntityBody::default()
			.with_typed(&Provenance::new(sources))?
			.with_typed(pins)?;
		let mut json = MediaType::Json
			.serialize_with_options(&body, SerializeOptions { pretty: true })?;
		json.push(b'\n');
		store.insert(path, json).await
	}

	/// The commit the package's directory is checked out at, where it is
	/// on this machine's filesystem and git answers; `None` anywhere else,
	/// the reason logged, since a package works with no version control.
	async fn source_commit(store: &BlobStore) -> Option<SourceCommit> {
		cfg_if! {
			if #[cfg(not(target_arch = "wasm32"))] {
				let dir = store.local_path(&FwdPath::default())?;
				git_ext::source_commit(&dir)
					.await
					.map_err(|reason| {
						debug!("compiling `{dir}` from no commit: {reason}")
					})
					.ok()
			} else {
				let _ = store;
				None
			}
		}
	}

	/// The package's declared runtimes, one writing no features given what
	/// its documents need, each with its crates expanded through the
	/// compiling binary's registration where it can be.
	fn runtimes(
		&self,
		declared: ExportRuntimes,
		needs: &BTreeSet<SmolStr>,
	) -> ExportRuntimes {
		let declared = declared
			.0
			.into_iter()
			.map(|runtime| runtime.with_derived_features(needs))
			.collect::<Vec<_>>()
			.xmap(ExportRuntimes);
		let Some(registration) = &self.registration else {
			return declared;
		};
		declared
			.0
			.into_iter()
			.map(|runtime| match runtime.clone().with_crates(registration) {
				Ok(expanded) => expanded,
				Err(err) => {
					debug!("unverified: {err}");
					runtime
				}
			})
			.collect::<Vec<_>>()
			.xmap(ExportRuntimes)
	}

	/// The browser runtime `chosen` names, among the package's own `runtimes`
	/// or those its dependency ships.
	///
	/// ## Errors
	/// Errors when a dependency's record does not read.
	fn runtime_of(
		chosen: &RuntimeRef,
		runtimes: &ExportRuntimes,
		resolved: &BTreeMap<PackageName, DependencyPackage>,
	) -> Result<Option<Runtime>> {
		let shipped = match &chosen.dependency {
			None => runtimes.clone(),
			Some(dependency) => resolved
				.get(dependency)
				.map(|dependency| {
					dependency.package.body().try_get::<ExportRuntimes>()
				})
				.transpose()?
				.flatten()
				.unwrap_or_default(),
		};
		shipped.get(&chosen.name, Platform::Browser).cloned().xok()
	}

	/// The runtime the entry runs on per platform: the first meeting
	/// `requires` among the package's own `runtimes`, then each dependency's
	/// in declaration order, those with
	/// [`runtime_priority`](Dependency::runtime_priority) first, a runtime
	/// with no crates taken unverified. A thin web runtime is the package's own
	/// alone: a dependency shipping one never makes its host's pages thin. A
	/// platform whose every runtime is known to fall short refuses the
	/// compile, naming what each leaves unmet, since a page would otherwise
	/// boot a binary its entry refuses.
	fn entry_runtimes(
		parsers: &DocParsers,
		entry_source: &DocumentSource,
		entry: &FwdPath,
		runtimes: &ExportRuntimes,
		resolved: &BTreeMap<PackageName, DependencyPackage>,
		requires: Option<&SmolStr>,
	) -> Result<EntryRuntimes> {
		let requirement = requires.map(|cfg| RequireCfg::new(cfg.clone()));
		// the dependencies in the order the entry declares them
		let mut declared = SceneMetaHoist::components::<Dependency>(
			&parsers.types().read(),
			parsers.def_ids(),
			entry_source.body(),
		)?
		.into_iter()
		.map(|(_, dependency)| (dependency.runtime_priority, dependency.key()))
		.collect::<Vec<_>>();
		declared.sort_by_key(|(priority, _)| !priority);
		let mut candidates = runtimes
			.0
			.iter()
			.map(|runtime| (None, runtime.clone()))
			.collect::<Vec<_>>();
		for (_, key) in declared {
			let key = key?;
			let Some(dependency) = resolved.get(&key) else {
				continue;
			};
			let shipped = dependency
				.package
				.body()
				.try_get::<ExportRuntimes>()?
				.unwrap_or_default();
			candidates.extend(
				shipped
					.0
					.into_iter()
					.filter(|runtime| {
						runtime.platform != Platform::ThinWebRuntime
					})
					.map(|runtime| (Some(key.clone()), runtime)),
			);
		}

		let mut chosen = EntryRuntimes::default();
		let mut refused = BTreeMap::<Platform, Vec<String>>::new();
		for (dependency, runtime) in candidates {
			if chosen.0.contains_key(&runtime.platform) {
				continue;
			}
			let unmet = match runtime.crates.is_empty() {
				true => Vec::new(),
				false => runtime.unmet(requirement.as_ref())?,
			};
			match unmet.is_empty() {
				true => {
					refused.remove(&runtime.platform);
					chosen.0.insert(runtime.platform, RuntimeRef {
						dependency,
						name: runtime.name,
					});
				}
				false => {
					let named = match &dependency {
						Some(dependency) => {
							format!("`{dependency}`'s `{}`", runtime.name)
						}
						None => format!("`{}`", runtime.name),
					};
					refused
						.entry(runtime.platform)
						.or_default()
						.push(format!("{named} lacks {}", unmet.join(", ")));
				}
			}
		}
		if let Some((platform, reasons)) = refused.into_iter().next() {
			let err = bevyhow!(
				"no `{platform}` runtime meets the entry's requirement `{}`: {}",
				requires.map(SmolStr::as_str).unwrap_or_default(),
				reasons.join("; ")
			);
			return Err(CompiledDocument::place_declaration::<Runtime>(
				parsers,
				entry_source,
				entry,
				|runtime| runtime.platform == platform,
				err,
			));
		}
		chosen.xok()
	}

	/// The path dependency `key` at `path` relative to the package at `folder`
	/// of `directory`, compiled into its own space first and read from it,
	/// pinned to the package record it compiled to.
	async fn path_dependency(
		&self,
		directory: &BlobStore,
		folder: &FwdPath,
		key: &PackageName,
		path: &SmolPath,
		visiting: &[PackageEntry],
	) -> Result<DependencyPackage> {
		let (dependency_directory, dependency_folder) =
			directory.package_at(folder, path).map_err(|err| {
				bevyhow!(
					"the dependency `{key}` at `{path}` is in another \
					 source directory, which this one cannot reach: {err}"
				)
			})?;
		let dependency_entry = Self::find_entry(
			&dependency_directory,
			&dependency_folder,
			&self.parsers,
		)
		.await?;
		let report = self
			.compile_package(
				dependency_directory,
				dependency_entry,
				visiting.to_vec(),
			)
			.await?;
		let name = report.package.name.clone();
		let loader = PackageLoader::new(self.space_of(name.as_str())?)
			.with_directory(self.directory.clone());
		let package = loader
			.read(&name, &PackageVariant::Branch(report.branch.clone()))
			.await?;
		let names = package.exported_names()?;
		DependencyPackage {
			pin: ResolvedDependency {
				did: self.authority().clone(),
				version: report.package.version.clone(),
				record: report.package_record.clone(),
			},
			loader,
			package,
			names,
			report: Some(report),
		}
		.xok()
	}

	/// The dependency `key` by address alone, resolved to its pin, the one
	/// `previous` held kept where it still stands unless this compile
	/// [updates](Self::with_update), then read from the repo the pin names.
	async fn address_dependency(
		&self,
		key: &PackageName,
		dependency: &Dependency,
		previous: Option<&Dependency>,
	) -> Result<DependencyPackage> {
		let Some(address) = &dependency.package else {
			bevybail!("a dependency names a `package`, a `path` or both");
		};
		let resolver = self.resolver();
		let kept = match previous
			.filter(|previous| {
				!self.update && previous.package == dependency.package
			})
			.and_then(|previous| previous.resolved.as_ref())
		{
			Some(pin) => resolver.check(address, pin).await?,
			None => None,
		};
		let pin = match kept {
			Some(pin) => pin,
			None => resolver.resolve(address).await?,
		};
		let pinned = Dependency {
			resolved: Some(pin.clone()),
			..dependency.clone()
		};
		let (loader, package) = PackageLoader::new(self.pds.clone())
			.with_directory(self.directory.clone())
			.dependency(key, &pinned)
			.await?;
		let names = package.exported_names()?;
		DependencyPackage {
			pin,
			loader,
			package,
			names,
			report: None,
		}
		.xok()
	}

	/// Read what this package's `documents` name of each dependency in
	/// `resolved` into `scenes`: the load set of each file, the dependency's
	/// own for a document, and each document's scene record for the props
	/// check and the package meta, read from the dependency's repo and verified, never its body.
	/// A record is entered under the name this package gives it, its schema
	/// naming another of the dependency's documents under a name no file of
	/// this package can take (`.<prefix>/<path>`), one of the dependency's
	/// own dependencies being any value, which its own compile checked.
	pub(super) async fn dependency_scenes(
		&self,
		documents: &[Arc<CompiledDocument>],
		namespace: &Namespace,
		resolved: &BTreeMap<PackageName, DependencyPackage>,
		scenes: &mut SceneSet,
	) -> Result {
		let mut named = BTreeSet::new();
		for document in documents {
			for path in SceneSet::named_documents(&document.record)? {
				if let Some((key, name)) = namespace.dependency_of(&path) {
					named.insert((path, key, name));
				}
			}
		}
		// each named file's set, and its record where it is a document
		let mut queue = Vec::new();
		for (path, key, name) in named {
			let dependency = &resolved[&key];
			// a served document is named as it was written, its extension maybe
			// left off
			let completed = dependency.names.completions(&name);
			let Some(file) = dependency.names.get(&name).or_else(|| {
				match completed.as_slice() {
					[found] => dependency.names.get(found),
					_ => None,
				}
			}) else {
				continue;
			};
			match dependency.package.is_document(file) {
				true => {
					scenes.dependency_sets.insert(
						path.clone(),
						dependency.package.load_set(file)?.clone(),
					);
					queue.push((path, key, file.clone()));
				}
				false => {
					if let Some(blob) = dependency.package.files().blob(file) {
						scenes.dependency_sets.insert(path, LoadSet {
							blobs: vec![blob.cid.clone()],
							..default()
						});
					}
				}
			}
		}
		let hidden = |key: &PackageName, file: &FwdPath| {
			FwdPath::new(format!(".{key}/{file}"))
		};
		// each dependency's package record, shared by its documents in reach
		let packages = resolved
			.iter()
			.map(|(key, dependency)| {
				(key.clone(), Arc::new(dependency.package.body().clone()))
			})
			.collect::<BTreeMap<_, _>>();
		while let Some((hidden_path, key, file)) = queue.pop() {
			if scenes.records.contains_key(&hidden_path) {
				continue;
			}
			let dependency = &resolved[&key];
			let scene = dependency
				.package
				.files()
				.scene(&file)
				.expect("only a document is queued");
			let found = dependency
				.loader
				.pds()
				.get_record(&SceneRecord::COLLECTION, &scene.record.rkey())
				.await?
				.filter(|found| {
					found.cid == scene.record.cid
						&& found.value.cid() == found.cid
				})
				.ok_or_else(|| {
					bevyhow!(
						"the dependency `{key}`'s scene of `{file}` does not \
						 read as {}",
						scene.record.cid
					)
				})?;
			let mut record = EntityBodyRecord::try_from(found.value)?;
			record.remove(&Imports::DEF);
			if let Some(mut schema) = record.try_get::<DocumentSchema>()? {
				for named in schema.schema.documents_mut() {
					let ValueSchema::Ref(SchemaRef::Document(target)) = named
					else {
						continue;
					};
					match target
						.fwd_path()
						.ok()
						.filter(|target| dependency.package.is_document(target))
					{
						Some(target) => {
							let hidden_path = hidden(&key, &target)?;
							*named = ValueSchema::Ref(SchemaRef::Document(
								DocPath::from(hidden_path.clone()),
							));
							queue.push((hidden_path, key.clone(), target));
						}
						None => *named = ValueSchema::Any,
					}
				}
				record.insert(&schema)?;
			}
			scenes.dependencies.insert(
				hidden_path.clone(),
				DependencyDocument {
					file,
					package: packages[&key].clone(),
				},
			);
			scenes.records.insert(hidden_path, record);
		}
		Ok(())
	}

	/// A resolver of addresses for the account this compiles into.
	pub fn resolver(&self) -> PackageResolver {
		PackageResolver::new(
			self.parsers.clone(),
			self.pds.clone(),
			self.directory.clone(),
		)
	}

	/// A releaser of what this compiles as its own account, reading other
	/// accounts as it does.
	pub fn releaser(&self) -> PackageReleaser {
		self.releaser_of(self.pds.clone())
	}

	/// A releaser of what this compiles as `account`, whose package it is:
	/// a group's session, where this compiles as its member.
	pub fn releaser_of(&self, account: Pds) -> PackageReleaser {
		PackageReleaser::new(self.parsers.clone(), account)
			.with_directory(self.directory.clone())
	}

	/// A loader of the package `name`'s space this compiles into, fetching
	/// through `cache` and reading dependencies through this compile's
	/// directory: what a runtime links the package it compiled through.
	pub fn loader(
		&self,
		name: &str,
		cache: BlobCache,
	) -> Result<PackageLoader> {
		PackageLoader::new(self.space_of(name)?)
			.with_cache(cache)
			.with_directory(self.directory.clone())
			.xok()
	}

	/// Compile every document of `source`, the package of `package_entry`,
	/// reusing each this compiler compiled before from the same source whose
	/// references resolve alike, and keeping only those compiled this time.
	/// One that fails is stood in for by what `last` holds of it.
	async fn compile_documents(
		&self,
		package_entry: &PackageEntry,
		source: &PackageSource,
		entry_path: &FwdPath,
		last: &LastCompiled<'_>,
	) -> Result<DocumentSet> {
		let LastCompiled {
			parsers, namespace, ..
		} = last;
		let declared = parsers.def_ids().declared();
		let previous = self
			.compiled
			.lock()
			.unwrap()
			.documents
			.get(package_entry)
			.filter(|held| held.declared == *declared)
			.cloned();
		let mut documents = DocumentSet::default();
		let mut kept = HashMap::default();
		for (path, blob) in source.files.blobs() {
			if !parsers.reads(&blob.mime_type) || source.runtimes.contains(path)
			{
				continue;
			}
			let id = (path.clone(), blob.cid.clone());
			if let Some(document) = previous
				.as_ref()
				.and_then(|held| held.documents.get(&id))
				.filter(|document| document.stands_in(namespace))
			{
				kept.insert(id, document.clone());
				documents.insert(document.clone());
				continue;
			}
			let bytes = MediaBytes::new(
				blob.mime_type.clone(),
				source.read_file(path, blob).await?,
			);
			match CompiledDocument::compile(parsers, namespace, path, &bytes) {
				Ok(document) => {
					let document = Arc::new(document);
					kept.insert(id, document.clone());
					documents.insert(document);
				}
				// the entry declares the package, so nothing serves without it
				Err(err) if path == entry_path => return Err(err),
				// a machine too small for a document says nothing of the
				// package, so no record holds its refusal
				Err(err) if DocumentTooLarge::of(&err).is_some() => {
					return Err(err);
				}
				// a failed document is never cached, so the next compile
				// raises it again until it is fixed
				Err(err) => {
					let is_draft = DraftDocuments::is_written(parsers, &bytes);
					documents
						.fail(last, path, &err.to_string(), is_draft)
						.await?;
				}
			}
		}
		self.compiled.lock().unwrap().documents.insert(
			package_entry.clone(),
			Arc::new(PackageDocuments {
				declared: declared.clone(),
				documents: kept,
			}),
		);
		documents.xok()
	}

	/// The digest of every type the package's own documents hold, as this
	/// binary reflects it.
	fn type_schemas(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		documents: &[Arc<CompiledDocument>],
	) -> Result<TypeSchemas> {
		let mut schemas = TypeSchemas::default();
		for def in documents.iter().flat_map(|document| &document.types) {
			if schemas.0.contains_key(def) {
				continue;
			}
			if let Some(registration) = def_ids.registration(registry, def)? {
				schemas.insert(def.clone(), registration.type_info())?;
			}
		}
		schemas.xok()
	}

	/// The feature each type and attribute the package's own documents hold
	/// needs of the binary running them.
	fn needs(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		documents: &[Arc<CompiledDocument>],
	) -> Result<BTreeSet<SmolStr>> {
		let mut needs = documents
			.iter()
			.flat_map(|document| &document.attributes)
			.filter_map(|name| {
				ReflectAttributeFeatures::feature_of(registry, name)
			})
			.map(SmolStr::new_static)
			.collect::<BTreeSet<_>>();
		for def in documents.iter().flat_map(|document| &document.types) {
			if let Some(registration) = def_ids.registration(registry, def)? {
				needs.extend(
					ReflectCargoFeature::feature_of(
						registry,
						registration.type_id(),
					)
					.map(SmolStr::new_static),
				);
			}
		}
		// a beet script calling more than a field-setter reaches the record verbs
		if documents
			.iter()
			.any(|document| document.scripts_need_records)
		{
			needs.insert(SmolStr::new_static("records"));
		}
		needs.xok()
	}

	/// Copy `T` from `from` into `into` where it holds one, else `fallback`.
	fn copy<T: LexiconDef + Serialize + DeserializeOwned>(
		from: &EntityBodyRecord,
		into: &mut EntityBodyRecord,
		fallback: Option<&T>,
	) -> Result {
		match from.try_get::<T>()?.as_ref().or(fallback) {
			Some(value) => into.insert(value),
			None => Ok(()),
		}
	}

	/// The entry of the package in `folder` of `source`: its one document named
	/// [`ENTRY_STEM`](Self::ENTRY_STEM).
	async fn find_entry(
		source: &BlobStore,
		folder: &FwdPath,
		parsers: &DocParsers,
	) -> Result<FwdPath> {
		match Self::entries_in(source, folder, parsers).await?.as_slice() {
			[entry] => entry.clone().xok(),
			[] => bevybail!(
				"`{folder}` holds no entry: a package's entry is its `{}` \
				 document, ie `{}.bsx`",
				Self::ENTRY_STEM,
				Self::ENTRY_STEM
			),
			many => bevybail!(
				"`{folder}` holds {} entries, {}: a package has one",
				many.len(),
				many.iter()
					.map(|path| format!("`{path}`"))
					.collect::<Vec<_>>()
					.join(" and ")
			),
		}
	}

	/// Every entry document directly in `folder`.
	async fn entries_in(
		source: &BlobStore,
		folder: &FwdPath,
		parsers: &DocParsers,
	) -> Result<Vec<FwdPath>> {
		source
			.list_folder(folder)
			.await?
			.files
			.iter()
			.map(|file| folder.try_join(file.as_str()))
			.collect::<Result<Vec<_>>>()?
			.into_iter()
			.filter(|path| PackageSource::is_entry(path, parsers))
			.collect::<Vec<_>>()
			.xok()
	}
}

/// A package's entry with the source directory it is read from, since every
/// checkout's entry is its own `main.bsx`: what tells one package compiled
/// from another, and a path dependency cycle.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PackageEntry {
	/// The store's root and subfolder, ie `fs:/home/me/beet_linux/`.
	directory: SmolStr,
	/// The entry within it.
	entry: FwdPath,
}

impl PackageEntry {
	fn new(directory: &BlobStore, entry: &FwdPath) -> Self {
		Self {
			directory: format!(
				"{}/{}",
				directory.root_key(),
				directory.subfolder()
			)
			.into(),
			entry: entry.clone(),
		}
	}

	/// The entry, prefixed by its source directory where that is not `first`,
	/// the compile's own.
	fn describe(&self, first: &SmolStr) -> String {
		match &self.directory == first {
			true => format!("`{}`", self.entry),
			false => format!("`{}` in `{}`", self.entry, self.directory),
		}
	}
}

/// One dependency as a compile reads it: its pin, its package read through
/// the loader of the repo the pin names, and what it exports.
pub(super) struct DependencyPackage {
	pin: ResolvedDependency,
	loader: PackageLoader,
	pub(super) package: LoadedPackage,
	pub(super) names: ExportedNames,
	/// Its own compile, for a path dependency.
	report: Option<CompileReport>,
}

/// One member's branch of a package, as [`PackageCompiler::branches`] lists
/// it.
#[derive(Debug, Clone, PartialEq)]
pub struct MemberBranch {
	/// The member whose repo within the package's space holds it.
	pub author: Did,
	/// The package and the branch's name.
	pub branch: Branch,
	/// Its branch record.
	pub record: StrongRef,
}

/// A package's content references, each file's bytes staying in its store: a
/// document is read whole as it compiles, any other file is only hashed and
/// copied.
pub(super) struct PackageSource {
	store: BlobStore,
	pub(super) files: FileIndex,
	/// The files the branch holds as Automerge, by path: the cid of the file
	/// as the source holds it and the document holding it, which
	/// [`files`](Self::files) names in its place.
	held: HashMap<FwdPath, (Cid, Bytes)>,
	/// The declared runtimes' builds, files that are never documents.
	runtimes: BTreeSet<FwdPath>,
	/// The files packaged though the ignores leave them out, a declared
	/// runtime's build and what a derivation made, sorted.
	ignored: Vec<FwdPath>,
}

impl PackageSource {
	/// Indexes the package's files, each named by reading it through once and
	/// never held, or as `known`, the last index's, where it has not changed
	/// since, answering what this one knows too. Walks one folder at a time so
	/// nothing outside the package is read:
	///
	/// - never a hidden path (a dot file or folder, `.git`, `.beet`'s
	///   compiled form, an `.env`, an editor's settings), the machine's;
	/// - never a top level [`EXCLUDED`](PackageCompiler::EXCLUDED) folder,
	///   nor a path the entry's [`PackageIgnore`] leaves out: its
	///   `gitignore`, the workspace's `.gitignore` by default, then its own
	///   `paths`, which win;
	/// - never a folder holding a manifest of its own, an entry (a second
	///   entry is a package, compiled on its own or as a
	///   path dependency) or a `Cargo.toml` (a crate, cargo's to build).
	///
	/// Each of `runtimes`, a declared runtime's build, is a file wherever it
	/// was built, whatever the ignores say, and never a document. Each of
	/// `derived`, a manifest a declared derivation wrote or a file it lists,
	/// is a file wherever it exists too, whatever the ignores say.
	async fn index(
		known: &KnownBlobRefs,
		store: BlobStore,
		parsers: &DocParsers,
		ignore: &PackageIgnore,
		runtimes: Vec<FwdPath>,
		derived: Vec<FwdPath>,
	) -> Result<(Self, KnownBlobRefs)> {
		let mut named = KnownBlobRefs::default();
		let mut files = BTreeMap::<FwdPath, BlobRef>::new();
		let gitignore = Self::gitignore(&store, ignore)?;
		let paths = GitIgnore::parse(&ignore.paths.join("\n"));
		let ignores = |path: &FwdPath, is_folder: bool| {
			paths
				.decide(path.as_str(), is_folder)
				.or_else(|| gitignore.decide(path.as_str(), is_folder))
				.unwrap_or(false)
		};
		let mut folders = vec![FwdPath::default()];
		while let Some(folder) = folders.pop() {
			let listed = store.list_folder(&folder).await?;
			// a folder below the root holding a manifest is another package
			if !folder.is_empty()
				&& listed.files.iter().any(|file| {
					file == Self::CARGO_MANIFEST
						|| folder
							.try_join(file.as_str())
							.is_ok_and(|path| Self::is_entry(&path, parsers))
				}) {
				continue;
			}
			let included = listed
				.files
				.iter()
				.filter(|file| !file.starts_with('.'))
				.map(|file| folder.try_join(file.as_str()))
				.collect::<Result<Vec<_>>>()?
				.into_iter()
				.filter(|path| !ignores(path, false))
				.collect::<Vec<_>>();
			for folder_name in listed.folders.iter().filter(|name| {
				!name.starts_with('.')
					&& !(folder.is_empty()
						&& PackageCompiler::EXCLUDED.contains(&name.as_str()))
			}) {
				let child = folder.try_join(folder_name.as_str())?;
				if !ignores(&child, true) {
					folders.push(child);
				}
			}
			for path in included {
				let blob =
					Self::blob_ref(&mut named, known, &store, &path).await?;
				files.insert(path, blob);
			}
		}
		let mut ignored = Vec::new();
		for path in runtimes.iter().chain(&derived) {
			if !files.contains_key(path) && store.exists(path).await? {
				ignored.push(path.clone());
				let blob =
					Self::blob_ref(&mut named, known, &store, path).await?;
				files.insert(path.clone(), blob);
			}
		}
		ignored.sort();
		let source = Self {
			store,
			files: files.into_iter().collect(),
			held: default(),
			runtimes: runtimes.into_iter().collect(),
			ignored,
		};
		(source, named).xok()
	}

	/// The reference the file at `path` in `store` hashes to, put in `named`
	/// ([`KnownBlobRefs::name`]), refusing with [`SourceMoved`] one written
	/// while it was read.
	async fn blob_ref(
		named: &mut KnownBlobRefs,
		known: &KnownBlobRefs,
		store: &BlobStore,
		path: &FwdPath,
	) -> Result<BlobRef> {
		match named.name(known, store, path).await {
			Err(err) if BlobAltered::of(&err).is_some() => {
				Err(SourceMoved { path: path.clone() }.into())
			}
			named => named,
		}
	}

	/// Hold the file at `path`, whose cid in the source is `file`, as the
	/// Automerge `document`, which its files then name.
	pub(super) fn hold(&mut self, path: FwdPath, file: Cid, document: Bytes) {
		self.files.0.insert(
			path.clone(),
			PackageFile::new(BlobRef::of(&document, MediaType::Automerge)),
		);
		self.held.insert(path, (file, document));
	}

	/// The source's cid of the file at `path` and the document holding
	/// it, where the branch holds it as Automerge.
	pub(super) fn held(&self, path: &FwdPath) -> Option<(&Cid, &Bytes)> {
		self.held.get(path).map(|(file, document)| (file, document))
	}

	/// The ignore file `ignore` names, in the workspace or else in the
	/// package's own checkout, ie a path dependency's beside this one, read
	/// where `store` has a directory beneath the file's, its patterns matched
	/// as the file sees the package's paths; none where the source has no such
	/// directory (memory, a bucket, an http mount) or the file is missing.
	fn gitignore(
		store: &BlobStore,
		ignore: &PackageIgnore,
	) -> Result<GitIgnore> {
		cfg_if! {
			if #[cfg(feature = "std")] {
				let Some(base) = store.base_dir() else {
					return GitIgnore::default().xok();
				};
				let package = base.join(store.subfolder().as_str());
				let roots = AbsPath::workspace_root()
					.xsome()
					.into_iter()
					.chain(Self::checkout_root(&package)?);
				for root in roots {
					let file = root.join(ignore.gitignore.to_string());
					let Some(prefix) =
						file.parent().and_then(|dir| package.strip_prefix(&dir))
					else {
						continue;
					};
					if fs_ext::exists(&file)? {
						return String::from_utf8_lossy(&fs_ext::read(&file)?)
							.xmap(|text| GitIgnore::parse(&text))
							.with_prefix(prefix)
							.xok();
					}
				}
				GitIgnore::default().xok()
			} else {
				let _ = (store, ignore);
				GitIgnore::default().xok()
			}
		}
	}

	/// The nearest directory at or above `package` holding a `.git`, a
	/// worktree's file included.
	#[cfg(feature = "std")]
	fn checkout_root(package: &AbsPath) -> Result<Option<AbsPath>> {
		let mut next = Some(package.clone());
		while let Some(dir) = next {
			if fs_ext::exists(dir.join(".git"))? {
				return Some(dir).xok();
			}
			next = dir.parent();
		}
		None.xok()
	}

	/// The manifest marking a folder as a crate of its own.
	const CARGO_MANIFEST: &'static str = "Cargo.toml";

	/// Whether `path` names an entry: a document whose stem is
	/// [`PackageCompiler::ENTRY_STEM`].
	fn is_entry(path: &FwdPath, parsers: &DocParsers) -> bool {
		path.file_stem() == Some(PackageCompiler::ENTRY_STEM)
			&& path
				.media_type()
				.is_some_and(|media_type| parsers.reads(&media_type))
	}

	/// Whether `path` names a document of a type `parsers` reads.
	fn is_entry_like(path: &FwdPath, parsers: &DocParsers) -> bool {
		path.media_type()
			.is_some_and(|media_type| parsers.reads(&media_type))
	}

	/// Reads a file again without mixing a changed source into this compile,
	/// a held file as the document holding it.
	pub(super) async fn read_file(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
	) -> Result<Bytes> {
		let bytes = match self.held.get(path) {
			Some((_, document)) => document.clone(),
			None => self.store.get(path).await?,
		};
		Self::check_bytes(path, blob, &bytes)?;
		bytes.xok()
	}

	/// Upload the file at `path`, indexed as `blob`, into `space`, read from
	/// the source as it is sent, or the document holding it.
	///
	/// ## Errors
	/// Errors with [`SourceMoved`] where the file is no longer the one
	/// indexed.
	pub(super) async fn upload(
		&self,
		space: &Pds,
		path: &FwdPath,
		blob: &BlobRef,
	) -> Result<BlobRef> {
		if let Some((_, document)) = self.held.get(path) {
			return space
				.upload_file(path, document.clone(), blob.mime_type.clone())
				.await;
		}
		let file =
			BlobSource::new(self.store.clone(), path.clone(), BlobStat {
				size: blob.size,
				md5: None,
			})
			.with_cid(blob.cid.clone());
		let err = match space.upload_blob_from(file, blob).await {
			Ok(uploaded) => return Ok(uploaded),
			Err(err) => err,
		};
		// however the transfer failed, a file written beneath it is why
		let moved = match self.store.cid(path).await {
			Ok(cid) => cid.as_ref() != Some(&blob.cid),
			Err(err) => BlobAltered::of(&err).is_some(),
		};
		match moved {
			true => Err(SourceMoved { path: path.clone() }.into()),
			false => Err(err),
		}
	}

	fn check_bytes(path: &FwdPath, blob: &BlobRef, bytes: &[u8]) -> Result {
		if blob.size != bytes.len() as u64 || blob.cid != Cid::raw(bytes) {
			return Err(SourceMoved { path: path.clone() }.into());
		}
		Ok(())
	}
}

/// A source file changed while its package compiled, so the compile refused
/// rather than mix two versions of the package.
#[derive(Debug, thiserror::Error)]
#[error(
	"`{path}` changed while compiling its package, retry the compile: a file \
	 written all the while, ie a log, is kept outside the package"
)]
pub struct SourceMoved {
	/// The file that changed.
	pub path: FwdPath,
}

impl SourceMoved {
	/// The file `result` refused over, when it refused for this.
	pub fn of<T>(result: &Result<T>) -> Option<&FwdPath> {
		result
			.as_ref()
			.err()
			.and_then(|err| err.downcast_ref::<Self>())
			.map(|moved| &moved.path)
	}
}

#[cfg(all(test, feature = "bsx"))]
pub(super) mod test {
	use super::CompiledPackages;
	use super::PackageEntry;
	use super::PackageSource;
	use crate::prelude::*;
	use alloc::collections::BTreeMap;
	use alloc::sync::Arc;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use bevy::ecs::lifecycle::HookContext;
	use bevy::ecs::world::DeferredWorld;
	use bytes::Bytes;
	use core::sync::atomic::AtomicBool;
	use core::sync::atomic::Ordering;

	/// A plugin's route, hoisted onto its scene and gathered into the package
	/// record's table.
	#[derive(
		Debug,
		Default,
		Clone,
		PartialEq,
		Component,
		Reflect,
		LexiconDef,
		Serialize,
		Deserialize,
	)]
	#[lexicon_def(lexicon = "com.example.router")]
	#[reflect(
		Component,
		Default,
		LexiconDef,
		SceneMeta,
		PackageMeta,
		Serialize,
		Deserialize
	)]
	struct Route {
		path: SmolStr,
	}

	impl SceneMeta for Route {
		fn apply(cx: &mut SceneMetaContext) -> Result {
			let route = cx.get::<Self>()?.clone();
			cx.insert_meta(route);
			Ok(())
		}
	}

	impl PackageMeta for Route {
		fn apply(cx: &mut PackageMetaContext) -> Result {
			let routes = cx
				.carrying::<Self>()?
				.into_iter()
				.map(|(document, route)| (route.path, document.clone()))
				.collect::<Vec<_>>();
			cx.meta_mut::<RouteTable>().0.extend(routes);
			Ok(())
		}
	}

	/// The package's routes, every page's.
	#[derive(
		Debug,
		Default,
		Clone,
		PartialEq,
		Component,
		Reflect,
		LexiconDef,
		Serialize,
		Deserialize,
	)]
	#[lexicon_def(lexicon = "com.example.router")]
	#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
	struct RouteTable(BTreeMap<SmolStr, FwdPath>);

	/// Keeps a typed row table, hoisting its collection.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default, SceneMeta)]
	struct KeepsScores;

	impl SceneMeta for KeepsScores {
		fn apply(cx: &mut SceneMetaContext) -> Result {
			Collections::hoist(
				cx,
				CollectionDecl::table(
					nsid!("com.example.score"),
					RecordKeyKind::Tid,
					ValueSchema::of::<Provenance>(),
				),
			)
		}
	}

	static FIRED: AtomicBool = AtomicBool::new(false);

	/// Fires as it lands, which a compile must never let it do.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default)]
	#[component(on_add = fire)]
	struct Fires;

	fn fire(_world: DeferredWorld, _cx: HookContext) {
		FIRED.store(true, Ordering::SeqCst);
	}

	/// A world reading every format, with the test plugin's types.
	pub(in crate::compile) fn world() -> World {
		let world = ScenePlugin.into_world();
		{
			let mut registry = world.resource::<AppTypeRegistry>().write();
			registry.register::<RequireCfg>();
			registry.register::<Route>();
			registry.register::<RouteTable>();
			registry.register::<Fires>();
			registry.register::<KeepsScores>();
			registry.register::<CallOnReady>();
			// a store's list, which `SceneStorePlugin` registers
			registry.register::<RecordRows>();
			// the stores an entry keeps its users' records in, which
			// `StorePlugin` registers
			registry.register::<IndexedDbStore>();
			registry.register::<JsonTableStore>();
			registry.register::<UserTableStore>();
			// the account every name an entry declares is under
			registry.register::<AtprotoAccount>();
			registry.register::<AtprotoIdentity>();
		}
		world
	}

	/// A source directory holding `files`.
	pub(in crate::compile) async fn source(
		files: &[(&str, &str)],
	) -> BlobStore {
		let source = BlobStore::temp();
		for (path, text) in files {
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		source
	}

	/// A compiler over `source`'s own PDS, with the test plugin's types.
	pub(in crate::compile) fn compiler(source: &BlobStore) -> PackageCompiler {
		PackageCompiler::new(
			DocParsers::of(&world()),
			PackageLoader::local_pds(source),
		)
	}

	pub(in crate::compile) async fn compile(
		source: &BlobStore,
	) -> Result<CompileReport> {
		compiler(source)
			.compile(source, &fwd_path!("todos/main.bsx"))
			.await
	}

	/// Every file of `store` and its bytes, in path order.
	pub(in crate::compile) async fn snapshot(
		store: &BlobStore,
	) -> Vec<(FwdPath, Vec<u8>)> {
		let mut files = store
			.get_all()
			.await
			.unwrap()
			.into_iter()
			.map(|(path, bytes)| (path, bytes.to_vec()))
			.collect::<Vec<_>>();
		files.sort();
		files
	}

	pub(in crate::compile) fn space(source: &BlobStore, name: &str) -> Pds {
		PackageLoader::local_pds(source)
			.package_space(name)
			.unwrap()
	}

	pub(in crate::compile) async fn package_record(
		source: &BlobStore,
		rkey: &str,
	) -> PackageRecord {
		space(source, "todos")
			.get::<PackageRecord>(&Rkey::parse(rkey).unwrap())
			.await
			.unwrap()
			.unwrap()
			.value
	}

	/// Every file of `package`, compiled into the `todos` space of `source`.
	pub(in crate::compile) async fn files_of(
		source: &BlobStore,
		package: &PackageRecord,
	) -> FileIndex {
		FolderStore::new(space(source, "todos"))
			.files_of(package.body())
			.await
			.unwrap()
	}

	pub(in crate::compile) async fn scene(
		source: &BlobStore,
		report: &CompileReport,
		path: &str,
	) -> SceneRecord {
		let package =
			package_record(source, report.package_record.uri.rkey().as_str())
				.await;
		let files = files_of(source, &package).await;
		let scene = files.scene(&FwdPath::new(path).unwrap()).unwrap();
		space(source, "todos")
			.get::<SceneRecord>(&scene.record.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
	}

	/// The scene body a scene record keys, read back from its blob.
	async fn body(source: &BlobStore, scene: &SceneRecord) -> SceneBody {
		let blob = scene.body().get::<BlobRef>().unwrap();
		let bytes = source
			.get(
				&FwdPath::new(format!(
					".beet/pds/space/self/org.beet.space.package/todos/self/blobs/{}",
					blob.cid
				))
				.unwrap(),
			)
			.await
			.unwrap();
		Cid::raw(&bytes).xpect_eq(blob.cid.clone());
		MediaType::Postcard
			.deserialize::<SceneBody>(&bytes)
			.unwrap()
	}

	const MAIN: &str = r#"<Package name="todos" version="0.1.0">
	<Export name="." path="widgets/Card.bsx"/>
</Package>
<main {Route{path:"/"}}>
	<Instance document="./widgets/Card" props={title:"One"}/>
	<Instance document="pages/About.bsx" {LoadRoot}/>
</main>"#;
	/// A path dependency's entry, exporting its card.
	pub(in crate::compile) const WIDGETS: &str = r#"<Package name="widgets" version="0.2.0">
	<Export name="Card.bsx" path="Card.bsx"/>
</Package>"#;

	const CARD: &str = r#"<StringField name="title"/>
<U32Field name="count" default=3/>
<RequireCfg cfg="feature:web"/>
<section><h2>{$prop:title}</h2></section>"#;

	async fn todos() -> BlobStore {
		source(&[
			("todos/main.bsx", MAIN),
			("todos/widgets/Card.bsx", CARD),
			(
				"todos/pages/About.bsx",
				r#"<p {Route{path:"/about"}}>about</p>"#,
			),
			("todos/logo.png", "png"),
		])
		.await
	}

	#[beet_core::test]
	async fn indexes_source_files_without_retaining_their_bytes() {
		let store = BlobStore::temp();
		let path = fwd_path!("asset.bin");
		let original: Arc<[u8]> = Arc::from(b"first".as_slice());
		store
			.insert(&path, Bytes::from_owner(original.clone()))
			.await
			.unwrap();
		let (index, _) = PackageSource::index(
			&default(),
			store.clone(),
			&DocParsers::of(&world()),
			&PackageIgnore::default(),
			default(),
			default(),
		)
		.await
		.unwrap();
		let blob = index.files.blob(&path).unwrap();
		index
			.read_file(&path, blob)
			.await
			.unwrap()
			.xpect_eq("first".as_bytes());

		store.insert(&path, "later").await.unwrap();
		Arc::strong_count(&original).xpect_eq(1);
		index
			.read_file(&path, blob)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`asset.bin` changed while compiling");
		// nor is it uploaded under the name it was indexed by
		let space = Pds::temp();
		let refused = index.upload(&space, &path, blob).await;
		SourceMoved::of(&refused).unwrap().xpect_eq(path.clone());
		space.list_blobs().await.unwrap().xpect_empty();
		// a refusal of the repo's own is still its own
		store.insert(&path, "first").await.unwrap();
		let small = EmulatorPds::new(space.did().clone(), BlobStore::temp())
			.with_blob_limit(1)
			.xmap(Pds::new);
		let refused = index.upload(&small, &path, blob).await;
		refused.is_err().xpect_true();
		SourceMoved::of(&refused).xpect_none();
	}

	/// A file that is no document is read by range as it is named and sent,
	/// never whole.
	#[beet_core::test]
	async fn an_opaque_file_is_never_read_whole() {
		let counting = CountingBlobStore::new(InMemoryBlobStore::new());
		let source = BlobStore::new(counting.clone());
		let entry = fwd_path!("todos/main.bsx");
		source
			.insert(&entry, r#"<Package name="todos" version="0.1.0"/>"#)
			.await
			.unwrap();
		let device = BlobStore::temp();
		let whole_reads = async || {
			let before = counting.calls(BlobOp::Get);
			compiler(&device).compile(&source, &entry).await.unwrap();
			counting.calls(BlobOp::Get) - before
		};
		// the first compile has no last sync to read
		whole_reads().await;
		let without = whole_reads().await;
		for index in 0..3 {
			source
				.insert(
					&FwdPath::new(format!("todos/film{index}.bin")).unwrap(),
					vec![index as u8; 2 * Body::MAX_BUFFER_SIZE],
				)
				.await
				.unwrap();
		}
		whole_reads().await.xpect_eq(without);
	}

	/// Compiling again after an edit reads the edited file and the few every
	/// compile does, ie its entry, as many for a package of forty files as for
	/// one of four, the files beside it named as they last were.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn an_edit_reads_the_file_it_changed() {
		let reads_of = async |files: usize| {
			let dir = TempDir::new().unwrap();
			let counting =
				CountingBlobStore::new(FsStore::new(dir.path().clone()));
			let source = BlobStore::new(counting.clone());
			let entry = fwd_path!("main.bsx");
			let page = fwd_path!("page0.bsx");
			source
				.insert(&entry, r#"<Package name="todos" version="0.1.0"/>"#)
				.await
				.unwrap();
			for idx in 0..files {
				for (path, text) in [
					(format!("page{idx}.bsx"), format!("<p>{idx}</p>")),
					(format!("song{idx}.bin"), format!("la {idx}")),
				] {
					let path = FwdPath::new(path).unwrap();
					source.insert(&path, text).await.unwrap();
				}
			}
			// a file is known once it is at rest
			let last = dir.path().join(format!("song{}.bin", files - 1));
			while !fs_ext::FileMark::of(&last).unwrap().is_settled() {
				time_ext::sleep_millis(50).await;
			}
			let device = BlobStore::temp();
			let compiler = compiler(&device);
			let compile = async || {
				let reads = || {
					counting.calls(BlobOp::Get)
						+ counting.calls(BlobOp::GetRange)
				};
				let before = reads();
				compiler.compile(&source, &entry).await.unwrap();
				reads() - before
			};
			compile().await.xpect_greater_than(files);
			let unchanged = compile().await;
			source.insert(&page, "<p>edited</p>").await.unwrap();
			(unchanged, compile().await)
		};
		// together, since each waits for its files to come to rest
		let reads = async_ext::join_all([reads_of(2), reads_of(20)]).await;
		let few = reads[0];
		reads[1].xpect_eq(few);
		few.1.xpect_greater_than(few.0);
	}

	/// A folder of entries, each compiled as a package of them all, so one
	/// keeping a typed row table sits beside every other's entry.
	#[beet_core::test]
	async fn a_typed_table_beside_the_entry_compiles() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"/>"#,
			),
			("todos/scores.bsx", "<main {KeepsScores}/>"),
		])
		.await;
		compile(&source).await.unwrap();
		package_record(&source, "todos:main")
			.await
			.body()
			.try_get::<Collections>()
			.unwrap()
			.xpect_none();
	}

	/// A typed row table of a document the entry instances is the package's,
	/// however deep, so its store is granted it at run time.
	#[beet_core::test]
	async fn a_typed_table_the_entry_instances_is_gathered() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"/><Instance document="./Board"/>"#,
			),
			(
				"todos/Board.bsx",
				r#"<section><Instance document="./Scores"/></section>"#,
			),
			("todos/Scores.bsx", "<main {KeepsScores}/>"),
		])
		.await;
		compile(&source).await.unwrap();
		package_record(&source, "todos:main")
			.await
			.body()
			.get::<Collections>()
			.unwrap()
			.get(&nsid!("com.example.score"))
			.xpect_some();
	}

	#[beet_core::test]
	async fn compiles_twice_byte_identical() {
		let source = todos().await;
		let first = compile(&source).await.unwrap();
		// three scenes, and the branch and package records, each with three
		// folders
		first.written.len().xpect_eq(11);
		// four files and three scene bodies
		first.uploaded.len().xpect_eq(7);
		first
			.package_record
			.uri
			.to_string()
			.xpect_eq("at:space/did:web:localhost/org.beet.space.package/todos/did:web:localhost/org.beet.package/todos:main");
		let before = snapshot(&source).await;
		let second = compile(&source).await.unwrap();
		second.is_unchanged().xpect_true();
		second.package_record.xpect_eq(first.package_record);
		snapshot(&source).await.xpect_eq(before);
	}

	/// Runtimes launched together on a source never compiled all compile it
	/// at once, and one whose branch record another wrote between its read
	/// and its write compiles again and lands. Its write waits at a gate
	/// until the other has landed, so the race is the case, every run. Found
	/// by the root `beetmania` suite's parallel tests over a cold
	/// `.beet/pds/`.
	#[beet_core::test]
	async fn concurrent_cold_compiles_all_land() {
		let source = todos().await;
		let entry = fwd_path!("todos/main.bsx");
		let pds = PackageLoader::local_pds(&source);
		let (gated, gate) = pds.gated(BranchRecord::COLLECTION);
		let parsers = DocParsers::of(&world());
		let other = async {
			gate.arrived().await;
			let landed = PackageCompiler::new(parsers.clone(), pds.clone())
				.compile(&source, &entry)
				.await;
			gate.open();
			landed
		};
		let (held, other) = beet_core::exports::futures_lite::future::zip(
			PackageCompiler::new(parsers.clone(), gated)
				.compile_current(&source, &entry),
			other,
		)
		.await;
		let other = other.unwrap();
		let held = held.unwrap();
		held.is_unchanged().xpect_true();
		held.branch_record.xpect_eq(other.branch_record);
	}

	/// A compile lets no other process write the package from its first read
	/// to its last write, and a prune from what it lists to what it deletes.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn a_compile_and_a_prune_are_written_alone() {
		let dir = TempDir::new().unwrap();
		let source = BlobStore::new(FsStore::new(dir.path().clone()));
		let entry = fwd_path!("main.bsx");
		let parsers = DocParsers::of(&world());
		let (pds, _lock) = PackageLoader::shared_pds(&source).await.unwrap();
		// another process is another open file, which the kernel tells apart
		let is_held = || {
			std::fs::File::open(dir.path().join(".beet/pds.lock"))
				.unwrap()
				.try_lock()
				.is_err()
		};
		let write = async |text: &str| {
			source.insert(&entry, text.to_string()).await.unwrap();
		};

		write("<p>one</p>").await;
		let (gated, gate) = pds.gated(BranchRecord::COLLECTION);
		let compiler = PackageCompiler::new(parsers.clone(), gated);
		let (compiled, _) = beet_core::exports::futures_lite::future::zip(
			compiler.compile(&source, &entry),
			async {
				gate.arrived().await;
				is_held().xpect_true();
				gate.open();
			},
		)
		.await;
		let name = compiled.unwrap().package.name;
		is_held().xpect_false();

		write("<p>two</p>").await;
		PackageCompiler::new(parsers.clone(), pds.clone())
			.compile(&source, &entry)
			.await
			.unwrap();
		let (gated, gate) = pds.gated(FolderRecord::COLLECTION);
		let releaser = PackageReleaser::new(parsers, gated);
		let (pruned, _) = beet_core::exports::futures_lite::future::zip(
			releaser.prune(&name, 0),
			async {
				gate.arrived().await;
				is_held().xpect_true();
				gate.open();
			},
		)
		.await;
		pruned.unwrap().folders.is_empty().xpect_false();
		is_held().xpect_false();
	}

	/// A file and a scene over the server's limit are both named, and nothing
	/// of the package is sent, though its other files fit.
	#[beet_core::test]
	async fn sends_nothing_where_a_file_is_over_the_limit() {
		let source = todos().await;
		source
			.insert(&fwd_path!("todos/film.mp4"), vec![0; 4001])
			.await
			.unwrap();
		source
			.insert(
				&fwd_path!("todos/pages/Long.bsx"),
				format!("<p>{}</p>", "a".repeat(3990)),
			)
			.await
			.unwrap();
		let root = BlobStore::temp();
		let did = Did::parse(EmulatorPds::TEST_DID).unwrap();
		let pds =
			Pds::new(EmulatorPds::new(did, root.clone()).with_blob_limit(4000));
		let refusal = PackageCompiler::new(DocParsers::of(&world()), pds)
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await
			.unwrap_err()
			.to_string();
		refusal
			.xpect_contains("takes a blob of up to 4000 bytes")
			.xpect_contains("`film.mp4` is 4001 bytes")
			.xpect_contains("`scene of pages/Long.bsx` is ")
			.xnot()
			.xpect_contains("logo.png");
		root.list()
			.await
			.unwrap()
			.into_iter()
			.filter(|path| path.as_str().contains("blob"))
			.count()
			.xpect_eq(0);
	}

	/// A compile whose uploads another retired before it named them compiles
	/// again: the other lands the same sources, then an edit of them, and
	/// prunes the first version with its blobs.
	#[beet_core::test]
	async fn a_compile_outlives_its_blobs_retired() {
		let source = todos().await;
		let entry = fwd_path!("todos/main.bsx");
		let pds = PackageLoader::local_pds(&source);
		let (gated, gate) = pds.gated(FolderRecord::COLLECTION);
		let parsers = DocParsers::of(&world());
		let other = async {
			gate.arrived().await;
			let compiler = PackageCompiler::new(parsers.clone(), pds.clone());
			let first = compiler.compile(&source, &entry).await.unwrap();
			source
				.insert(
					&fwd_path!("todos/pages/About.bsx"),
					r#"<p {Route{path:"/about"}}>later</p>"#.to_string(),
				)
				.await
				.unwrap();
			let landed = compiler.compile(&source, &entry).await;
			PackageReleaser::new(parsers.clone(), pds.clone())
				.prune(&first.package.name, 0)
				.await
				.unwrap()
				.folders
				.is_empty()
				.xpect_false();
			gate.open();
			landed
		};
		let (held, other) = beet_core::exports::futures_lite::future::zip(
			PackageCompiler::new(parsers.clone(), gated)
				.compile_current(&source, &entry),
			other,
		)
		.await;
		held.unwrap()
			.branch_record
			.xpect_eq(other.unwrap().branch_record);
	}

	#[beet_core::test]
	async fn writes_the_package_record() {
		let source = todos().await;
		let report = compile(&source).await.unwrap();
		let package = package_record(&source, "todos:main").await;
		let body = package.body();
		body.get::<Package>()
			.unwrap()
			.version
			.to_string()
			.xpect_eq("0.1.0");
		body.get::<Exports>().unwrap().0[&SmolStr::new(".")]
			.xpect_eq(SmolStr::new("widgets/Card.bsx"));
		let files = files_of(&source, &package).await;
		files.0.len().xpect_eq(4);
		files
			.scenes()
			.map(|(path, _)| path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["main.bsx", "pages/About.bsx", "widgets/Card.bsx"]);
		body.get::<SourceBranch>()
			.unwrap()
			.0
			.xpect_eq(report.branch_record.clone());
		// a plugin's package meta, gathered from every scene
		body.get::<RouteTable>()
			.unwrap()
			.0
			.xpect_eq(BTreeMap::from([
				("/".into(), fwd_path!("main.bsx")),
				("/about".into(), fwd_path!("pages/About.bsx")),
			]));
		// the entry's set stops at the lazy page, and carries the card's
		// requirement
		let card = scene(&source, &report, "widgets/Card.bsx").await;
		let main = scene(&source, &report, "main.bsx").await;
		let set = files.load_set(&fwd_path!("main.bsx")).unwrap();
		set.scenes.xpect_eq(vec![
			main.body().get::<BlobRef>().unwrap().cid,
			card.body().get::<BlobRef>().unwrap().cid,
		]);
		set.requires.clone().xpect_eq(Some("feature:web".into()));
		files
			.load_set(&fwd_path!("pages/About.bsx"))
			.unwrap()
			.requires
			.clone()
			.xpect_none();
	}

	/// A scene compiled from an Automerge document records the heads it was
	/// compiled at, a scene of any other format none.
	#[cfg(feature = "automerge")]
	#[beet_core::test]
	async fn records_the_heads_of_an_automerge_scene() {
		let source = todos().await;
		let bytes = MediaBytes::serialize(
			MediaType::Automerge,
			&value!({ "title": "beets" }),
		)
		.unwrap();
		source
			.insert(&fwd_path!("todos/notes.automerge"), bytes.to_vec())
			.await
			.unwrap();
		compile(&source).await.unwrap();
		let files =
			files_of(&source, &package_record(&source, "todos:main").await)
				.await;
		files
			.scene(&fwd_path!("notes.automerge"))
			.unwrap()
			.heads
			.clone()
			.xpect_eq(automerge_ext::heads(&bytes).unwrap());
		files
			.scene(&fwd_path!("main.bsx"))
			.unwrap()
			.heads
			.is_empty()
			.xpect_true();
	}

	/// The record names the shape of each type its scenes hold, so a binary
	/// built from other source is known not to read them before it is asked.
	#[beet_core::test]
	async fn records_the_schema_of_each_type() {
		let source = todos().await;
		compile(&source).await.unwrap();
		let schemas = package_record(&source, "todos:main")
			.await
			.body()
			.get::<TypeSchemas>()
			.unwrap();
		schemas.0[&Route::DEF].xpect_eq(
			TypeSchemas::digest(<Route as bevy::reflect::Typed>::type_info())
				.unwrap(),
		);
		schemas.0.contains_key(&Package::DEF).xpect_true();
	}

	#[beet_core::test]
	async fn hoists_scene_meta() {
		let source = todos().await;
		let report = compile(&source).await.unwrap();
		let main = scene(&source, &report, "main.bsx").await;
		main.body()
			.get::<Route>()
			.unwrap()
			.path
			.as_str()
			.xpect_eq("/");
		main.body()
			.get::<Package>()
			.unwrap()
			.name
			.as_str()
			.xpect_eq("todos");
		let imports = main.body().get::<Imports>().unwrap();
		imports.0[&fwd_path!("widgets/Card.bsx")].xpect_eq(ImportEdge {
			kind: ImportKind::Eager,
			instance: true,
			rendered: true,
			held: false,
		});
		imports.0[&fwd_path!("pages/About.bsx")]
			.kind
			.xpect_eq(ImportKind::Lazy);
		let card = scene(&source, &report, "widgets/Card.bsx").await;
		let ValueSchema::Struct(props) =
			card.body().get::<DocumentSchema>().unwrap().schema
		else {
			panic!("named fields fold into a struct");
		};
		props.fields[0].key.as_str().xpect_eq("title");
		props.fields[0]
			.schema
			.xpect_eq(ValueSchema::String(default()));
		props.fields[1].key.as_str().xpect_eq("count");
		props.fields[1]
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Default(Value::Uint(3))));
		card.body()
			.get::<RequireCfg>()
			.unwrap()
			.cfg
			.as_str()
			.xpect_eq("feature:web");
	}

	/// A document's slots are on its record, each once, one inside a
	/// `<template>` being that template's own.
	#[beet_core::test]
	async fn hoists_the_slots_of_a_document() {
		let source = source(&[
			("todos/main.bsx", MAIN),
			(
				"todos/widgets/Card.bsx",
				r#"<StringField name="title"/><slot name="footer"/><slot/><slot/>
<template><slot name="row"/></template>"#,
			),
			("todos/pages/About.bsx", "<p>about</p>"),
			("todos/logo.png", "png"),
		])
		.await;
		let report = compile(&source).await.unwrap();
		scene(&source, &report, "widgets/Card.bsx")
			.await
			.body()
			.get::<Slots>()
			.unwrap()
			.0
			.xpect_eq(vec![SmolStr::new("default"), SmolStr::new("footer")]);
		scene(&source, &report, "pages/About.bsx")
			.await
			.body()
			.try_get::<Slots>()
			.unwrap()
			.xpect_none();
	}

	/// A reference is written package absolute with its extension in the
	/// scene body, so a record only ever holds a full path.
	#[beet_core::test]
	async fn resolves_references_in_the_body() {
		let source = todos().await;
		let report = compile(&source).await.unwrap();
		let main = scene(&source, &report, "main.bsx").await;
		let documents = body(&source, &main)
			.await
			.entities
			.values()
			.filter_map(|entity| {
				entity
					.iter()
					.find(|(name, _)| *name == DefId::of::<Instance>().as_str())
					.and_then(|(_, instance)| {
						instance.as_map().ok()?.get("document").ok().cloned()
					})
					.map(|document| document.as_str().unwrap().to_string())
			})
			.collect::<Vec<_>>();
		documents.xpect_eq(vec!["widgets/Card.bsx", "pages/About.bsx"]);
	}

	/// How many times a [`Counted`] has been hoisted, ie its document lowered.
	static LOWERED: core::sync::atomic::AtomicUsize =
		core::sync::atomic::AtomicUsize::new(0);

	/// Counts each lowering of the document declaring it.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default, SceneMeta)]
	struct Counted;

	impl SceneMeta for Counted {
		fn apply(_cx: &mut SceneMetaContext) -> Result {
			LOWERED.fetch_add(1, Ordering::SeqCst);
			Ok(())
		}
	}

	/// A compiler compiling again lowers the edited document alone, a file
	/// added lowers nothing more, and a reference answered differently
	/// lowers the document holding it.
	#[beet_core::test]
	async fn relowers_the_edited_document_alone() {
		let source = source(&[
			("main.bsx", "<main/>"),
			("a.bsx", "<a {Counted}/>"),
			("b.bsx", r#"<b {Counted}><Instance document="card"/></b>"#),
			("card.bsx", "<div/>"),
		])
		.await;
		let world = world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Counted>();
		let compiler = PackageCompiler::new(
			DocParsers::of(&world),
			PackageLoader::local_pds(&source),
		);
		let lowered = || LOWERED.load(Ordering::SeqCst);
		let entry = fwd_path!("main.bsx");
		let start = lowered();
		compiler.compile(&source, &entry).await.unwrap();
		(lowered() - start).xpect_eq(2);
		source
			.insert(&fwd_path!("a.bsx"), "<a {Counted}>edited</a>")
			.await
			.unwrap();
		compiler.compile(&source, &entry).await.unwrap();
		(lowered() - start).xpect_eq(3);
		source.insert(&fwd_path!("c.txt"), "new").await.unwrap();
		compiler.compile(&source, &entry).await.unwrap();
		(lowered() - start).xpect_eq(3);
		// `card` now names the markdown
		source.remove(&fwd_path!("card.bsx")).await.unwrap();
		source
			.insert(&fwd_path!("card.md"), "# Card")
			.await
			.unwrap();
		compiler.compile(&source, &entry).await.unwrap();
		(lowered() - start).xpect_eq(4);
	}

	/// A package declaring `Harvest`, its `yield` of `kind`, and a document of
	/// one that weighs `harvest`.
	async fn harvest(kind: &str, harvest: &str) -> BlobStore {
		source(&[
			(
				"todos/main.bsx",
				&format!(
					r#"<main><DynamicComponent name="org.beetmania.farm#harvest" schema='{{"type":"object","properties":{{"yield":{{"type":"{kind}"}}}},"required":["yield"]}}'/></main>"#
				),
			),
			(
				"todos/a.md",
				&format!("+++\n[Harvest]\nyield = {harvest}\n+++\n\nBeets."),
			),
		])
		.await
	}

	/// The `Harvest` the package record holds of `a.md`, or why it holds none.
	async fn harvested(source: &BlobStore) -> Result<Value, String> {
		let package = package_record(source, "todos:main").await;
		if let Some(warning) = package
			.body()
			.try_get::<CompileWarnings>()
			.unwrap()
			.and_then(|warnings| warnings.0.into_iter().next())
		{
			return Err(warning.to_string());
		}
		let files = files_of(source, &package).await;
		files.scene(&fwd_path!("a.md")).unwrap().meta
			["org.beetmania.farm#harvest"]
			.clone()
			.xok()
	}

	/// A type the entry declares by its schema alone is frontmatter like any,
	/// on the package record under its def id, and one its schema refuses fails
	/// its document.
	#[beet_core::test]
	async fn compiles_a_declared_type() {
		let source = harvest("integer", "3").await;
		compile(&source).await.unwrap();
		harvested(&source)
			.await
			.xpect_eq(Ok(value!({ "yield": 3 })));
		let source = harvest("integer", "\"plenty\"").await;
		compile(&source).await.unwrap();
		harvested(&source)
			.await
			.unwrap_err()
			.xpect_contains("a.md")
			.xpect_contains("Harvest");
	}

	/// The declaration is what a document was read against, so one changed
	/// reads it again though its own source did not move.
	#[beet_core::test]
	async fn a_redeclared_type_reads_its_documents_again() {
		let source = harvest("integer", "3").await;
		let compiler = compiler(&source);
		let entry = fwd_path!("todos/main.bsx");
		compiler.compile(&source, &entry).await.unwrap();
		harvested(&source).await.unwrap();
		let redeclared = harvest("array", "3").await.get(&entry).await.unwrap();
		source.insert(&entry, redeclared).await.unwrap();
		compiler.compile(&source, &entry).await.unwrap();
		harvested(&source).await.unwrap_err();
	}

	/// A name a document could not tell from another type's is refused at its
	/// declaration.
	#[beet_core::test]
	async fn refuses_a_declared_type_another_is_named_as() {
		for (name, reason) in [
			("org.beetmania.farm#route", "already names another type"),
			("org.beetmania.farm", "a def id with a fragment"),
		] {
			let source = source(&[(
				"todos/main.bsx",
				&format!(
					r#"<main><DynamicComponent name="{name}" schema='{{"type":"object"}}'/></main>"#
				),
			)])
			.await;
			compile(&source)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(reason)
				.xpect_contains("main.bsx:1");
		}
	}

	#[beet_core::test]
	async fn one_changed_document_changes_one_scene() {
		let source = todos().await;
		let first = compile(&source).await.unwrap();
		source
			.insert(
				&fwd_path!("todos/widgets/Card.bsx"),
				format!("{CARD}<footer/>"),
			)
			.await
			.unwrap();
		let second = compile(&source).await.unwrap();
		// the card's scene, and the branch and package records, each with the
		// folder holding the card and the root above it
		second.written.len().xpect_eq(7);
		// the card's source and its new body
		second.uploaded.len().xpect_eq(2);
		second
			.written
			.iter()
			.filter(|written| {
				written.uri.collection() == &SceneRecord::COLLECTION
			})
			.count()
			.xpect_eq(1);
		second
			.package_record
			.cid
			.xpect_not_eq(first.package_record.cid);
	}

	#[beet_core::test]
	async fn two_branches_two_package_records() {
		let source = todos().await;
		let main = compile(&source).await.unwrap();
		let dev = compiler(&source)
			.with_branch(BranchName::parse("dev").unwrap())
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await
			.unwrap();
		dev.package_record.uri.rkey().as_str().xpect_eq("todos:dev");
		// one version, two branches, no collision, the scenes shared
		package_record(&source, "todos:main").await;
		package_record(&source, "todos:dev").await;
		dev.written
			.iter()
			.filter(|written| {
				written.uri.collection() == &SceneRecord::COLLECTION
			})
			.count()
			.xpect_eq(0);
		dev.package_record.xpect_not_eq(main.package_record);
	}

	#[beet_core::test]
	async fn stale_once_its_branch_moves() {
		let source = todos().await;
		compile(&source).await.unwrap();
		let branch =
			Branch::new(PackageName::parse("todos").unwrap(), BranchName::MAIN);
		let compiler = compiler(&source);
		compiler.is_stale(&branch).await.unwrap().xpect_false();
		// a runtime with no compiler writes the branch: its files move on
		let space = space(&source, "todos");
		BlobStore::new(PdsStore::new(
			space,
			branch.package.clone(),
			PackageVariant::Branch(branch.name.clone()),
		))
		.remove(&fwd_path!("logo.png"))
		.await
		.unwrap();
		compiler.is_stale(&branch).await.unwrap().xpect_true();
		compile(&source).await.unwrap();
		compiler.is_stale(&branch).await.unwrap().xpect_false();
	}

	/// A space is its own root: the public repo holds nothing a compile
	/// wrote, its blobs included.
	#[beet_core::test]
	async fn writes_the_space_alone() {
		let source = todos().await;
		compile(&source).await.unwrap();
		let paths = snapshot(&source)
			.await
			.into_iter()
			.map(|(path, _)| path.to_string())
			.filter(|path| path.starts_with(".beet/pds/"))
			.collect::<Vec<_>>();
		paths.is_empty().xpect_false();
		for path in paths {
			path.xpect_starts_with(
				".beet/pds/space/self/org.beet.space.package/todos/",
			);
		}
	}

	/// The skeleton holds only what takes part in compilation, so no other
	/// component's hook runs: a `CallOnReady` never fires.
	#[beet_core::test]
	async fn runs_no_runtime_behavior() {
		let source = source(&[(
			"todos/main.bsx",
			r#"<div {CallOnReady}><Fires/></div>"#,
		)])
		.await;
		compile(&source).await.unwrap();
		FIRED.load(Ordering::SeqCst).xpect_false();
		// the same document fires once it is built
		let mut world = world();
		BsxParser::spawn(&mut world, r#"<div {CallOnReady}><Fires/></div>"#)
			.unwrap();
		FIRED.load(Ordering::SeqCst).xpect_true();
	}

	/// Every child of `Package` hoists onto the entry's scene, the branch
	/// record and the package record.
	#[beet_core::test]
	async fn hoists_the_package_declaration() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0">
	<Dependency path="../widgets"/>
	<Import name="." from="widgets"/>
	<Runtime name="web" platform="browser"/>
	<Export name="." path="main.bsx"/>
</Package>"#,
			),
			("widgets/main.bsx", WIDGETS),
			("widgets/Card.bsx", CARD),
		])
		.await;
		compile(&source).await.unwrap();
		let package = package_record(&source, "todos:main").await;
		let body = package.body();
		body.get::<Package>()
			.unwrap()
			.imports
			.xpect_eq(vec![Import {
				name: ".".into(),
				from: PackageName::parse("widgets").unwrap(),
			}]);
		let runtimes = body.get::<ExportRuntimes>().unwrap();
		runtimes.0.len().xpect_eq(1);
		runtimes.0[0].platform.xpect_eq(Platform::Browser);
		let branch = space(&source, "todos")
			.get::<BranchRecord>(&Rkey::parse("todos:main").unwrap())
			.await
			.unwrap()
			.unwrap()
			.value;
		branch.body().get::<Exports>().unwrap().0.len().xpect_eq(1);
		branch
			.body()
			.get::<Package>()
			.unwrap()
			.imports
			.len()
			.xpect_eq(1);
	}

	#[beet_core::test]
	async fn refuses_a_declaration_outside_its_package() {
		compile_err(&[(
			"todos/main.bsx",
			r#"<Export name="." path="main.bsx"/>"#,
		)])
		.await
		.xpect_contains("`Export` is a child of `Package`");
	}

	#[beet_core::test]
	async fn compiles_an_implicit_package() {
		let source = source(&[("my-site/main.bsx", "<p>hi</p>")]).await;
		let report = compiler(&source)
			.compile(&source, &fwd_path!("my-site/main.bsx"))
			.await
			.unwrap();
		report.package.name.as_str().xpect_eq("my-site");
		report.package.version.xpect_eq(Version::IMPLICIT);
	}

	/// A declaration naming no version compiles at the implicit one, as a
	/// folder declaring nothing does, rather than failing to reflect.
	#[beet_core::test]
	async fn compiles_a_declaration_naming_no_version() {
		let source = source(&[(
			"todos/main.bsx",
			r#"<Package name="todos"/><p>hi</p>"#,
		)])
		.await;
		let report = compile(&source).await.unwrap();
		report.package.name.as_str().xpect_eq("todos");
		report.package.version.xpect_eq(Version::IMPLICIT);
	}

	/// A deeper entry is a package of its own, declared or not, as is a
	/// crate; a hidden path is the machine's, and what the entry's
	/// `<PackageIgnore>` names no part of it: none is listed.
	#[beet_core::test]
	async fn lists_only_what_the_package_holds() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<PackageIgnore paths=["fixtures/", "*.log", "!kept.log"]/><p>hi</p>"#,
			),
			(
				"todos/inner/main.bsx",
				r#"<Package name="inner" version="0.1.0"/>"#,
			),
			("todos/inner/page.bsx", "<p>inner</p>"),
			("todos/plain/main.bsx", "<p>plain</p>"),
			("todos/crate/Cargo.toml", "[package]"),
			("todos/crate/README.md", "# a crate"),
			("todos/.env", "SECRET=1"),
			("todos/.agents/notes.md", "# notes"),
			("todos/fixtures/broken.bsx", "<p"),
			("todos/run.log", "ran"),
			("todos/kept.log", "kept"),
		])
		.await;
		let report = compile(&source).await.unwrap();
		files_of(&source, &package_record(&source, "todos:main").await)
			.await
			.0
			.into_keys()
			.map(|path| path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["kept.log".to_string(), "main.bsx".to_string()]);
		report.dependencies.xpect_empty();
	}

	/// The rows a package keeps in its own folder are no file of it, in a
	/// folder or a database, whatever the entry says of ignoring.
	#[beet_core::test]
	async fn leaves_the_rows_out() {
		let dir = TempDir::new_ws().unwrap();
		let folder = dir.join("todos").into_ws_path().unwrap();
		let write = |path: &str, text: &str| {
			fs_ext::write(dir.join("todos").join(path), text).unwrap();
		};
		write("page.bsx", "<p>hi</p>");
		write("data/@root.json", "{}");
		write("data/rows.db", "rows");
		write("data/rows.db-wal", "rows");
		write("kept/note.json", "{}");
		let store = BlobStore::new(FsStore::new((*dir).clone()));
		let files = async |stores: &str| -> Result<Vec<String>> {
			write("main.bsx", stores);
			compile(&store).await?;
			files_of(&store, &package_record(&store, "todos:main").await)
				.await
				.0
				.into_keys()
				.map(|path| path.to_string())
				.collect::<Vec<_>>()
				.xok()
		};
		let json = "(JsonTableStore, PackageTableStore)";
		files(&format!(r#"<FsStore path="{folder}/data" {{{json}}}/>"#))
			.await
			.unwrap()
			.xpect_eq(vec!["kept/note.json", "main.bsx", "page.bsx"]);
		files(&format!(
			r#"<SqliteStore path="{folder}/data/rows.db" {{PackageTableStore}}/>"#
		))
		.await
		.unwrap()
		.xpect_eq(vec![
			"data/@root.json",
			"kept/note.json",
			"main.bsx",
			"page.bsx",
		]);
		// among the package's own files there is no telling them apart
		files(&format!(r#"<FsStore path="{folder}" {{{json}}}/>"#))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("among its own files");
	}

	/// The secrets document an entry declares is no file of its package,
	/// sealed or not, while a same-named file elsewhere is.
	///
	/// REGRESSION: a publish copies a release whole into the public repo, and
	/// `site/secrets.toml` was a file of the site's.
	#[beet_core::test]
	async fn leaves_the_secrets_document_out() {
		let source = source(&[
			("todos/main.bsx", "<Secrets/><p>hi</p>"),
			("todos/secrets.toml", "sealed"),
			("todos/notes/secrets.toml", "example = 1"),
		])
		.await;
		compile(&source).await.unwrap();
		files_of(&source, &package_record(&source, "todos:main").await)
			.await
			.0
			.into_keys()
			.map(|path| path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"main.bsx".to_string(),
				"notes/secrets.toml".to_string(),
			]);
	}

	/// The workspace's ignore file reaches a package beneath its directory,
	/// its patterns matched as the file sees the package's paths, and an
	/// entry names another.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn reads_the_workspace_ignore_file() {
		let dir = TempDir::new_ws().unwrap();
		let package = dir.join("site");
		for (path, text) in [
			(
				".gitignore",
				"site/dist\nsite/drafts/*\n!site/drafts/kept.md\n",
			),
			("site/routes/index.md", "# home"),
			("site/dist/built.html", "<p/>"),
			("site/drafts/draft.md", "# draft"),
			("site/drafts/kept.md", "# kept"),
		] {
			fs_ext::write(dir.join(path), text).unwrap();
		}
		let ignore_file =
			dir.join(".gitignore").into_ws_path().unwrap().to_string();
		fs_ext::write(
			package.join("main.bsx"),
			format!(r#"<PackageIgnore gitignore="{ignore_file}"/><p/>"#),
		)
		.unwrap();
		let store = BlobStore::new(FsStore::new(package));
		compiler(&store)
			.compile(&store, &fwd_path!("main.bsx"))
			.await
			.unwrap();
		FolderStore::new(space(&store, "site"))
			.read(
				&PackageRecord::COLLECTION,
				&Rkey::parse("site:main").unwrap(),
			)
			.await
			.unwrap()
			.unwrap()
			.tree
			.files
			.0
			.into_keys()
			.map(|path| path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"drafts/kept.md".to_string(),
				"main.bsx".to_string(),
				"routes/index.md".to_string(),
			]);
	}

	/// A package in a checkout outside the workspace, as a path dependency
	/// beside it is, reads that checkout's own ignore file.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn reads_its_own_checkouts_ignore_file() {
		let dir = TempDir::new().unwrap();
		for (path, text) in [
			(".git/HEAD", "ref: refs/heads/main"),
			(".gitignore", "/todos/out/\n"),
			("todos/main.bsx", "<p/>"),
			("todos/routes/index.md", "# home"),
			("todos/out/report.html", "<p/>"),
		] {
			fs_ext::write(dir.join(path), text).unwrap();
		}
		let store = BlobStore::new(FsStore::new((*dir).clone()));
		compile(&store).await.unwrap();
		files_of(&store, &package_record(&store, "todos:main").await)
			.await
			.0
			.into_keys()
			.map(|path| path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"main.bsx".to_string(),
				"routes/index.md".to_string(),
			]);
	}

	#[beet_core::test]
	async fn compiles_a_path_dependency() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>
<Instance document="widgets/Card.bsx" props={title:"x"}/>"#,
			),
			("widgets/main.bsx", WIDGETS),
			("widgets/Card.bsx", CARD),
		])
		.await;
		let report = compile(&source).await.unwrap();
		report.dependencies.len().xpect_eq(1);
		let dependency = &report.dependencies[0];
		dependency.package.name.as_str().xpect_eq("widgets");
		let package = package_record(&source, "todos:main").await;
		let resolved = package.body().get::<Dependencies>().unwrap().0
			[&PackageName::parse("widgets").unwrap()]
			.resolved
			.clone()
			.unwrap();
		resolved.version.to_string().xpect_eq("0.2.0");
		resolved.record.xpect_eq(dependency.package_record.clone());
		// the dependency's card is in the entry's set
		files_of(&source, &package)
			.await
			.load_set(&fwd_path!("main.bsx"))
			.unwrap()
			.scenes
			.len()
			.xpect_eq(2);
	}

	/// A path dependency in another checkout is a source directory of its own,
	/// the filesystem re-rooted above this one, its entry `main.bsx` as this
	/// package's is, never mistaken for a cycle.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn compiles_a_dependency_in_another_checkout() {
		let dir = TempDir::new_ws().unwrap();
		for (path, text) in [
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>
<Instance document="widgets/Card.bsx" props={title:"x"}/>"#,
			),
			("widgets/main.bsx", WIDGETS),
			("widgets/Card.bsx", CARD),
		] {
			fs_ext::write(dir.join(path), text).unwrap();
		}
		let store = BlobStore::new(FsStore::new(dir.join("todos")));
		let report = compiler(&store)
			.compile(&store, &fwd_path!("main.bsx"))
			.await
			.unwrap();
		report.dependencies.len().xpect_eq(1);
		report.dependencies[0]
			.package
			.name
			.as_str()
			.xpect_eq("widgets");
		files_of(&store, &package_record(&store, "todos:main").await)
			.await
			.load_set(&fwd_path!("main.bsx"))
			.unwrap()
			.scenes
			.len()
			.xpect_eq(2);
	}

	/// A store with no parent universe holds no other checkout.
	#[beet_core::test]
	async fn refuses_another_checkout_in_a_bucket() {
		let source = source(&[(
			"todos/main.bsx",
			r#"<Package name="todos" version="0.1.0"><Dependency path="../../widgets"/></Package>"#,
		)])
		.await;
		compile(&source)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("in another source directory");
	}

	/// The compiling binary's registration: `web_ui` enabling `web`, which
	/// enables `scene`, and `tui` alone.
	fn registration() -> CrateRegistration {
		CrateRegistration::new("app", Version::parse("0.1.0").unwrap())
			.with_graph(&[
				("default", &["tui"]),
				("scene", &[]),
				("tui", &[]),
				("web", &["scene"]),
				("web_ui", &["web"]),
			])
			.with_skip_prefix()
	}

	/// Compile `files`' `todos` package, its runtimes expanded through
	/// [`registration`].
	pub(in crate::compile) async fn compile_registered(
		files: &[(&str, &str)],
	) -> Result<(BlobStore, PackageRecord)> {
		let source = source(files).await;
		compiler(&source)
			.with_registration(Some(registration()))
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await?;
		let package = package_record(&source, "todos:main").await;
		(source, package).xok()
	}

	/// A browser runtime `name` declared at `features`.
	fn runtime(name: &str, features: &str) -> String {
		format!(
			r#"<Runtime name="{name}" platform="browser" features=["{features}"]/>"#
		)
	}

	/// REGRESSION: a tab serving a package from its source fetched the whole
	/// native server binary to hash it, and refused to boot without it. Then
	/// every compile made under wasm left it out, a release's among them.
	#[beet_core::test]
	async fn a_compile_run_in_a_browser_leaves_native_builds_out() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0">
	<Runtime name="web" platform="browser"/>
	<Runtime name="server" platform="linux-x64"/>
</Package>"#,
			),
			("todos/runtime/web/browser/main.wasm", "wasm"),
			("todos/runtime/web/browser/main.js", "js"),
			("todos/runtime/server/linux-x64/main", "server"),
			("todos/runtime/server/linux-x64/main.tar.gz", "packed"),
		])
		.await;
		let entry = fwd_path!("todos/main.bsx");
		let server = fwd_path!("runtime/server/linux-x64/main");
		let to_release = compiler(&source);
		let to_run = SourceCompile::new(
			compiler(&source),
			source.clone(),
			entry.clone(),
			BlobCache::new(BlobStore::temp()),
		)
		.compiler;
		for (compiler, ships_server) in [
			(to_release.clone(), true),
			(to_run, Platform::host() != Some(Platform::Browser)),
			(
				to_release.clone().with_runs_on(Some(Platform::LinuxX64)),
				true,
			),
			(to_release.with_runs_on(Some(Platform::Browser)), false),
		] {
			compiler.compile(&source, &entry).await.unwrap();
			let package = package_record(&source, "todos:main").await;
			package
				.body()
				.try_get::<CompileWarnings>()
				.unwrap()
				.xpect_none();
			let files = files_of(&source, &package).await;
			files.0.contains_key(&server).xpect_eq(ships_server);
			files
				.0
				.contains_key(&fwd_path!("runtime/web/browser/main.wasm"))
				.xpect_true();
		}
	}

	/// The entry's runtime is the first of its own meeting its requirement,
	/// each runtime's crates written from the compiling binary's
	/// registration at its features and what they enable.
	#[beet_core::test]
	async fn resolves_the_entry_runtime() {
		let (_, package) = compile_registered(&[(
			"todos/main.bsx",
			&format!(
				r#"<Package name="todos" version="0.1.0">{}{}</Package>
<RequireCfg cfg="feature:web"/>"#,
				runtime("terminal", "tui"),
				runtime("web", "web_ui")
			),
		)])
		.await
		.unwrap();
		let body = package.body();
		body.get::<EntryRuntimes>()
			.unwrap()
			.get(Platform::Browser)
			.unwrap()
			.xpect_eq(RuntimeRef {
				dependency: None,
				name: RuntimeName::parse("web").unwrap(),
			});
		let shipped = body.get::<ExportRuntimes>().unwrap();
		let web = shipped
			.get(&RuntimeName::parse("web").unwrap(), Platform::Browser)
			.unwrap();
		let app = &web.crates["app"];
		app.primary.xpect_true();
		app.features.clone().xpect_eq(vec![
			SmolStr::new("scene"),
			SmolStr::new("web"),
			SmolStr::new("web_ui"),
		]);
	}

	/// A runtime writing no features holds the floor and what the package's
	/// documents name, in any of them; one writing its own holds those alone.
	#[beet_core::test]
	async fn derives_the_features_its_documents_need() {
		#[derive(Default)]
		struct LampPlugin;
		impl Plugin for LampPlugin {
			fn build(&self, app: &mut App) { app.register_type::<Lamp>(); }
		}
		#[derive(Default, Component, Reflect)]
		#[reflect(Component, Default)]
		struct Lamp;

		let features = async |page: &str| {
			let source = source(&[
				(
					"todos/main.bsx",
					&format!(
						r#"<Package name="todos" version="0.1.0">
	<Runtime name="derived" platform="browser"/>{}
</Package>"#,
						runtime("written", "web_ui")
					),
				),
				("todos/page.bsx", page),
			])
			.await;
			let mut app = App::new();
			app.add_plugins(AsyncPlugin)
				.install_types::<ScenePlugin>()
				.install(
					CargoFeature::<LampPlugin>::new("lamps")
						.with_attribute("data-lamp"),
				);
			app.world_mut()
				.run_async_local_then(async move |world| {
					PackageCompiler::buildable_runtimes(
						&world,
						&source,
						&fwd_path!("todos/main.bsx"),
					)
					.await
				})
				.await
				.unwrap()
				.1
				.0
				.into_iter()
				.map(|runtime| runtime.features.join(","))
				.collect::<Vec<_>>()
		};
		features("<p>dark</p>")
			.await
			.xpect_eq(vec!["web", "web_ui"]);
		features("<p {Lamp}>lit</p>")
			.await
			.xpect_eq(vec!["web,lamps", "web_ui"]);
		// or by an attribute alone
		features(r#"<p data-lamp="on">lit</p>"#)
			.await
			.xpect_eq(vec!["web,lamps", "web_ui"]);
		// an inline handler that only sets a field derives no records; a record
		// verb or any unknown call does, a made-up method among them
		features(r#"<button bx:event:click="target.with_field('count', c => c + 1)">+</button>"#)
			.await[0]
			.contains("records")
			.xpect_false();
		features(
			r#"<button bx:event:click="target.create_record({})">new</button>"#,
		)
		.await[0]
			.contains("records")
			.xpect_true();
		features(r#"<button bx:event:click="target.frobnicate()">x</button>"#)
			.await[0]
			.contains("records")
			.xpect_true();
		// a package that declares a collection in its entry derives records by
		// the collection's type alone, with no verb, sign in or script, the
		// same `ReflectCargoFeature` path a record row, draft or sign in takes
		// (which `SceneStorePlugin` registers with `with_behavior_of`)
		{
			let source = source(&[(
				"todos/main.bsx",
				&format!(
					r#"<Package name="todos" version="0.1.0">
<Runtime name="derived" platform="browser"/>{}
<Collection name="org.beet.beetmania.todo"><StringField name="title"/></Collection>
</Package>"#,
					runtime("written", "web_ui")
				),
			)])
			.await;
			let mut app = App::new();
			app.add_plugins(AsyncPlugin)
				.install_types::<SceneStorePlugin>();
			app.world_mut()
				.run_async_local_then(async move |world| {
					PackageCompiler::buildable_runtimes(
						&world,
						&source,
						&fwd_path!("todos/main.bsx"),
					)
					.await
				})
				.await
				.unwrap()
				.1
				.0
				.into_iter()
				.map(|runtime| runtime.features.join(","))
				.collect::<Vec<_>>()[0]
				.contains("records")
				.xpect_true();
		}
	}

	/// A world's compiler takes a shape another publishes, its runtimes
	/// derived from the same package.
	///
	/// REGRESSION: only `beet compile` and a launch read a published
	/// lexicon, so a push or a build of the same package was refused.
	#[beet_core::test]
	async fn a_worlds_compiler_reads_a_published_shape() {
		let mut set = LexiconSet::default();
		set.insert_value_schema(
			&DefId::parse("com.example.people#author").unwrap(),
			&ValueSchema::Struct(StructSchema {
				fields: vec![NamedFieldSchema::new(
					"name",
					ValueSchema::String(default()),
				)],
				..default()
			}),
		)
		.unwrap();
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Runtime name="page" platform="browser"/></Package>"#,
			),
			(
				"todos/Note.bsx",
				r#"<SchemaField name="author" schema="com.example.people#author"/>"#,
			),
		])
		.await;
		let mut app = App::new();
		app.add_plugins(AsyncPlugin)
			.install_types::<ScenePlugin>()
			.insert_resource(
				PublishedLexicons::offline().with_lexicon(
					set.get("com.example.people").unwrap().clone(),
				),
			);
		app.world_mut()
			.run_async_local_then(async move |world| {
				PackageCompiler::buildable_runtimes(
					&world,
					&source,
					&fwd_path!("todos/main.bsx"),
				)
				.await
			})
			.await
			.unwrap()
			.1
			.0
			.len()
			.xpect_eq(1);
	}

	/// A package shipping no runtime of its own runs on its dependency's.
	#[beet_core::test]
	async fn resolves_the_entry_runtime_from_a_dependency() {
		let (_, package) = compile_registered(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>
<Instance document="widgets/Card.bsx" props={title:"x"}/>"#,
			),
			(
				"widgets/main.bsx",
				&format!(
					r#"<Package name="widgets" version="0.2.0">
	<Export name="Card.bsx" path="Card.bsx"/>
	{}
</Package>"#,
					runtime("widgets-web", "web_ui")
				),
			),
			("widgets/Card.bsx", CARD),
		])
		.await
		.unwrap();
		package
			.body()
			.get::<EntryRuntimes>()
			.unwrap()
			.get(Platform::Browser)
			.unwrap()
			.xpect_eq(RuntimeRef {
				dependency: Some(PackageName::parse("widgets").unwrap()),
				name: RuntimeName::parse("widgets-web").unwrap(),
			});
	}

	/// A thin web runtime stands beside the browser's under a platform of its
	/// own, held to no requirement since it is built from no crate.
	#[beet_core::test]
	async fn resolves_a_thin_runtime_beside_the_browsers() {
		let (_, package) = compile_registered(&[(
			"todos/main.bsx",
			&format!(
				r#"<Package name="todos" version="0.1.0">{}<Runtime name="thin" platform="thin-web"/></Package>
<RequireCfg cfg="feature:web"/>"#,
				runtime("web", "web_ui")
			),
		)])
		.await
		.unwrap();
		let body = package.body();
		let entry = body.get::<EntryRuntimes>().unwrap();
		entry
			.get(Platform::Browser)
			.unwrap()
			.name
			.as_str()
			.xpect_eq("web");
		entry
			.get(Platform::ThinWebRuntime)
			.unwrap()
			.name
			.as_str()
			.xpect_eq("thin");
		body.get::<ExportRuntimes>()
			.unwrap()
			.get(
				&RuntimeName::parse("thin").unwrap(),
				Platform::ThinWebRuntime,
			)
			.unwrap()
			.crates
			.is_empty()
			.xpect_true();
	}

	/// A dependency shipping a thin runtime makes none of its host's pages
	/// thin, where its browser runtime is its host's to run on.
	#[beet_core::test]
	async fn takes_no_thin_runtime_from_a_dependency() {
		let (_, package) = compile_registered(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>"#,
			),
			(
				"widgets/main.bsx",
				&format!(
					r#"<Package name="widgets" version="0.2.0">{}<Runtime name="thin" platform="thin-web"/></Package>"#,
					runtime("widgets-web", "web_ui")
				),
			),
		])
		.await
		.unwrap();
		let entry = package.body().get::<EntryRuntimes>().unwrap();
		entry.get(Platform::Browser).is_some().xpect_true();
		entry.get(Platform::ThinWebRuntime).xpect_none();
	}

	/// A thin runtime is no build of a crate, so naming features for one is
	/// refused.
	#[beet_core::test]
	async fn refuses_features_on_a_thin_runtime() {
		compile_err(&[(
			"todos/main.bsx",
			r#"<Package name="todos" version="0.1.0"><Runtime name="thin" platform="thin-web" features=["web"]/></Package>"#,
		)])
		.await
		.xpect_contains("built from no crate");
	}

	/// A secrets document an entry spreads a store reference on is an export
	/// target the verbs read, never one a launch loads.
	#[beet_core::test]
	async fn hoists_no_secrets_of_another_store() {
		let (_, package) = compile_registered(&[(
			"todos/main.bsx",
			r#"<Package name="todos" version="0.1.0"/>
<InMemoryStore bx:ref="cold"/>
<Secrets path="secrets.toml"/>
<Secrets path="cold.toml" {StoreRef($entity:cold)}/>"#,
		)])
		.await
		.unwrap();
		let secrets = package.body().get::<EntrySecrets>().unwrap();
		secrets.0.len().xpect_eq(1);
		secrets.0[0].path.as_str().xpect_eq("secrets.toml");
	}

	/// A dependency with `runtime_priority` is matched before one declared
	/// ahead of it.
	#[beet_core::test]
	async fn promotes_a_priority_dependency() {
		let shipping = |name: &str| {
			format!(
				r#"<Package name="{name}" version="0.1.0">{}</Package>"#,
				runtime(&format!("{name}-web"), "web_ui")
			)
		};
		let (_, package) = compile_registered(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0">
	<Dependency path="../widgets"/>
	<Dependency path="../tools" runtime_priority=true/>
</Package>"#,
			),
			("widgets/main.bsx", &shipping("widgets")),
			("tools/main.bsx", &shipping("tools")),
		])
		.await
		.unwrap();
		package
			.body()
			.get::<EntryRuntimes>()
			.unwrap()
			.get(Platform::Browser)
			.unwrap()
			.name
			.as_str()
			.xpect_eq("tools-web");
	}

	/// A platform whose every runtime falls short of the entry's requirement
	/// refuses the compile at the declaration, naming what each lacks.
	#[beet_core::test]
	async fn refuses_a_requirement_no_runtime_meets() {
		compile_registered(&[(
			"todos/main.bsx",
			&format!(
				r#"<Package name="todos" version="0.1.0">
	{}
</Package>
<RequireCfg cfg="feature:web"/>"#,
				runtime("terminal", "tui")
			),
		)])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("main.bsx:2:2")
		.xpect_contains(
			"no `browser` runtime meets the entry's requirement `feature:web`",
		)
		.xpect_contains("`terminal` lacks feature:web");
	}

	/// A runtime the compile cannot expand, with no registration, is taken
	/// unverified, its crates unwritten.
	#[beet_core::test]
	async fn takes_an_unexpanded_runtime_unverified() {
		let source = source(&[(
			"todos/main.bsx",
			&format!(
				r#"<Package name="todos" version="0.1.0">{}</Package>
<RequireCfg cfg="feature:web"/>"#,
				runtime("web", "web_ui")
			),
		)])
		.await;
		compile(&source).await.unwrap();
		let package = package_record(&source, "todos:main").await;
		let body = package.body();
		body.get::<EntryRuntimes>()
			.unwrap()
			.get(Platform::Browser)
			.unwrap()
			.name
			.as_str()
			.xpect_eq("web");
		body.get::<ExportRuntimes>().unwrap().0[0]
			.crates
			.is_empty()
			.xpect_true();
	}

	/// A declared runtime's build is a file of the package however its
	/// ignores leave `runtime/` out, and never a document; an undeclared
	/// build stays out.
	#[beet_core::test]
	async fn lists_a_declared_build_as_a_file() {
		let (source, package) = compile_registered(&[
			(
				"todos/main.bsx",
				&format!(
					r#"<Package name="todos" version="0.1.0">{}</Package>
<PackageIgnore paths=["runtime/"]/>"#,
					runtime("web", "web_ui")
				),
			),
			("todos/runtime/web/browser/main.wasm", "module"),
			("todos/runtime/web/browser/main.js", "export default 1"),
			("todos/runtime/other/browser/main.wasm", "other"),
		])
		.await
		.unwrap();
		let files = files_of(&source, &package).await;
		files
			.blob(&fwd_path!("runtime/web/browser/main.wasm"))
			.unwrap()
			.cid
			.clone()
			.xpect_eq(Cid::raw(b"module"));
		files
			.0
			.contains_key(&fwd_path!("runtime/web/browser/main.js"))
			.xpect_true();
		files
			.0
			.contains_key(&fwd_path!("runtime/other/browser/main.wasm"))
			.xpect_false();
		files
			.scene(&fwd_path!("runtime/web/browser/main.js"))
			.xpect_none();
	}

	/// A scene holding a binding to a document needs a runtime at once,
	/// carried into every load set holding it, while one binding only its
	/// props or its instance's components needs none, a component field
	/// bound through an attribute needing what its source does, and a list
	/// of records needs one to list them.
	#[beet_core::test]
	async fn hoists_the_runtime_a_page_needs() {
		let (source, package) = compile_registered(&[
			(
				"todos/main.bsx",
				r#"<Instance document="./Counter.bsx"/><Instance document="./Card.bsx" props={title:"x"}/>"#,
			),
			("todos/Counter.bsx", "<p>{$record:count=0}</p>"),
			("todos/Card.bsx", CARD),
			("todos/Static.bsx", "<p>still</p>"),
			(
				"todos/Badge.bsx",
				r#"<p bx:if="$entity:Instance/Instance.document">{$entity:Instance/Instance.document}</p>"#,
			),
			("todos/Toggle.bsx", r#"<p bx:if="$record:shown">shown</p>"#),
			(
				"todos/List.bsx",
				r#"<ul><li bx:for="todos">{$record:title}</li></ul>"#,
			),
			("todos/Field.bsx", "<input value=$record:name/>"),
			("todos/Titled.bsx", "<p title=$record:name>named</p>"),
			(
				"todos/Script.bsx",
				r#"<button bx:event:click="target.set_field('a', 1)">+</button><button bx:event:keydown="1">key</button>"#,
			),
			(
				"todos/Click.bsx",
				r#"<button bx:event:click="target.set_field('a', 1)">+</button>"#,
			),
			("todos/Rows.bsx", r#"<ul {RecordRows{folder:"things"}}/>"#),
		])
		.await
		.unwrap();
		let files = files_of(&source, &package).await;
		let needs = |path: &str| {
			files.load_set(&FwdPath::new(path).unwrap()).unwrap().need
		};
		let full = RuntimeNeed::full(BootPolicy::Immediate);
		let thin = RuntimeNeed::thin(BootPolicy::Immediate);
		needs("main.bsx").xpect_eq(thin);
		needs("Counter.bsx").xpect_eq(thin);
		needs("Titled.bsx").xpect_eq(thin);
		needs("Click.bsx").xpect_eq(thin);
		needs("Card.bsx").xpect_eq(RuntimeNeed::NEVER);
		needs("Static.bsx").xpect_eq(RuntimeNeed::NEVER);
		needs("Badge.bsx").xpect_eq(RuntimeNeed::NEVER);
		needs("Toggle.bsx").xpect_eq(full);
		needs("Field.bsx").xpect_eq(full);
		needs("Rows.bsx").xpect_eq(full);
		needs("List.bsx").full.xpect_eq(BootPolicy::Immediate);
		needs("Script.bsx").xpect_eq(full.union(thin));
		let counter = files.scene(&fwd_path!("Counter.bsx")).unwrap();
		space(&source, "todos")
			.get::<SceneRecord>(&counter.record.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.body()
			.get::<RuntimeNeed>()
			.unwrap()
			.xpect_eq(thin);
	}

	pub(in crate::compile) async fn compile_err(
		files: &[(&str, &str)],
	) -> String {
		compile(&source(files).await).await.unwrap_err().to_string()
	}

	/// Why the document at `path` among `files` failed, the package
	/// compiling around it with its page standing in.
	pub(in crate::compile) async fn compile_failed(
		files: &[(&str, &str)],
		path: &str,
	) -> String {
		let source = source(files).await;
		let report = compile(&source).await.unwrap();
		let package =
			package_record(&source, report.package_record.uri.rkey().as_str())
				.await;
		package
			.body()
			.get::<CompileWarnings>()
			.unwrap()
			.failed_document(&FwdPath::new(path).unwrap())
			.map(|(reason, _)| reason.to_string())
			.unwrap_or_else(|| panic!("`{path}` compiled"))
	}

	/// Reads no document this machine has the memory for.
	#[cfg(target_os = "linux")]
	#[derive(Clone)]
	struct VastParser;

	#[cfg(target_os = "linux")]
	impl DocParser for VastParser {
		const MEMORY_PER_BYTE: u64 = u64::MAX / 1024;

		fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Text] }

		fn parse(
			&mut self,
			_bytes: &MediaBytes,
			_parsers: &DocParsers,
		) -> Result<ParsedDocument, ParseError> {
			unreachable!("refused before it is parsed")
		}
	}

	#[cfg(target_os = "linux")]
	impl Installer for VastParser {
		fn install(self, app: &mut App) { DocParsers::register_on(app, self); }
	}

	/// A document this machine has no memory for fails the compile by name and
	/// writes nothing: a page standing in would say, in the package's records,
	/// what is true of the machine alone.
	#[cfg(target_os = "linux")]
	#[beet_core::test]
	async fn a_document_too_large_for_the_machine_fails_the_compile() {
		let source = todos().await;
		source
			.insert(&fwd_path!("todos/tale.txt"), "a tale".to_string())
			.await
			.unwrap();
		let mut parsers = DocParsers::of(&world());
		parsers.register(VastParser);
		let pds = PackageLoader::local_pds(&source);
		let err = PackageCompiler::new(parsers, pds)
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await
			.unwrap_err();
		DocumentTooLarge::of(&err).xpect_some();
		err.to_string().xpect_starts_with("tale.txt: a document of");
	}

	/// A document that fails to compile is a warning naming why, its page
	/// standing in with the refusal, and every other document compiles.
	#[beet_core::test]
	async fn a_failed_document_stands_in() {
		const BAD: &str = "<b bx:nope=\"x\"></b>";
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/good.md", "# Good"),
			("todos/bad.bsx", BAD),
		])
		.await;
		let report = compile(&source).await.unwrap();
		scene(&source, &report, "good.md").await;
		scene(&source, &report, "bad.bsx").await;
		compile_failed(
			&[("todos/main.bsx", "<Entity/>"), ("todos/bad.bsx", BAD)],
			"bad.bsx",
		)
		.await
		.xpect_contains("`bx:nope`")
		// what the author wrote, never where beet refused it
		.xnot()
		.xpect_contains(".rs:");
	}

	/// What a compile says of a document is said once, and again once it says
	/// something else or said nothing in between.
	///
	/// REGRESSION: a server following a package logged the one document that
	/// did not compile at every edit of any other, hundreds of times over.
	#[beet_core::test]
	fn a_warning_is_told_once() {
		let mut compiled = CompiledPackages::default();
		let package =
			PackageEntry::new(&BlobStore::temp(), &fwd_path!("main.bsx"));
		let mut untold = |messages: &[&str]| {
			let mut untold = compiled
				.untold(
					&package,
					messages.iter().map(ToString::to_string).collect(),
				)
				.into_iter()
				.collect::<Vec<_>>();
			untold.sort();
			untold.join(" ")
		};
		untold(&["a:1", "b:1"]).xpect_eq("a:1 b:1");
		untold(&["a:1", "b:1"]).xpect_eq("");
		untold(&["a:2", "b:1"]).xpect_eq("a:2");
		untold(&["b:1"]).xpect_eq("");
		untold(&["a:2", "b:1"]).xpect_eq("a:2");
	}

	/// Two documents alike beneath their frontmatter are two scenes, each
	/// holding its own.
	#[beet_core::test]
	async fn frontmatter_keeps_two_alike_apart() {
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/one.md", "+++\ntitle = \"One\"\n+++\n\nsow"),
			("todos/two.md", "+++\ntitle = \"Two\"\n+++\n\nsow"),
		])
		.await;
		let report = compile(&source).await.unwrap();
		for (path, title) in [("one.md", "One"), ("two.md", "Two")] {
			scene(&source, &report, path)
				.await
				.body()
				.get::<DocMeta>()
				.unwrap()
				.title
				.xpect_eq(Some(title.to_string()));
		}
	}

	/// A document broken after it compiled keeps the version that did, its
	/// metadata with it, however often it fails and whichever compiler
	/// follows, the compile naming it each time. One never compiled says
	/// nothing of itself.
	#[beet_core::test]
	async fn a_broken_document_keeps_its_last_good_version() {
		const GOOD: &str =
			"+++\ntitle = \"Seeds\"\ndraft = true\n+++\n\nsow in spring";
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/note.md", GOOD),
			("todos/new.md", "+++\ncreated = \"someday\"\n+++"),
		])
		.await;
		let good = compile(&source).await.unwrap();
		let good_scene = scene(&source, &good, "note.md").await.body().clone();
		let compile_text = async |text: &str| {
			source
				.insert(&fwd_path!("todos/note.md"), text.to_string())
				.await
				.unwrap();
			let report = compile(&source).await.unwrap();
			let package = package_record(
				&source,
				report.package_record.uri.rkey().as_str(),
			)
			.await;
			let warnings = package
				.body()
				.try_get::<CompileWarnings>()
				.unwrap()
				.unwrap_or_default();
			let scene = scene(&source, &report, "note.md").await.body().clone();
			(warnings, scene)
		};
		let failed = |warnings: &CompileWarnings, path: &str| {
			warnings
				.failed_document(&FwdPath::new(path).unwrap())
				.map(|(_, stand_in)| stand_in.clone())
		};
		// broken twice, each a compiler of its own
		for text in ["+++\ntitle = [\n+++", "+++\ncreated = \"someday\"\n+++"] {
			let (warnings, scene) = compile_text(text).await;
			failed(&warnings, "note.md")
				.unwrap()
				.xpect_eq(StandIn::LastGood);
			scene.xpect_eq(good_scene.clone());
			warnings
				.0
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join("\n")
				.xpect_contains("`note.md` does not compile, its last")
				.xpect_contains("`new.md` does not compile, its page");
			failed(&warnings, "new.md")
				.unwrap()
				.xpect_eq(StandIn::Refusal);
		}
		good_scene.get::<DocMeta>().unwrap().draft.xpect_true();
		scene(&source, &good, "new.md")
			.await
			.body()
			.try_get::<DocMeta>()
			.unwrap()
			.xpect_none();
		// mended, it is as written
		let (warnings, scene) =
			compile_text("+++\ntitle = \"Soil\"\n+++").await;
		failed(&warnings, "note.md").xpect_none();
		scene
			.get::<DocMeta>()
			.unwrap()
			.title
			.xpect_eq(Some("Soil".to_string()));
	}

	/// The entry declares its package, so its failure fails the compile.
	#[beet_core::test]
	async fn a_failed_entry_fails_the_compile() {
		compile_err(&[("todos/main.bsx", "<b bx:nope=\"x\"></b>")])
			.await
			.xpect_contains("`bx:nope`");
	}

	#[beet_core::test]
	async fn refuses_an_ambiguous_reference() {
		compile_err(&[
			("todos/main.bsx", r#"<Instance document="./Card"/>"#),
			("todos/Card.bsx", "<p/>"),
			("todos/Card.md", "card"),
		])
		.await
		.xpect_contains(
			"`./Card` is ambiguous, naming `Card.bsx` and `Card.md`",
		)
		.xpect_contains("main.bsx:1:1");
	}

	#[beet_core::test]
	async fn refuses_a_missing_reference() {
		compile_err(&[("todos/main.bsx", r#"<Instance document="./Card"/>"#)])
			.await
			.xpect_contains("`./Card` names no file of the package");
	}

	#[beet_core::test]
	async fn refuses_a_prefix_collision() {
		compile_err(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>"#,
			),
			("todos/widgets/Card.bsx", "<p/>"),
		])
		.await
		.xpect_contains("collides with the folder `widgets/`");
	}

	#[beet_core::test]
	async fn refuses_an_instance_cycle() {
		compile_err(&[
			("todos/main.bsx", r#"<Instance document="A.bsx"/>"#),
			("todos/A.bsx", r#"<Instance document="B.bsx" {LoadRoot}/>"#),
			("todos/B.bsx", r#"<Instance document="A.bsx"/>"#),
		])
		.await
		.xpect_contains(
			"an instance cycle: `A.bsx` instantiates `B.bsx` instantiates `A.bsx`",
		);
	}

	/// The content of `todos`' `main` as compiled into the `.beet/pds/` of
	/// `store` from `source`.
	async fn content_compiled_into(
		source: &BlobStore,
		store: &BlobStore,
	) -> PackageContent {
		let pds = PackageLoader::local_pds(store);
		let report =
			PackageCompiler::new(DocParsers::of(&world()), pds.clone())
				.compile(source, &fwd_path!("todos/main.bsx"))
				.await
				.unwrap();
		let space = pds.package_space("todos").unwrap();
		let record = space
			.get_record(
				&PackageRecord::COLLECTION,
				report.package_record.uri.rkey(),
			)
			.await
			.unwrap()
			.unwrap();
		PackageContent::read(
			&space,
			&EntityBodyRecord::try_from(record.value).unwrap(),
		)
		.await
		.unwrap()
	}

	/// One commit compiles to one content in any space, at any instant: a
	/// compiled scene carries no time, so every scene record's cid agrees.
	#[beet_core::test]
	async fn one_commit_compiles_to_one_content() {
		let source = todos().await;
		let first = content_compiled_into(&source, &BlobStore::temp()).await;
		time_ext::sleep_millis(5).await;
		content_compiled_into(&source, &BlobStore::temp())
			.await
			.differences(&first)
			.xpect_empty();
		let report = compile(&source).await.unwrap();
		scene(&source, &report, "widgets/Card.bsx")
			.await
			.body()
			.contains(&Provenance::DEF)
			.xpect_false();
	}

	/// The package record keeps its first compile's `created` as its content
	/// moves, and one changed document moves its file, exactly one scene and
	/// the load sets naming that scene's record.
	#[beet_core::test]
	async fn keeps_its_created_as_a_document_changes() {
		let source = todos().await;
		compile(&source).await.unwrap();
		let before = package_record(&source, "todos:main").await;
		let files_before = files_of(&source, &before).await;
		source
			.insert(
				&fwd_path!("todos/widgets/Card.bsx"),
				format!("{CARD}<footer/>"),
			)
			.await
			.unwrap();
		compile(&source).await.unwrap();
		let after = package_record(&source, "todos:main").await;
		let created = |record: &PackageRecord| {
			record.body().get::<Provenance>().unwrap().created
		};
		created(&after).xpect_eq(created(&before));
		let files_after = files_of(&source, &after).await;
		PackageContent::of(before.body(), &files_before)
			.unwrap()
			.differences(
				&PackageContent::of(after.body(), &files_after).unwrap(),
			)
			.into_iter()
			.map(|difference| match difference {
				ContentDifference::File { path, .. } => format!("file {path}"),
				ContentDifference::Scene { path, .. } => {
					format!("scene {path}")
				}
				ContentDifference::LoadSet { path, .. } => {
					format!("load set {path}")
				}
				ContentDifference::Component(def) => format!("component {def}"),
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"file widgets/Card.bsx".to_string(),
				"scene widgets/Card.bsx".to_string(),
				// the page instancing the card takes its scene whole
				"load set main.bsx".to_string(),
				"load set widgets/Card.bsx".to_string(),
			]);
	}

	/// A seed behind its fields compiles, warned of on the package record
	/// with each key they do not declare at any depth, where a value they
	/// refuse is refused.
	#[beet_core::test]
	async fn a_seed_behind_its_fields_compiles() {
		let compile = async |seed: &str| {
			compile_registered(&[
				(
					"todos/main.bsx",
					r#"<Collection name="org.beet.beetmania.todo" seed="seeds/todos.json">
						<StringField name="title"/>
						<ListField name="steps"><GroupField><StringField name="text"/></GroupField></ListField>
					</Collection>"#,
				),
				("todos/seeds/todos.json", seed),
			])
			.await
		};
		let (_, package) = compile(
			r#"{"3lf2a7kq3xc2a": {"title": "plant", "done": true, "steps": [{"text": "dig", "tool": "spade"}]}}"#,
		)
		.await
		.unwrap();
		package
			.body()
			.get::<CompileWarnings>()
			.unwrap()
			.0
			.into_iter()
			.map(|warning| match warning {
				CompileWarning::UndeclaredSeedKey { seed, record, key } => {
					format!("{seed} {record} {key}")
				}
				other => bevyhow!("{other}").to_string(),
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"seeds/todos.json 3lf2a7kq3xc2a steps.[0].tool".to_string(),
				"seeds/todos.json 3lf2a7kq3xc2a done".to_string(),
			]);
		compile(r#"{"3lf2a7kq3xc2a": {"title": 7, "done": true}}"#)
			.await
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("seeds/todos.json")
			.xpect_contains("3lf2a7kq3xc2a")
			.xpect_contains("title");
	}

	/// A runtime declared with no build compiles, warned of on the package
	/// record with each file it lacks.
	#[beet_core::test]
	async fn warns_of_a_runtime_never_built() {
		let (_, package) = compile_registered(&[(
			"todos/main.bsx",
			&format!(
				r#"<Package name="todos" version="0.1.0">{}</Package>"#,
				runtime("web", "web_ui")
			),
		)])
		.await
		.unwrap();
		let warnings = package.body().get::<CompileWarnings>().unwrap();
		warnings.0.len().xpect_eq(1);
		warnings.0[0]
			.to_string()
			.xpect_contains("`web` for `browser` is declared but not built")
			.xpect_contains("runtime/web/browser/main.wasm");
	}

	/// Firmware is built by its own toolchain and flashed, so a package
	/// declaring one compiles with nothing said of its build.
	#[beet_core::test]
	async fn firmware_is_no_file_of_its_package() {
		let (_, package) = compile_registered(&[(
			"todos/main.bsx",
			r#"<Package name="todos" version="0.1.0">
	<Runtime name="lamp" platform="esp32-s3" features=["led"]/>
</Package>"#,
		)])
		.await
		.unwrap();
		package
			.body()
			.get::<CompileWarnings>()
			.map(|warnings| warnings.0.len())
			.unwrap_or_default()
			.xpect_eq(0);
	}

	/// A compile names the commit its sources are at where git answers,
	/// marks a tree holding changes dirty, and compiles with none outside a
	/// repository.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn records_the_commit_it_compiled() {
		let dir = TempDir::new().unwrap();
		let git = |args: &[&str]| {
			ChildProcess::new("git")
				.with_args(
					[
						"-c",
						"user.name=beet",
						"-c",
						"user.email=beet@example.com",
					]
					.into_iter()
					.chain(["-c", "commit.gpgsign=false"])
					.chain(args.iter().copied()),
				)
				.with_cwd((*dir).clone())
				.run_stdout()
				.unwrap()
				.trim()
				.to_string()
		};
		let source = BlobStore::new(FsStore::new((*dir).clone()));
		source
			.insert(&fwd_path!("todos/main.bsx"), MAIN)
			.await
			.unwrap();
		source
			.insert(&fwd_path!("todos/widgets/Card.bsx"), CARD)
			.await
			.unwrap();
		source
			.insert(
				&fwd_path!("todos/pages/About.bsx"),
				r#"<p {Route{path:"/about"}}>about</p>"#,
			)
			.await
			.unwrap();
		source
			.insert(&fwd_path!(".gitignore"), ".beet/\n")
			.await
			.unwrap();
		compile(&source).await.unwrap().source_commit.xpect_none();

		git(&["init", "-q"]);
		git(&["add", "."]);
		git(&["commit", "-q", "--no-verify", "-m", "todos"]);
		let commit = SourceCommit {
			commit: git(&["rev-parse", "HEAD"]).into(),
			dirty: false,
		};
		compile(&source)
			.await
			.unwrap()
			.source_commit
			.xpect_eq(Some(commit.clone()));
		package_record(&source, "todos:main")
			.await
			.body()
			.get::<SourceCommit>()
			.unwrap()
			.xpect_eq(commit.clone());
		source
			.insert(&fwd_path!("todos/pages/About.bsx"), "<p>moved</p>")
			.await
			.unwrap();
		compile(&source).await.unwrap().source_commit.xpect_eq(Some(
			SourceCommit {
				dirty: true,
				..commit
			},
		));
	}
}
