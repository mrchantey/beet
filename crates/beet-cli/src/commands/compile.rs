use crate::commands::AccountParams;
use crate::commands::PackageAccount;
use crate::commands::PackagePath;
use beet::prelude::*;

/// Compiles a package's branch into scene records and a package record, in
/// the package's space under its own folder's `.beet/pds/`
/// ([`PackageCompiler`]), the one a launch of it compiles into. The entry is
/// a document or the folder holding it, relative to the package store,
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
///
/// `--account` compiles into a declared account's package on its own PDS
/// instead, and on a group's into the member's own repo within it, so a
/// branch is a member's:
///
/// ```sh
/// beet compile site --account=garden.example.com --member=ada.example.com
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Compile(
	package: Params<PackagePath>,
	/// The branch compiled, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// Resolve every dependency by address again, rather than keep its pin.
	#[param]
	update: bool,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run =
		CompileRun::of_account(&cx, &package, &account, branch, false).await?;
	run.ready()
		.await?
		.clone()
		.with_update(update)
		.compile(&run.root, &run.entry)
		.await?
		.to_string()
		.xok()
}

/// Writes a package's branch back into its source directory
/// ([`SourceSync::pull`]), each document the branch holds as Automerge
/// projected into its file's format, the merge of every device's and
/// member's edits. Refuses over a file changed since the last compile or
/// pull, writing nothing, as git refuses to pull over a dirty tree: compile
/// first to push it. The push is the compile, which applies each file held
/// as Automerge as a change on the heads this directory last synced at:
///
/// ```sh
/// beet pull site
/// beet pull examples/beetmania --branch=dev
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Pull(
	package: Params<PackagePath>,
	/// The branch pulled, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run =
		CompileRun::of_account(&cx, &package, &account, branch, false).await?;
	let (sync, space) = run.compiler.sync(&run.root, &run.entry).await?;
	let pulled = sync.pull(&space).await?;
	format!(
		"pulled {} written, {} removed\n",
		pulled.written.len(),
		pulled.removed.len()
	)
	.xok()
}

/// Freezes a package's branch as a release, in the package's space
/// ([`PackageReleaser::release`]): compiled first, which writes nothing when
/// it is current, then its package record copied into a release that is
/// never rewritten, and `latest` moved when it is the newest version with no
/// prerelease. Its version is the one its changes since the newest release
/// require, each printed, the declared `<Package version>` a floor, and
/// unchanged content releases nothing. A release stays private until
/// published:
///
/// ```sh
/// beet release site
/// ```
///
/// A group's package is released as the group, taking the member's branch
/// into the group's own repo first, by a session whose member's roles let
/// them (`beet roles/grant --permission`).
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Release(
	package: Params<PackagePath>,
	/// The branch released, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// A folder with a store of its own whose latest backup the release
	/// keeps, ie `--freeze=threads`, any other left out. Whoever reads the
	/// package's space reads the copy, whatever the folder says.
	#[param]
	freeze: Vec<FwdPath>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run =
		CompileRun::of_account(&cx, &package, &account, branch, false).await?;
	let compiled = run.compile().await?;
	let releaser = run.releaser().with_frozen_folders(freeze);
	let released = releaser.release(&compiled.package_record).await?;
	let copies = releaser
		.describe_copy_readers(&released.package.name, false)
		.await?;
	format!("{compiled}\n{released}{copies}").xok()
}

/// Releases a package's branch, then copies the release to the account's
/// public repo byte for byte with every scene and blob it names
/// ([`PackageReleaser::publish`]), where an anonymous runtime reads it.
/// `--as-home` makes it the account's home package; `--dry-run` reports the
/// version it would take, why, and what would be written, and writes nothing:
///
/// ```sh
/// beet publish site --as-home --dry-run
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Publish(
	package: Params<PackagePath>,
	/// The branch published, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// A folder with a store of its own whose latest backup is
	/// published with it, ie `--freeze=threads`, any other left out. Anyone
	/// reads the copy, whatever the folder says.
	#[param]
	freeze: Vec<FwdPath>,
	/// Write the account's home record naming this package, replacing one
	/// naming another.
	#[param]
	as_home: bool,
	/// Report what would be written, writing nothing.
	#[param]
	dry_run: bool,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run = CompileRun::of_account(&cx, &package, &account, branch, dry_run)
		.await?;
	let compiled = run.compile().await?;
	let releaser = run.releaser().with_frozen_folders(freeze);
	let released = releaser.release(&compiled.package_record).await?;
	let published = releaser.publish(&released.record, as_home).await?;
	let copies = releaser
		.describe_copy_readers(&released.package.name, true)
		.await?;
	format!("{compiled}\n{released}{published}{copies}").xok()
}

/// Deletes a package's releases older than its newest `--keep`, and the
/// scene records nothing names any more, so the blobs only they held are
/// freed ([`PackageReleaser::prune`]). `latest` always stays, and a version
/// deleted is gone for whoever pinned it, and for a browser that visited while
/// it was served and may ask for its runtime again ([`ServeRuntimes`]). So it
/// lists what would go and deletes nothing until told `--yes`:
///
/// ```sh
/// beet prune site --keep=5
/// beet prune site --keep=5 --yes
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Prune(
	package: Params<PackagePath>,
	/// How many of the newest releases stay.
	#[param]
	keep: usize,
	/// Delete what is listed.
	#[param]
	yes: bool,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let run =
		CompileRun::of_account(&cx, &package, &account, None, !yes).await?;
	let package = run.compiler.package(&run.root, &run.entry).await?;
	let report = run.releaser().prune(&package.name, keep).await?;
	match yes {
		true => report.to_string(),
		false => format!("{report}run again with --yes to delete\n"),
	}
	.xok()
}

/// Compiles a package's branch afresh, into a space in memory, and compares
/// it with a release of it in the package's space ([`PackageContent`]): each
/// file and scene whose cid differs, and each component, names what the
/// sources no longer reproduce. A compile records no time in a scene, so a
/// commit reproduces its release on any machine; the package and release
/// records' own times, sources and versions are set aside. `--release` is a
/// version or the release record's cid. The files the release holds though
/// the package's ignore rules leave them out (a runtime's build, what a
/// derivation made) are listed too, since a checkout of the commit lacks
/// them, as are the patches the release was resolved with ([`KeptPatches`]),
/// which live in the package's space and travel by sync, never by git.
/// Differences exit non-zero:
///
/// ```sh
/// beet verify site --release=0.1.4
/// beet verify examples/beetmania --release=bafyrei..
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Verify(
	package: Params<PackagePath>,
	/// The release compared, its version or its record's cid.
	#[param]
	release: String,
	/// The branch compiled, `main` when absent.
	#[param]
	branch: Option<BranchName>,
	/// Whose package it is.
	account: Params<AccountParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let source = cx.world().with(PackageStore::get).await?;
	let account = PackageAccount::of(&cx, &account).await?;
	let run = CompileRun::in_memory(&cx, source, &package, branch).await?;
	let compiled = run.compile().await?;
	let name = compiled.package.name.clone();
	let fresh = run.package_record(&compiled).await?;
	let released_space = match account {
		Some(account) => account.account,
		None => PackageLoader::local_pds(&run.root),
	}
	.package_space(name.as_str())?;
	let released =
		CompileRun::release_of(&released_space, &name, &release).await?;
	let differences = PackageContent::read(
		&released_space,
		&EntityBodyRecord::try_from(released.value.clone())?,
	)
	.await?
	.differences(
		&run.releaser()
			.content(
				&run.pds.package_space(name.as_str())?,
				&EntityBodyRecord::try_from(fresh.value)?,
			)
			.await?,
	);

	// the verdict, each difference, then what a checkout lacks
	let mut lines = vec![match differences.is_empty() {
		true => {
			format!("{} reproduces {}", compiled.package.name, released.uri)
		}
		false => format!(
			"{} does not reproduce {}: {} difference(s)",
			compiled.package.name,
			released.uri,
			differences.len()
		),
	}];
	lines.extend(
		differences
			.iter()
			.map(|difference| format!("- {difference}")),
	);
	if !compiled.ignored.is_empty() {
		lines.push(
			"packaged though ignored, so a checkout of the commit lacks them:"
				.into(),
		);
		lines.extend(compiled.ignored.iter().map(|path| format!("- {path}")));
	}
	// the patches the release was resolved with, held in a space, never git
	let kept = EntityBodyRecord::try_from(released.value)?
		.try_get::<KeptPatches>()?
		.unwrap_or_default();
	if !kept.0.is_empty() {
		lines.push(format!(
			"resolved with {} the branch keeps, which travel by sync, so a \
			 checkout of the commit lacks them:",
			kept.count()
		));
		for kept in &kept.0 {
			lines.push(format!("- {}", kept.read()?.target()));
		}
	}
	let status = match differences.is_empty() {
		true => StatusCode::OK,
		false => StatusCode::UNPROCESSABLE_CONTENT,
	};
	Response::ok_text(lines.join("\n") + "\n")
		.with_answer_status(status)
		.xok()
}

/// One package the verbs over a compiled form act on: its entry resolved
/// in the package store, its own folder, the `.beet/pds/` there that a
/// launch of it compiles into too, and a compiler of it.
pub(crate) struct CompileRun {
	/// The package's folder, a store of its own.
	pub root: BlobStore,
	/// The entry within [`root`](Self::root).
	pub entry: FwdPath,
	/// The account whose package it is, a [`DryRunPds`] over it for a dry
	/// run: the folder's own compiled form unless the request names one.
	pub pds: Pds,
	/// A compiler of `branch` into [`pds`](Self::pds)'s spaces, on a group's
	/// package into its member's own repo there.
	pub compiler: PackageCompiler,
}

impl CompileRun {
	/// The package `path` names in the package store, its entry or the folder
	/// holding one, in the spaces of the account `account` names.
	///
	/// ## Errors
	/// Errors as [`new`](Self::new) and [`PackageAccount::of`] do.
	pub(crate) async fn of_account(
		cx: &ActionContext<RequestParts>,
		path: &FwdPath,
		account: &AccountParams,
		branch: Option<BranchName>,
		dry_run: bool,
	) -> Result<Self> {
		let Some(PackageAccount { account, member }) =
			PackageAccount::of(cx, account).await?
		else {
			return Self::new(cx, path, branch, dry_run).await;
		};
		let dry = |pds: Pds| match dry_run {
			true => pds.dry(),
			false => pds,
		};
		let account = dry(account);
		let Some(member) = member.map(dry) else {
			return Self::with_pds(cx, path, branch, async |_| account.xok())
				.await;
		};
		let run =
			Self::with_pds(cx, path, branch, async |_| member.xok()).await?;
		Self {
			compiler: run.compiler.with_authority(account.did().clone()),
			pds: account,
			..run
		}
		.xok()
	}

	/// The package `path` names in the package store, its entry or the folder
	/// holding one.
	///
	/// ## Errors
	/// Errors when no entry is found.
	pub(crate) async fn new(
		cx: &ActionContext<RequestParts>,
		path: &FwdPath,
		branch: Option<BranchName>,
		dry_run: bool,
	) -> Result<Self> {
		// opened beside whatever writes or serves it, each write waiting its
		// turn
		Self::with_pds(cx, path, branch, async |root| {
			let (pds, _) = PackageLoader::shared_pds(root).await?;
			match dry_run {
				true => pds.dry(),
				false => pds,
			}
			.xok()
		})
		.await
	}

	/// The package whose entry `path` names, compiled into the [`Pds`]
	/// `pds` answers for the package's folder.
	pub(crate) async fn with_pds(
		cx: &ActionContext<RequestParts>,
		path: &FwdPath,
		branch: Option<BranchName>,
		pds: impl AsyncFnOnce(&BlobStore) -> Result<Pds>,
	) -> Result<Self> {
		let source = cx.world().with(PackageStore::get).await?;
		Self::with_source(cx, source, path, branch, pds).await
	}

	/// The package whose entry `path` names in `source`, another copy of the
	/// sources than the package store's, compiled into the [`Pds`] `pds`
	/// answers for the package's folder.
	pub(crate) async fn with_source(
		cx: &ActionContext<RequestParts>,
		source: BlobStore,
		path: &FwdPath,
		branch: Option<BranchName>,
		pds: impl AsyncFnOnce(&BlobStore) -> Result<Pds>,
	) -> Result<Self> {
		let parsers = cx
			.world()
			.with(|world: &mut World| DocParsers::of(world))
			.await;
		let entry = PackageCompiler::entry_in(&parsers, &source, path).await?;
		let (root, entry) = PackageCompiler::package_root(&source, &entry);
		let pds = pds(&root).await?;
		let compiler = cx
			.world()
			.with({
				let pds = pds.clone();
				|world: &mut World| PackageCompiler::of_world(world, pds)
			})
			.await;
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

	/// The package whose entry `path` names in `source`, compiled afresh
	/// into a space in memory, so nothing of the package's own is reused, and
	/// each file is read from `source` rather than held ([`Pds::dry`]).
	pub(crate) async fn in_memory(
		cx: &ActionContext<RequestParts>,
		source: BlobStore,
		path: &FwdPath,
		branch: Option<BranchName>,
	) -> Result<Self> {
		Self::with_source(cx, source, path, branch, async |_| {
			EmulatorPds::new(
				Did::parse(LinkedRepo::LOCAL_DID)?,
				BlobStore::temp(),
			)
			.xmap(Pds::new)
			.dry()
			.xok()
		})
		.await
	}

	/// This package's own repo within its space, the account's.
	pub(crate) async fn package_space(&self) -> Result<Pds> {
		let (sync, _) = self.compiler.sync(&self.root, &self.entry).await?;
		self.pds.package_space(sync.branch().package.as_str())
	}

	/// The compiler, the package's space there for it to write in: on a
	/// group's package made by the group, where its member finds none.
	///
	/// ## Errors
	/// Errors where the space is missing and this session may not act as the
	/// group to make it.
	pub(crate) async fn ready(&self) -> Result<&PackageCompiler> {
		if self.compiler.pds().did() == self.pds.did() {
			return self.compiler.xref().xok();
		}
		let space = self.package_space().await?;
		// a member reads the space's policy where it exists
		if matches!(
			self.compiler
				.pds()
				.scoped(space.scope().clone())?
				.space_policy()
				.await,
			Ok(Some(_))
		) {
			return self.compiler.xref().xok();
		}
		space.create_package_space().await.map_err(|err| {
			bevyhow!(
				"{} finds no space for this package to compile into, and it \
				 is the group's to make: {err}",
				self.compiler.pds().did()
			)
		})?;
		self.compiler.xref().xok()
	}

	/// Compile the package.
	pub(crate) async fn compile(&self) -> Result<CompileReport> {
		self.ready().await?.compile(&self.root, &self.entry).await
	}

	/// The package record `compiled` wrote, read back from its space.
	pub(crate) async fn package_record(
		&self,
		compiled: &CompileReport,
	) -> Result<RecordEntry> {
		self.compiler
			.space_of(compiled.package.name.as_str())?
			.get_record(
				&PackageRecord::COLLECTION,
				compiled.package_record.uri.rkey(),
			)
			.await?
			.ok_or_else(|| bevyhow!("the compile wrote no package record"))
	}

	/// The release of `package` in `space` that `release` names, a version
	/// or the record's cid.
	pub(crate) async fn release_of(
		space: &Pds,
		package: &PackageName,
		release: &str,
	) -> Result<RecordEntry> {
		let releases = space.list_records(&ReleaseRecord::COLLECTION).await?;
		let found = match Cid::parse(release) {
			Ok(cid) => releases.into_iter().find(|entry| entry.cid == cid),
			Err(_) => {
				let rkey = Rkey::parse(&format!("{package}:{release}"))?;
				releases.into_iter().find(|entry| entry.uri.rkey() == &rkey)
			}
		};
		found.ok_or_else(|| {
			bevyhow!(
				"{} holds no release `{release}` of `{package}`: `beet \
				 release` makes one",
				space.describe()
			)
		})
	}

	/// A releaser as the account whose package it is, reading what its
	/// member compiled as them and other accounts as a compile does.
	pub(crate) fn releaser(&self) -> PackageReleaser {
		self.compiler
			.releaser_of(self.pds.clone())
			.with_member(self.compiler.pds().clone())
	}
}

#[cfg(test)]
pub(crate) mod test {
	use super::*;

	/// A world serving the verbs over a clean copy of the site, and the
	/// host to call them on.
	pub(crate) fn site_world() -> (World, Entity, TempDir) {
		let site = crate::commands::clean_site();
		let (world, host) = package_world(site.path());
		(world, host, site)
	}

	/// A world whose package store is the directory `dir`, and the host
	/// serving the package and edit verbs on it.
	pub(crate) fn package_world(dir: &AbsPath) -> (World, Entity) {
		let mut world = crate::commands::render_world();
		world.spawn((BlobStore::new(FsStore::new(dir.clone())), PackageStore));
		let host = world
			.spawn((Router, children![
				route::new("compile", Compile),
				route::new("pull", Pull),
				route::new("members/list", crate::commands::MembersList),
				route::new("members/add", crate::commands::MembersAdd),
				route::new("members/remove", crate::commands::MembersRemove),
				route::new("members/invite", crate::commands::MembersInvite),
				route::new(
					"members/requests",
					crate::commands::MembersRequests
				),
				route::new("members/deny", crate::commands::MembersDeny),
				route::new("groups/list", crate::commands::GroupsList),
				route::new("groups/invites", crate::commands::GroupsInvites),
				route::new("groups/join", crate::commands::GroupsJoin),
				route::new("groups/leave", crate::commands::GroupsLeave),
				route::new("groups/policy", crate::commands::GroupsPolicy),
				route::new("roles/list", crate::commands::RolesList),
				route::new("roles/set", crate::commands::RolesSet),
				route::new("roles/remove", crate::commands::RolesRemove),
				route::new("roles/grant", crate::commands::RolesGrant),
				route::new("rules/list", crate::commands::RulesList),
				route::new("rules/add", crate::commands::RulesAdd),
				route::new("rules/remove", crate::commands::RulesRemove),
				route::new("branches", crate::commands::Branches),
				route::new("merge", crate::commands::MergeBranch),
				route::new("release", Release),
				route::new("publish", Publish),
				route::new("redirect", crate::commands::RedirectPackage),
				route::new("verify", Verify),
				route::new("diff", crate::commands::Diff),
				route::new("check", crate::commands::Check),
				route::new("edits/list", crate::commands::EditsList),
				route::new("edits/set", crate::commands::EditsSet),
				route::new("edits/discard", crate::commands::EditsDiscard)
			]))
			.id();
		(world, host)
	}

	/// Run `args` on `host`, answering the response.
	pub(crate) async fn call(
		world: &mut World,
		host: Entity,
		args: &str,
	) -> Response {
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(args))
					.with_header::<header::Accept>(vec![MediaType::Text]),
			)
			.await
			.unwrap()
	}

	/// Run `args` on `host`, answering the text of a success.
	pub(crate) async fn run(
		world: &mut World,
		host: Entity,
		args: &str,
	) -> String {
		call(world, host, args).await.unwrap_str().await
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

	/// A pull after a compile writes nothing, the source directory being the
	/// branch's projection, and refuses once a file changed since.
	#[beet::test]
	async fn pulls_a_package() {
		let (mut world, host, site) = site_world();
		run(&mut world, host, "compile .").await;
		run(&mut world, host, "pull .")
			.await
			.xpect_contains("pulled 0 written, 0 removed");
		let main = site.path().join("main.bsx");
		let text = fs_ext::read_to_string(&main).unwrap();
		fs_ext::write(&main, format!("{text}\n<p>edited</p>")).unwrap();
		call(&mut world, host, "pull .")
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("changed `main.bsx` since the last sync");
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
		// only a folder with a store of its own is frozen by name
		call(&mut world, host, "release . --freeze=routes")
			.await
			.status()
			.is_ok()
			.xpect_false();
	}

	/// A changed package takes the version its change requires with its
	/// `<Package>` left alone, a dry run naming it and why beforehand.
	#[beet::test]
	async fn releases_each_change_at_its_own_version() {
		let (mut world, host, site) = site_world();
		let write = |main: &str| {
			fs_ext::write(
				site.path().join("main.bsx"),
				format!(
					r#"<Package name="clean" version="0.1.0"><Export path="Card.bsx"/></Package>
<p>{main}</p>"#
				),
			)
			.unwrap()
		};
		let card = |fields: &str| {
			fs_ext::write(site.path().join("Card.bsx"), fields).unwrap()
		};
		write("one");
		card(r#"<StringField name="title"/>"#);
		run(&mut world, host, "publish .")
			.await
			.xpect_contains("clean@0.1.0, the first release");
		write("two");
		run(&mut world, host, "release .")
			.await
			.xpect_contains("clean@0.1.1, a fix to 0.1.0");
		card(r#"<StringField name="heading"/>"#);
		run(&mut world, host, "publish . --dry-run")
			.await
			.xpect_contains("clean@0.2.0, a break from 0.1.1")
			.xpect_contains("break: `Card.bsx` prop `title` removed")
			.xpect_contains("would create");
		run(&mut world, host, "release .")
			.await
			.xpect_contains("clean@0.2.0, a break from 0.1.1");
	}

	/// `check` and `diff` name the version `release` then takes, over a
	/// package whose change is each level, `check` warning of the break alone
	/// and writing nothing.
	#[beet::test]
	async fn names_the_version_a_release_then_takes() {
		let (mut world, host, site) = site_world();
		let path = |path: &str| site.path().join(path);
		let router = fs_ext::read_to_string(path("main.bsx")).unwrap();
		let entry = format!(
			r#"<Package name="clean" version="0.2.3"><Export path="Card.bsx"/></Package>
{router}"#
		);
		fs_ext::write(path("main.bsx"), entry).unwrap();
		let check = format!("check {}", site.path());
		let mut newest = None::<&str>;
		for (card, version, basis, change) in [
			(
				r#"<StringField name="title"/>"#,
				"0.2.3",
				"the first release",
				None,
			),
			(
				r#"<StringField name="title"/>"#,
				"0.2.3",
				"unchanged from 0.2.3",
				None,
			),
			(
				r#"<StringField name="title"/><p>card</p>"#,
				"0.2.4",
				"a fix to 0.2.3",
				None,
			),
			(
				r#"<StringField name="title"/><Route path="cards"/>"#,
				"0.2.5",
				"an addition to 0.2.4",
				Some("addition: `Card.bsx` mounts `/cards`"),
			),
			(
				r#"<StringField name="title"/>"#,
				"0.3.0",
				"a break from 0.2.5",
				Some("break: `Card.bsx` no longer mounts `/cards`"),
			),
		] {
			fs_ext::write(path("Card.bsx"), card).unwrap();
			let expected = format!("if released now: clean@{version}, {basis}");
			let checked = run(&mut world, host, &check).await;
			checked.as_str().xpect_contains(&expected);
			checked
				.contains("which a dependent requiring")
				.xpect_eq(basis.starts_with("a break"));
			let mut reports = vec![checked];
			if let Some(newest) = newest {
				let diff = format!("diff . --before={newest}");
				let response = call(&mut world, host, &diff).await;
				reports.push(response.text().await.unwrap());
			}
			for report in &reports {
				report.as_str().xpect_contains(&expected);
				if let Some(change) = change {
					report.as_str().xpect_contains(change);
				}
			}
			run(&mut world, host, "release .")
				.await
				.xpect_contains(&format!("clean@{version}, {basis}"));
			newest = Some(version);
		}
	}

	/// `verify` passes an unchanged release, listing the build it packages
	/// though the package ignores it, then fails a one byte change naming
	/// the file and scene it moved.
	#[beet::test]
	async fn verifies_a_release() {
		let (mut world, host, site) = site_world();
		let path = |path: &str| site.path().join(path);
		let main = fs_ext::read_to_string(path("main.bsx")).unwrap();
		fs_ext::write(
			path("main.bsx"),
			format!(
				r#"<Package name="clean" version="0.1.0"><Runtime name="web" platform="browser"/></Package>
<PackageIgnore paths=["runtime/"]/>
{main}"#
			),
		)
		.unwrap();
		fs_ext::write(path("runtime/web/browser/main.wasm"), "module").unwrap();
		fs_ext::write(path("runtime/web/browser/main.js"), "export default 1")
			.unwrap();
		run(&mut world, host, "release .")
			.await
			.xpect_contains("clean:0.1.0");
		run(&mut world, host, "verify . --release=0.1.0")
			.await
			.xpect_contains("clean reproduces")
			.xpect_contains("- runtime/web/browser/main.wasm");

		fs_ext::write(
			path("routes/about.md"),
			"+++\ntitle = \"About\"\n+++\n\n# Abouts",
		)
		.unwrap();
		let response = call(&mut world, host, "verify . --release=0.1.0").await;
		response
			.status()
			.xpect_eq(StatusCode::UNPROCESSABLE_CONTENT);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("does not reproduce")
			.xpect_contains("- file routes/about.md: ")
			.xpect_contains("- scene routes/about.md: ");
	}
}
