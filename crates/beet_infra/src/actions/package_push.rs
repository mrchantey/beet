//! Publishing a package into a stack's package store, as a deploy step.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// `<PackagePush package="site"/>`: the deploy's publish, three verbs in
/// order. The package is compiled into its own directory's `.beet/pds/`, the
/// one a launch of it compiles into too, so an edit an editor kept there
/// ships; its branch is released in its space there; and the release is
/// published into the stack's package store ([`PackageStoreBlock`]), the
/// account's public repo laid out by [`EmulatorPds`], as the store's home
/// package. Every scene and blob is written by cid and skipped where the
/// store already holds it intact, a held blob that does not hash to its cid
/// rewritten ([`EmulatorPds::repair_blobs`]), the release is created and
/// never put, then `latest` moves to it.
///
/// The push picks the version ([`PackageReleaser::release_next`]), the
/// declared `<Package version>` a floor: content the newest release already
/// holds is that release again, and changed content is the declared version
/// where it is newer than every release, else the newest's next patch. So a
/// change ships with no bump, and a person bumps the minor or major by
/// declaring it. What the stage serves is its home package at `latest`
/// ([`ServedRelease`]), which never names a prerelease, so a prerelease is
/// refused before anything is published.
///
/// The release is held on the store's declaration for the steps after it:
/// the apply renders each compute booting it, and [`LightsailRelease`] rolls
/// a box onto it. Declare it after the steps building what the package
/// ships ([`NativeRuntime`], [`WasmRuntime`], a [`Derive`]) and before the
/// full apply:
///
/// ```bsx
/// <TofuApply layer="storage"/>
/// <NativeRuntime package="site"/>
/// <WasmRuntime package="site"/>
/// <PackagePush package="site"/>
/// <TofuApply/>
/// ```
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn PackagePush(
	/// The package's directory, holding its entry, workspace relative.
	#[field(required)]
	package: WsPath,
	/// The entry document within it, where the directory holds several.
	#[field]
	entry: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let decl = cx
		.caller
		.with_state::<PackageStoreQuery, _>(|entity, package_stores| {
			package_stores.get(entity)
		})
		.await??;
	let reach = decl.reach(&cx.caller).await?;
	let (parsers, registration) = cx
		.world()
		.with(|world: &mut World| {
			(DocParsers::of(world), CrateRegistration::primary(world))
		})
		.await;

	// compile into the package's own compiled form
	let source = BlobStore::new(FsStore::new(package.into_abs()));
	let entry = FwdPath::new(entry.as_deref().unwrap_or_default())?;
	let entry = PackageCompiler::entry_in(&parsers, &source, &entry).await?;
	let pds = PackageLoader::writable_pds(&source)?;
	let pds_store = source.with_subfolder(PackageLoader::PDS_FOLDER);
	let compiled = PackagePush::compile(
		parsers,
		registration,
		pds.clone(),
		&source,
		&entry,
	)
	.await?;
	info!("{compiled}");
	// the commit the package record names, best effort: a push from outside
	// a git checkout ships anyway
	match &compiled.source_commit {
		Some(commit) if commit.dirty => {
			warn!("pushing uncommitted changes over {commit}")
		}
		Some(commit) => info!("pushing {commit}"),
		None => warn!("pushing from no git commit"),
	}
	PackagePush::refuse_prerelease(&compiled.package)?;

	// release in the space at the version picked, then publish into the
	// store as its home
	let releaser = PackageReleaser::new(pds)
		.with_directory(PdsDirectory::network_or_offline())
		.with_public(reach.repo());
	let published =
		match releaser.release_next(&compiled.package_record).await? {
			NextRelease::Space(released) => {
				info!("{released}");
				let published =
					releaser.publish(&released.record, true).await?;
				info!("{published}");
				published.record
			}
			// published already, from this checkout or another: served again,
			// which after a rollback is a rollforward
			NextRelease::Published(record) => {
				let release = ServedRelease::find(&reach, &record).await?;
				info!("{} holds this content already", release.describe());
				ServedRelease::serve(&release).await?;
				record
			}
		};

	// a blob the publish skipped, the store holding its key, is checked
	// against the copy compiled here, so an altered one is rewritten
	let repaired =
		EmulatorPds::repair_blobs(&reach.store(), &pds_store).await?;
	if !repaired.is_empty() {
		info!("rewrote {} altered blobs in `{reach}`", repaired.len());
	}

	let served = ServedRelease::read(&reach).await?.ok_or_else(|| {
		bevyhow!("`{reach}` serves nothing after publishing to it")
	})?;
	if served.record().cid != published.cid {
		bevybail!(
			"`{reach}` serves {} after publishing {}",
			served.describe(),
			published.cid
		);
	}
	info!("the stage now serves {}", served.describe());
	cx.world().entity(decl.entity()).insert(served).await?;
	Pass(cx.input).xok()
}

impl PackagePush {
	/// A push of the package whose directory is `package`.
	pub fn new(package: impl Into<WsPath>) -> Self {
		Self {
			package: Some(package.into()),
			entry: None,
		}
	}

	/// Compile the package `entry` of `source` names into `pds`, its
	/// compiled form, again where another compile of it wrote between this
	/// one's read and its write, ie the launch's own watch recompiling a
	/// source a `<Derive/>` just rewrote.
	async fn compile(
		parsers: DocParsers,
		registration: Option<CrateRegistration>,
		pds: Pds,
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<CompileReport> {
		PackageCompiler::new(parsers, pds)
			.with_directory(PdsDirectory::network_or_offline())
			.with_registration(registration)
			.compile_current(source, entry)
			.await
	}

	/// Refuse a prerelease, which `latest` never names, so a stage would
	/// never serve it.
	fn refuse_prerelease(package: &Package) -> Result {
		if package.version.is_prerelease() {
			bevybail!(
				"`{}@{}` is a prerelease, which a stage never serves: its \
				 package store serves `latest`, the newest plain version",
				package.name,
				package.version
			);
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;
	use beet_scene::prelude::*;

	/// A package directory under `target/` so the push names it workspace
	/// relative, at `version` with its index page reading `page`.
	fn package(version: &str, page: &str) -> (TempDir, WsPath) {
		let dir = TempDir::new_ws().unwrap();
		let site = dir.path().join("site");
		fs_ext::write(
			site.join("main.bsx"),
			format!(r#"<Package name="site" version="{version}"/><p>hi</p>"#),
		)
		.unwrap();
		fs_ext::write(site.join("routes/index.md"), format!("# {page}"))
			.unwrap();
		(dir, site.into_ws_path().unwrap())
	}

	/// Run the push of `site` into the stack's memory package store.
	async fn push(site: &WsPath, store: &StoreUri) -> Result<ServedRelease> {
		let store = store.clone();
		push_into(site, (), move |world, stack| {
			world.spawn((
				ChildOf(stack),
				StoreUriBlock::new("package", store),
				PackageStoreBlock,
			));
		})
		.await
	}

	/// Run the push of `site` into the package store `declare` spawns
	/// beneath the stack, the stack carrying `scope`.
	async fn push_into(
		site: &WsPath,
		scope: impl Bundle,
		declare: impl FnOnce(&mut World, Entity),
	) -> Result<ServedRelease> {
		let mut world =
			(AsyncPlugin, BootstrapPlugin, InfraPlugin).into_world();
		let stack = world
			.spawn((Stack::new(stack_name!("app")), ExchangeSequence, scope))
			.id();
		declare(&mut world, stack);
		world.spawn((ChildOf(stack), PackagePush::new(site.clone())));
		world
			.entity_mut(stack)
			.call::<Request, Outcome<Request, Response>>(Request::get(""))
			.await?;
		world
			.query_filtered::<&ServedRelease, With<PackageStoreBlock>>()
			.single(&world)?
			.clone()
			.xok()
	}

	/// A push's compile lands though another compile of its directory wrote
	/// the branch record between the push's read and its write, as a
	/// launch's own watch recompiles the package when a `<Derive/>` before
	/// the push rewrites one of its sources. The push's write waits at a
	/// gate until the other has landed, so the race is the case, every run.
	///
	/// REGRESSION: the push compiled once, so the site's `local` failed on
	/// its branch record when `<Derive/>` regenerated its social cards.
	#[beet_core::test]
	async fn lands_beside_another_compile() {
		let (_dir, site) = package("1.0.0", "Hello");
		let source = BlobStore::new(FsStore::new(site.into_abs()));
		let mut world =
			(AsyncPlugin, BootstrapPlugin, InfraPlugin).into_world();
		let parsers = DocParsers::of(&world);
		let registration = CrateRegistration::primary(&mut world);
		let entry = PackageCompiler::entry_in(
			&parsers,
			&source,
			&FwdPath::new("").unwrap(),
		)
		.await
		.unwrap();
		let pds = PackageLoader::writable_pds(&source).unwrap();
		let (gated, gate) = pds.gated(BranchRecord::COLLECTION);
		let other = async {
			gate.arrived().await;
			let landed = PackageCompiler::new(parsers.clone(), pds.clone())
				.compile(&source, &entry)
				.await;
			gate.open();
			landed
		};
		let (pushed, other) = beet_core::exports::futures_lite::future::zip(
			PackagePush::compile(
				parsers.clone(),
				registration,
				gated,
				&source,
				&entry,
			),
			other,
		)
		.await;
		other.unwrap().written.is_empty().xpect_false();
		pushed.unwrap().wrote_nothing().xpect_true();
	}

	/// A declared native runtime built into the package ships as a file of
	/// its release, whatever the workspace ignores, so a compute reads its
	/// blob.
	#[beet_core::test]
	async fn ships_a_built_native_runtime() {
		let store = StoreUri::parse("memory://package-push-runtime").unwrap();
		let _held = BlobStore::from_uri(&store).unwrap();
		let dir = TempDir::new_ws().unwrap();
		let site = dir.path().join("site");
		fs_ext::write(
			site.join("main.bsx"),
			r#"<Package name="site" version="1.0.0"><Runtime name="server" platform="linux-x64"/></Package><p>hi</p>"#,
		)
		.unwrap();
		fs_ext::write(site.join("runtime/server/linux-x64/main"), "elf")
			.unwrap();
		let served = push(&site.into_ws_path().unwrap(), &store).await.unwrap();
		served
			.runtime_bytes(Platform::LinuxX64, None)
			.await
			.unwrap()
			.1
			.xpect_eq(b"elf".to_vec());
	}

	/// A push over a store whose blobs were altered rewrites each, so the
	/// release it serves again reads back whole.
	///
	/// REGRESSION: a push skipped every blob whose key the store held, so an
	/// unchanged release never repaired its bucket and every boot failed.
	#[beet_core::test]
	async fn repairs_altered_blobs() {
		let store = StoreUri::parse("memory://package-push-repair").unwrap();
		let held = BlobStore::from_uri(&store).unwrap();
		let dir = TempDir::new_ws().unwrap();
		let site = dir.path().join("site");
		fs_ext::write(
			site.join("main.bsx"),
			r#"<Package name="site" version="1.0.0"><Runtime name="server" platform="linux-x64"/></Package><p>hi</p>"#,
		)
		.unwrap();
		fs_ext::write(site.join("runtime/server/linux-x64/main"), "elf")
			.unwrap();
		let site = site.into_ws_path().unwrap();
		let first = push(&site, &store).await.unwrap();
		let blobs = held
			.list()
			.await
			.unwrap()
			.into_iter()
			.filter(|path| path.as_str().starts_with("blobs/"))
			.collect::<Vec<_>>();
		blobs.len().xpect_greater_than(1);
		for path in &blobs {
			held.insert(path, "altered").await.unwrap();
		}
		let served = push(&site, &store).await.unwrap();
		served.xpect_eq(first);
		for path in &blobs {
			let cid =
				Cid::parse(path.as_str().trim_start_matches("blobs/")).unwrap();
			Cid::new(cid.codec(), &held.get(path).await.unwrap()).xpect_eq(cid);
		}
		served
			.runtime_bytes(Platform::LinuxX64, None)
			.await
			.unwrap()
			.1
			.xpect_eq(b"elf".to_vec());
	}

	/// A push publishes the package as the store's home at `latest`, which
	/// the stage then serves. The declared version is a floor: unchanged
	/// content is the same release, from this checkout or another, changed
	/// content the next patch, a newer declared version itself, and a
	/// prerelease is refused before anything is written.
	#[beet_core::test]
	async fn publishes_the_release_the_stage_serves() {
		let store = StoreUri::parse("memory://package-push-test").unwrap();
		let _held = BlobStore::from_uri(&store).unwrap();
		let (_dir, site) = package("1.0.0", "hi");
		let first = push(&site, &store).await.unwrap();
		first.describe().xpect_contains("site@1.0.0");
		ServedRelease::read(&PackageStoreReach::of_uri(store.clone()).unwrap())
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(first.clone());
		// the source directory's own compiled form holds the release too
		fs_ext::exists(site.into_abs().join(".beet/pds/space"))
			.unwrap()
			.xpect_true();
		push(&site, &store).await.unwrap().xpect_eq(first.clone());

		// changed content at the same declared version is the next patch
		fs_ext::write(site.into_abs().join("routes/index.md"), "# changed")
			.unwrap();
		let changed = push(&site, &store).await.unwrap();
		changed.describe().xpect_contains("site@1.0.1");
		// another checkout of the same content serves that release again
		let (_dir, checkout) = package("1.0.0", "changed");
		push(&checkout, &store).await.unwrap().xpect_eq(changed);

		let (_dir, newer) = package("1.1.0", "hi");
		push(&newer, &store)
			.await
			.unwrap()
			.describe()
			.xpect_contains("site@1.1.0");
		let (_dir, pre) = package("2.0.0-rc.1", "hi");
		push(&pre, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is a prerelease");
	}

	/// Beneath a `WranglerDev` an R2 package store is the local bucket's
	/// directory, reached with no token, while the release still names the
	/// bucket by the uri a native compute reads it through.
	#[cfg(feature = "cloudflare_block")]
	#[beet_core::test]
	async fn publishes_into_a_local_bucket() {
		let (_dir, site) = package("1.0.0", "hi");
		let label = "push-local";
		let bucket_dir =
			WranglerDev::bucket_dir(&format!("app--dev--{label}")).unwrap();
		let served = push_into(
			&site,
			(WranglerDev, CloudflareAccount::new("acct123")),
			|world, stack| {
				let bucket = world
					.spawn((
						ChildOf(stack),
						R2BucketBlock::new(label).with_accept_data_loss(true),
						PackageStoreBlock,
					))
					.id();
				world.spawn((
					ChildOf(stack),
					CloudflareWorkerBlock::new("hello"),
					R2BucketRef(bucket),
				));
			},
		)
		.await;
		let empty = fs_ext::is_dir_empty(&bucket_dir);
		fs_ext::remove(&bucket_dir).ok();
		served
			.unwrap()
			.reach()
			.uri()
			.to_string()
			.xpect_starts_with("s3://app--dev--push-local?endpoint=")
			.xpect_contains("&profile=push-local");
		empty.unwrap().xpect_false();
	}
}
