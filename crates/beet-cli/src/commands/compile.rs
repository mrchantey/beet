use beet::prelude::*;

/// Compiles a package's branch into scene records and a package record, in
/// the package's space under its own directory's `.beet/pds/`
/// ([`PackageCompiler`]), the one a launch of it compiles into. The entry is
/// a document or the directory holding it, relative to the package store,
/// which the launch's `--package` selects, and a second run over unchanged
/// files writes nothing. Each dependency by address keeps the release its
/// last compile pinned, refusing one rewritten since; `--update` resolves
/// every one again:
///
/// ```sh
/// beet compile site                    # site/main.bsx into site/.beet/pds, its `main` branch
/// beet compile examples/beetmania --branch=dev
/// beet compile site --update
/// ```
#[action(route = "compile/*entry")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Compile(
	/// The branch compiled, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// Resolve every dependency by address again, rather than keep its pin.
	#[param]
	update: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run = CompileRun::of_request(&cx, branch, false).await?;
	run.compiler
		.with_update(update)
		.compile(&run.root, &run.entry)
		.await?
		.to_string()
		.xok()
}

/// Freezes a package's branch as a release at its version, in the package's
/// space ([`PackageReleaser::release`]): compiled first, which writes
/// nothing when it is current, then its package record copied into a
/// release that is never rewritten, and `latest` moved when it is the newest
/// version with no prerelease. A release stays private until published:
///
/// ```sh
/// beet release site
/// ```
#[action(route = "release/*entry")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Release(
	/// The branch released, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run = CompileRun::of_request(&cx, branch, false).await?;
	let compiled = run.compile().await?;
	let released = run.releaser().release(&compiled.package_record).await?;
	format!("{compiled}\n{released}").xok()
}

/// Releases a package's branch, then copies the release to the account's
/// public repo byte for byte with every scene and blob it names
/// ([`PackageReleaser::publish`]), where an anonymous runtime reads it.
/// `--as-home` makes it the account's home package; `--dry-run` reports what
/// would be written and writes nothing:
///
/// ```sh
/// beet publish site --as-home --dry-run
/// ```
#[action(route = "publish/*entry")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Publish(
	/// The branch published, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// Write the account's home record naming this package, replacing one
	/// naming another.
	#[param]
	as_home: bool,
	/// Report what would be written, writing nothing.
	#[param]
	dry_run: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run = CompileRun::of_request(&cx, branch, dry_run).await?;
	let compiled = run.compile().await?;
	let releaser = run.releaser();
	let released = releaser.release(&compiled.package_record).await?;
	let published = releaser.publish(&released.record, as_home).await?;
	format!("{compiled}\n{released}{published}").xok()
}

/// One package the verbs over a compiled form act on: its entry resolved
/// in the package store, its own directory, the `.beet/pds/` there that a
/// launch of it compiles into too, held as its one writer, and a compiler of
/// it.
pub(crate) struct CompileRun {
	/// The package's directory, a store of its own.
	pub root: BlobStore,
	/// The entry within [`root`](Self::root).
	pub entry: FwdPath,
	/// Its compiled form, a [`DryRunPds`] over it for a dry run.
	pub pds: Pds,
	/// A compiler of `branch` into [`pds`](Self::pds).
	pub compiler: PackageCompiler,
}

impl CompileRun {
	/// The package whose entry the request's `entry` names, an entry or the
	/// directory holding one.
	pub(crate) async fn of_request(
		cx: &ActionContext<RequestParts>,
		branch: Option<BranchName>,
		dry_run: bool,
	) -> Result<Self> {
		let entry = FwdPath::new(crate::commands::entry_arg(&cx.input)?)?;
		Self::new(cx, &entry, branch, dry_run).await
	}

	/// The package whose entry `path` names in the package store.
	///
	/// ## Errors
	/// Errors when no entry is found, or another process writes the
	/// package's compiled form.
	pub(crate) async fn new(
		cx: &ActionContext<RequestParts>,
		path: &FwdPath,
		branch: Option<BranchName>,
		dry_run: bool,
	) -> Result<Self> {
		let (source, parsers, registration) = cx
			.world()
			.with(|world: &mut World| -> Result<_> {
				(
					PackageStore::get(world)?,
					DocParsers::of(world),
					CrateRegistration::primary(world),
				)
					.xok()
			})
			.await?;
		let entry = PackageCompiler::entry_in(&parsers, &source, path).await?;
		let (root, entry) = PackageCompiler::package_root(&source, &entry);
		let pds = PackageLoader::writable_pds(&root)?;
		let pds = match dry_run {
			true => pds.dry(),
			false => pds,
		};
		let compiler = PackageCompiler::new(parsers, pds.clone())
			.with_directory(PdsDirectory::network_or_offline())
			.with_registration(registration);
		let compiler = match branch {
			Some(branch) => compiler.with_branch(branch),
			None => compiler,
		};
		Self {
			root,
			entry,
			pds,
			compiler,
		}
		.xok()
	}

	/// Compile the package.
	pub(crate) async fn compile(&self) -> Result<CompileReport> {
		self.compiler.compile(&self.root, &self.entry).await
	}

	/// A releaser over its compiled form, reading other accounts as a
	/// compile does.
	pub(crate) fn releaser(&self) -> PackageReleaser {
		PackageReleaser::new(self.pds.clone())
			.with_directory(PdsDirectory::network_or_offline())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A world serving the three verbs over a clean copy of the site, and
	/// the host to call them on.
	fn site_world() -> (World, Entity, TempDir) {
		let mut world = crate::commands::render_world();
		let site = crate::commands::clean_site();
		world.spawn((
			BlobStore::new(FsStore::new(AbsPath::new(site.path()).unwrap())),
			PackageStore,
		));
		let host = world
			.spawn((Router, children![Compile, Release, Publish]))
			.id();
		(world, host, site)
	}

	/// Run `args` on `host`, answering the text.
	async fn run(world: &mut World, host: Entity, args: &str) -> String {
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(args))
					.with_header::<header::Accept>(vec![MediaType::Text]),
			)
			.await
			.unwrap()
			.unwrap_str()
			.await
	}

	/// The verb compiles a package into the package store's PDS, and a
	/// second run writes nothing.
	#[beet::test]
	async fn compiles_a_package() {
		let (mut world, host, _site) = site_world();
		run(&mut world, host, "compile .")
			.await
			.xpect_contains("compiled ");
		run(&mut world, host, "compile .")
			.await
			.xpect_contains("0 written")
			.xpect_contains("0 blobs uploaded");
	}

	/// A release then a publish, each a second time unchanged, and a dry
	/// run wording what it would do.
	#[beet::test]
	async fn releases_and_publishes() {
		let (mut world, host, _site) = site_world();
		run(&mut world, host, "publish . --dry-run")
			.await
			.xpect_contains("would create");
		run(&mut world, host, "release .")
			.await
			.xpect_contains("created")
			.xpect_contains("/org.beet.release/");
		run(&mut world, host, "release .")
			.await
			.xnot()
			.xpect_contains("created");
		run(&mut world, host, "publish . --as-home")
			.await
			.xpect_contains("/org.beet.home/self");
		run(&mut world, host, "publish . --as-home")
			.await
			.xnot()
			.xpect_contains("created")
			.xnot()
			.xpect_contains("updated");
	}
}
