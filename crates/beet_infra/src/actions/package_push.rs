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
/// store already holds it, the release is created and never put, then
/// `latest` moves to it.
///
/// What the stage serves is its home package at `latest`
/// ([`ServedRelease`]), so a push that would not become it is refused before
/// anything is published: a prerelease, which `latest` never names, and a
/// version older than the one served, which is a rollback's to choose. A
/// version already published with other bytes is refused by the publish, a
/// release being immutable, so a change ships under a new version.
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
	let (decl, root) = cx
		.caller
		.with_state::<PackageStoreQuery, _>(|entity, package_stores| {
			package_stores
				.get(entity)
				.map(|decl| (decl.entity(), decl.root().clone()))
		})
		.await??;
	let (parsers, registration) = cx
		.world()
		.with(|world: &mut World| {
			(DocParsers::of(world), CrateRegistration::primary(world))
		})
		.await;

	// the checkout this deploy runs from, best effort: a push from outside a
	// git checkout says why and ships anyway
	match DeploySource::read(&AbsPath::workspace_root()).await {
		source @ DeploySource::Unknown { .. } => {
			warn!("pushing from an {source}")
		}
		source => info!("pushing from {source}"),
	}

	// compile into the package's own compiled form
	let source = BlobStore::new(FsStore::new(package.into_abs()));
	let entry = FwdPath::new(entry.as_deref().unwrap_or_default())?;
	let entry = PackageCompiler::entry_in(&parsers, &source, &entry).await?;
	let pds = PackageLoader::writable_pds(&source)?;
	let compiled = PackageCompiler::new(parsers, pds.clone())
		.with_directory(PdsDirectory::network_or_offline())
		.with_registration(registration)
		.compile(&source, &entry)
		.await?;
	info!("{compiled}");
	PackagePush::check_served(&compiled.package, &root).await?;

	// release in the space, then publish into the store as its home
	let releaser = PackageReleaser::new(pds)
		.with_directory(PdsDirectory::network_or_offline())
		.with_public(ServedRelease::repo(&root)?);
	let released = releaser.release(&compiled.package_record).await?;
	info!("{released}");
	let published = releaser.publish(&released.record, true).await?;
	info!("{published}");

	let served = ServedRelease::read(&root).await?.ok_or_else(|| {
		bevyhow!("`{root}` serves nothing after publishing to it")
	})?;
	if served.record().cid != published.record.cid {
		bevybail!(
			"`{root}` serves {} after publishing {}",
			served.describe(),
			published.record.cid
		);
	}
	info!("the stage now serves {}", served.describe());
	cx.world().entity(decl).insert(served).await?;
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

	/// A push of `package` into `root` publishing a version `latest` names
	/// once published: a plain version no older than the one served.
	async fn check_served(package: &Package, root: &StoreUri) -> Result {
		if package.version.is_prerelease() {
			bevybail!(
				"`{}@{}` is a prerelease, which a stage never serves: its \
				 package store serves `latest`, the newest plain version",
				package.name,
				package.version
			);
		}
		if let Some(served) = ServedRelease::read(root).await?
			&& served.package().name == package.name
			&& served.package().version > package.version
		{
			bevybail!(
				"`{root}` serves {}, newer than `{}`: give the package a \
				 newer version, or move the stage back to an older release \
				 with the stack's `rollback` verb",
				served.describe(),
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

	/// A package directory under `target/` so the push names it workspace
	/// relative, at `version`.
	fn package(version: &str) -> (TempDir, WsPath) {
		let dir = TempDir::new_ws().unwrap();
		let site = dir.path().join("site");
		fs_ext::write(
			site.join("main.bsx"),
			format!(r#"<Package name="site" version="{version}"/><p>hi</p>"#),
		)
		.unwrap();
		fs_ext::write(site.join("routes/index.md"), "# hi").unwrap();
		(dir, site.into_ws_path().unwrap())
	}

	/// Run the push of `site` into the stack's memory package store.
	async fn push(site: &WsPath, store: &StoreUri) -> Result<ServedRelease> {
		let mut world =
			(AsyncPlugin, BootstrapPlugin, InfraPlugin).into_world();
		world
			.spawn((Stack::new("app"), ExchangeSequence, children![
				(
					StoreUriBlock::new("package", store.clone()),
					PackageStoreBlock
				),
				PackagePush::new(site.clone()),
			]))
			.call::<Request, Outcome<Request, Response>>(Request::get(""))
			.await?;
		world
			.query_filtered::<&ServedRelease, With<PackageStoreBlock>>()
			.single(&world)?
			.clone()
			.xok()
	}

	/// A push publishes the package as the store's home at `latest`, which
	/// the stage then serves; again unchanged, a newer version moves it, and
	/// an older one or a prerelease is refused before anything is written.
	#[beet_core::test]
	async fn publishes_the_release_the_stage_serves() {
		let store = StoreUri::parse("memory://package-push-test").unwrap();
		let _held = BlobStore::from_uri(&store).unwrap();
		let (_dir, site) = package("1.0.0");
		let first = push(&site, &store).await.unwrap();
		first.describe().xpect_contains("site@1.0.0");
		ServedRelease::read(&store)
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(first.clone());
		// the source directory's own compiled form holds the release too
		fs_ext::exists(site.into_abs().join(".beet/pds/space"))
			.unwrap()
			.xpect_true();
		push(&site, &store).await.unwrap().xpect_eq(first.clone());

		let (_dir, newer) = package("1.1.0");
		push(&newer, &store)
			.await
			.unwrap()
			.describe()
			.xpect_contains("site@1.1.0");
		let (_dir, older) = package("1.0.5");
		push(&older, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("newer than `1.0.5`");
		let (_dir, pre) = package("2.0.0-rc.1");
		push(&pre, &store)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is a prerelease");
	}
}
