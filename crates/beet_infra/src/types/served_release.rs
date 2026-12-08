//! [`ServedRelease`]: the release a stage serves, and how its computes boot
//! from it.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The release a stage serves: the home package of its package store at
/// `latest`, the store being the account's public repo laid out by
/// [`EmulatorPds`]. A deploy publishes it ([`PackagePush`]) and a rollback
/// moves `latest` back to an older one, so whatever a launch does, a compute
/// boots exactly what `latest` names, pinned to its cid.
///
/// Read once per launch before anything renders ([`ensure`](Self::ensure))
/// and held on the package store's declaration, so a function's environment,
/// a task's command and a box's bootstrap pointer name the same release,
/// whichever verb renders them: a `deploy` after its push, a bare `apply`, a
/// `rollback`. A store holding no home record, one not yet deployed to, has
/// none, and a compute booting from it renders no package.
#[derive(Debug, Clone, PartialEq, Component)]
pub struct ServedRelease {
	/// The package store, the public repo the release is in, as the deploy
	/// reaches it.
	reach: PackageStoreReach,
	/// The package and its version.
	package: Package,
	/// The release record.
	record: StrongRef,
	/// Its files, the runtimes' builds among them.
	files: Files,
	/// The runtimes it ships.
	runtimes: ExportRuntimes,
	/// The one its entry runs on per platform.
	entry_runtimes: EntryRuntimes,
}

impl ServedRelease {
	/// The did a package store's repo answers for: the source directory's
	/// own ([`PackageLoader::LOCAL_DID`]), since its records are the space's
	/// bytes copied whole.
	pub fn did() -> Did {
		Did::parse(PackageLoader::LOCAL_DID).expect("a valid did")
	}

	/// The release `latest` names for the home package of `store`, `None`
	/// where the store does not exist or holds no home record or no release
	/// of it, ie it was never deployed to.
	///
	/// ## Errors
	/// Errors when the store cannot be read, or a record there does not.
	pub async fn read(reach: &PackageStoreReach) -> Result<Option<Self>> {
		// a stage's first deploy reads before its storage layer applies
		if !reach.store().store_exists().await? {
			return Ok(None);
		}
		let repo = reach.repo();
		let Some(home) = repo
			.get_record(
				&HomeRecord::COLLECTION,
				&Rkey::parse(HomeRecord::RKEY)?,
			)
			.await?
		else {
			return Ok(None);
		};
		let name = HomeRecord::accept(EntityBodyRecord::try_from(home.value)?)?
			.body()
			.get::<Home>()?
			.package;
		match repo
			.get_record(
				&ReleaseRecord::COLLECTION,
				&PackageReleaser::latest_rkey(&name),
			)
			.await?
		{
			Some(entry) => Self::of(reach.clone(), entry)?.xsome(),
			None => None,
		}
		.xok()
	}

	/// The release `record` names in `store`.
	///
	/// ## Errors
	/// Errors when the store holds no such record, or holds it with another
	/// cid.
	pub async fn find(
		reach: &PackageStoreReach,
		record: &StrongRef,
	) -> Result<Self> {
		let entry = reach
			.repo()
			.get_record(&ReleaseRecord::COLLECTION, record.uri.rkey())
			.await?
			.ok_or_else(|| bevyhow!("`{reach}` holds no {}", record.uri))?;
		if entry.cid != record.cid {
			bevybail!(
				"`{reach}` holds {} as {}, not {}",
				record.uri,
				entry.cid,
				record.cid
			);
		}
		Self::of(reach.clone(), entry)
	}

	/// The release record `entry` in `reach`.
	///
	/// ## Errors
	/// Errors when the record is no release.
	pub fn of(reach: PackageStoreReach, entry: RecordEntry) -> Result<Self> {
		let body = EntityBodyRecord::try_from(entry.value.clone())?;
		Self {
			reach,
			package: body.get::<Package>()?,
			record: entry.strong_ref(),
			files: body.try_get::<Files>()?.unwrap_or_default(),
			runtimes: body.try_get::<ExportRuntimes>()?.unwrap_or_default(),
			entry_runtimes: body
				.try_get::<EntryRuntimes>()?
				.unwrap_or_default(),
		}
		.xok()
	}

	/// The release the package store of `caller`'s stack serves, read once
	/// per launch onto its declaration: what a step reads before it
	/// renders, so every compute names it. A launch's own push sets it
	/// first, so a deploy renders what it just published.
	///
	/// ## Errors
	/// Errors when the store cannot be read.
	pub async fn ensure(caller: &AsyncEntity) -> Result<Option<Self>> {
		let found = caller
			.with_state::<PackageStoreQuery, _>(|entity, package_stores| {
				package_stores.find(entity)
			})
			.await??;
		let Some(decl) = found else {
			return Ok(None);
		};
		if let Some(served) = decl.served() {
			return served.clone().xsome().xok();
		}
		let reach = decl.reach(&caller.world()).await?;
		let served = Self::read(&reach).await?;
		match &served {
			Some(served) => {
				info!("the stage serves {}", served.describe());
				let held = served.clone();
				caller.world().entity(decl.entity()).insert(held).await?;
			}
			None => info!(
				"`{reach}` serves no release yet: a compute booting from it \
				 renders no package until a deploy publishes one"
			),
		}
		served.xok()
	}

	/// Every plain version of this release's package the store holds,
	/// oldest first: what a rollback moves through, `latest` and any
	/// prerelease left out.
	///
	/// ## Errors
	/// Errors when the store cannot be listed.
	pub async fn releases(&self) -> Result<Vec<Self>> {
		PackageReleaser::releases(&self.reach.repo(), &self.package.name)
			.await?
			.into_iter()
			.map(|entry| Self::of(self.reach.clone(), entry))
			.collect()
	}

	/// Serve `release` from here on: `latest` rewritten as a whole copy of
	/// it, what a rollback and a rollforward do, the release itself
	/// untouched.
	///
	/// ## Errors
	/// Errors when the store cannot be written.
	pub async fn serve(release: &Self) -> Result<Self> {
		let repo = release.reach.repo();
		let entry = repo
			.get_record(&ReleaseRecord::COLLECTION, release.record.uri.rkey())
			.await?
			.ok_or_else(|| bevyhow!("{} is gone", release.describe()))?;
		repo.converge_copy(
			&repo,
			&ReleaseRecord::COLLECTION,
			Rkeyed::new(
				PackageReleaser::latest_rkey(&release.package.name),
				entry.value,
			),
			&mut default(),
		)
		.await?;
		release.clone().xok()
	}

	/// One line naming the release, ie `beet-site@0.0.9 (bafy..)`.
	pub fn describe(&self) -> String {
		format!(
			"{}@{} ({})",
			self.package.name, self.package.version, self.record.cid
		)
	}

	/// The package store, as the deploy reaches it.
	pub fn reach(&self) -> &PackageStoreReach { &self.reach }

	/// The package and its version.
	pub fn package(&self) -> &Package { &self.package }

	/// The release record.
	pub fn record(&self) -> &StrongRef { &self.record }

	/// The uri a process boots the release from, ie
	/// `at://did:web:localhost/beet-site@0.0.9?pds=s3://..`.
	pub fn package_uri(&self) -> PackageUri {
		PackageUri {
			did: Self::did(),
			space: None,
			name: self.package.name.clone(),
			variant: PackageVariant::Version(self.package.version.clone()),
			pds: Some(Box::new(self.reach.uri().clone())),
		}
	}

	/// What a process booting the release is launched with: its package uri
	/// and the cid it must hash to.
	pub fn bootstrap(&self) -> BootstrapConfig {
		BootstrapConfig {
			package: Some(StoreUri::Atproto(self.package_uri())),
			package_cid: Some(self.record.cid.clone()),
			..default()
		}
	}

	/// The build of the runtime a compute on `platform` runs: the one named
	/// `runtime`, else the entry's for the platform, answered with its main
	/// file's path in the package and its blob.
	///
	/// ## Errors
	/// Errors when the release ships no such runtime, or its build is no
	/// file of the release.
	pub fn runtime(
		&self,
		platform: Platform,
		runtime: Option<&RuntimeName>,
	) -> Result<(FwdPath, BlobRef)> {
		let name = match runtime {
			Some(name) => name.clone(),
			None => match self.entry_runtimes.get(platform) {
				Some(entry) if entry.dependency.is_none() => entry.name.clone(),
				Some(entry) => bevybail!(
					"{} runs on `{}` from its dependency `{}`, and a deploy \
					 ships the package's own runtimes: declare one under its \
					 `<Package>`",
					self.describe(),
					entry.name,
					entry
						.dependency
						.as_ref()
						.map(|dep| dep.as_str())
						.unwrap_or_default()
				),
				None => bevybail!(
					"{} declares no runtime for `{platform}`: declare one under \
					 its `<Package>`, ie `<Runtime name=\"server\" \
					 platform=\"{platform}\" features={{[..]}}/>`",
					self.describe()
				),
			},
		};
		let declared = self.runtimes.get(&name, platform).ok_or_else(|| {
			bevyhow!(
				"{} ships no runtime `{name}` for `{platform}`",
				self.describe()
			)
		})?;
		let main =
			declared.files().into_iter().next().ok_or_else(|| {
				bevyhow!("a `{platform}` runtime has no files")
			})?;
		let blob = self.files.0.get(&main).cloned().ok_or_else(|| {
			bevyhow!(
				"{} names `{main}`, the build of its runtime `{name}`, but \
				 holds no such file: build it before the push, \
				 `<NativeRuntime package=\"..\"/>`",
				self.describe()
			)
		})?;
		(main, blob).xok()
	}

	/// The bytes of the runtime build [`runtime`](Self::runtime) names, read
	/// from the package store and verified against the cid the release names
	/// them by.
	///
	/// ## Errors
	/// Errors as [`runtime`](Self::runtime) does, when the store cannot be
	/// read, and when its bytes hash to another cid.
	pub async fn runtime_bytes(
		&self,
		platform: Platform,
		runtime: Option<&RuntimeName>,
	) -> Result<(BlobRef, Vec<u8>)> {
		let (_, blob) = self.runtime(platform, runtime)?;
		let bytes = self
			.reach
			.store()
			.get(&Self::blob_key(&blob))
			.await?
			.to_vec();
		let found = Cid::new(blob.cid.codec(), &bytes);
		if found != blob.cid {
			bevybail!(
				"{} names the runtime blob {}, but the store answers bytes \
				 hashing to {found}",
				self.describe(),
				blob.cid
			);
		}
		(blob, bytes).xok()
	}

	/// The key of a runtime's build in the package store, the blob `blob`
	/// as the repo lays it out: what a box downloads before any beet code
	/// runs.
	pub fn blob_key(blob: &BlobRef) -> FwdPath {
		EmulatorPds::blob_key(&blob.cid)
	}
}

#[cfg(test)]
impl ServedRelease {
	/// Publish `todos` at `version`, with a `linux-x64` runtime whose build is
	/// the bytes `elf`, into `store` as its home, answering the release.
	pub(crate) async fn publish_test(
		reach: &PackageStoreReach,
		version: &str,
	) -> StrongRef {
		let source = BlobStore::temp();
		source
			.insert(
				&fwd_path!("todos/main.bsx"),
				format!(
					r#"<Package name="todos" version="{version}"><Runtime name="server" platform="linux-x64"/></Package>"#
				),
			)
			.await
			.unwrap();
		source
			.insert(&fwd_path!("todos/runtime/server/linux-x64/main"), "elf")
			.await
			.unwrap();
		let pds = PackageLoader::local_pds(&source);
		let compiled = PackageCompiler::new(
			DocParsers::of(&ScenePlugin.into_world()),
			pds.clone(),
		)
		.compile(&source, &fwd_path!("todos/main.bsx"))
		.await
		.unwrap();
		let releaser = PackageReleaser::new(pds).with_public(reach.repo());
		let released =
			releaser.release(&compiled.package_record).await.unwrap();
		releaser.publish(&released.record, true).await.unwrap();
		released.record
	}

	/// `todos@1.0.0` as a fresh memory store serves it.
	pub(crate) async fn test() -> Self {
		Self::test_at(
			StoreUri::parse(&format!(
				"memory://served-release-{}",
				uuid_ext::now_v7()
			))
			.unwrap(),
		)
		.await
	}

	/// `todos@1.0.0` as a store its computes boot from as `uri` serves it,
	/// the deploy reaching it as a fresh store in memory.
	pub(crate) async fn test_at(uri: StoreUri) -> Self {
		let reach = PackageStoreReach::new(uri, BlobStore::temp());
		Self::publish_test(&reach, "1.0.0").await;
		Self::read(&reach).await.unwrap().unwrap()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A store's home package at `latest` is what it serves, booted by its
	/// package uri pinned to the release's cid, its native runtime's build a
	/// blob of the repo; a store never deployed to serves nothing.
	#[beet_core::test]
	async fn reads_the_home_package_at_latest() {
		let store = StoreUri::parse("memory://served-release").unwrap();
		let reach = PackageStoreReach::of_uri(store.clone()).unwrap();
		ServedRelease::read(&reach).await.unwrap().xpect_none();
		let record = ServedRelease::publish_test(&reach, "1.0.0").await;
		let served = ServedRelease::read(&reach).await.unwrap().unwrap();
		served.record().cid.clone().xpect_eq(record.cid.clone());
		let bootstrap = served.bootstrap();
		bootstrap.package.unwrap().to_string().xpect_eq(
			"at://did:web:localhost/todos@1.0.0?pds=memory://served-release",
		);
		bootstrap.package_cid.unwrap().xpect_eq(record.cid.clone());
		let (main, blob) = served.runtime(Platform::LinuxX64, None).unwrap();
		main.to_string().xpect_eq("runtime/server/linux-x64/main");
		reach
			.store()
			.get(&ServedRelease::blob_key(&blob))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"elf".to_vec());
		served
			.runtime(Platform::LinuxArm64, None)
			.unwrap_err()
			.to_string()
			.xpect_contains("declares no runtime for `linux-arm64`");
	}

	/// The releases a store holds are what a rollback moves through, and
	/// serving an older one rewrites `latest` alone, so the store then
	/// serves it and a newer release is still there to roll forward to.
	#[beet_core::test]
	async fn serves_an_older_release() {
		let store = StoreUri::parse("memory://served-rollback").unwrap();
		let reach = PackageStoreReach::of_uri(store.clone()).unwrap();
		let first = ServedRelease::publish_test(&reach, "1.0.0").await;
		let second = ServedRelease::publish_test(&reach, "1.1.0").await;
		let served = ServedRelease::read(&reach).await.unwrap().unwrap();
		served.record().cid.clone().xpect_eq(second.cid.clone());
		let releases = served.releases().await.unwrap();
		// what the store serves is its `latest` copy: one release by cid,
		// another by uri, so a rollback finds it by cid
		releases[1]
			.record()
			.uri
			.xpect_not_eq(served.record().uri.clone());
		releases
			.iter()
			.map(|release| release.record().cid.clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![first.cid.clone(), second.cid.clone()]);
		ServedRelease::serve(&releases[0]).await.unwrap();
		ServedRelease::read(&reach)
			.await
			.unwrap()
			.unwrap()
			.record()
			.cid
			.clone()
			.xpect_eq(first.cid);
		served.releases().await.unwrap().len().xpect_eq(2);
	}
}
