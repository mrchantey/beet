//! [`PackageReleaser`]: a package record frozen as a release in the package's
//! space, and a release published to the account's public repo.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The two verbs after a compile. *Release* freezes a package record under its
/// version in the package's space: its body copied whole into a
/// [`ReleaseRecord`], created and never put, so a version cannot be
/// rewritten, each document its branch patches frozen as its patches
/// resolve it ([`SceneRef::patched`]), the patches staying on the branch. *Publish* copies a release from the space to the account's
/// public repo byte for byte, with every scene it names and every blob, so
/// the copy's cid is the space's and the two are known to agree by comparing
/// cids. A release never published stays private.
///
/// Both work through one scoped [`Pds`], the account's, reading a space or
/// the public repo by the scope a record's uri names, and a dry run is the
/// same run over [`Pds::dry`]. Both report each write as a converge does, so
/// a second run reads `unchanged` throughout.
///
/// A path dependency within the same account is released first, and the
/// release pins it to that release, its did and its version (design item
/// 25); a publish publishes it first, so a published release never depends
/// on a private one. A path beside another account's address is the address
/// for everyone else, so a release pins the release the address resolves
/// to, refusing one whose scenes and files are not the path's. A dependency
/// by address alone keeps the pin its compile wrote. Two refusals keep a
/// release loadable (design item 107): a release refuses a `#branch`
/// dependency, whose pin goes stale at its next compile, and a publish
/// refuses a dependency on a release that is not itself published, which an
/// anonymous runtime could not read.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_scene::prelude::*;
/// # async_ext::block_on(async {
/// let source = BlobStore::temp();
/// source
/// 	.insert(&fwd_path!("todos/main.bsx"), r#"<Package name="todos" version="1.0.0"/>"#)
/// 	.await?;
/// let pds = PackageLoader::local_pds(&source);
/// let compiled = PackageCompiler::new(DocParsers::of(&ScenePlugin.into_world()), pds.clone())
/// 	.compile(&source, &fwd_path!("todos/main.bsx"))
/// 	.await?;
/// let releaser = PackageReleaser::new(pds);
/// let release = releaser.release(&compiled.package_record).await?;
/// release.record.uri.to_string().xpect_contains("/org.beet.release/todos:1.0.0");
/// let published = releaser.publish(&release.record, false).await?;
/// published.record.cid.xpect_eq(release.record.cid);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct PackageReleaser {
	pds: Pds,
	/// Where a publish writes, the account's own public repo when `None`.
	public: Option<Pds>,
	/// Where another account's repos are read, a dependency's.
	directory: PdsDirectory,
}

impl PackageReleaser {
	/// The rkey suffix of a package's newest release with no prerelease,
	/// `<package>:latest`, the one release rkey written by put.
	pub const LATEST: &'static str = "latest";

	/// A releaser over the account `pds` is a repo of.
	pub fn new(pds: Pds) -> Self {
		Self {
			pds,
			public: None,
			directory: default(),
		}
	}

	/// Publish into `public` rather than the account's own public repo: a
	/// deploy's package store, a bucket laid out as a public repo
	/// ([`EmulatorPds`]), its records the same bytes and cids as the space's.
	pub fn with_public(mut self, public: Pds) -> Self {
		self.public = Some(public);
		self
	}

	/// The repo a publish writes.
	fn public(&self) -> Result<Pds> {
		match &self.public {
			Some(public) => public.clone().xok(),
			None => self.pds.public(),
		}
	}

	/// Read another account's repos, a dependency's, through `directory`.
	pub fn with_directory(mut self, directory: PdsDirectory) -> Self {
		self.directory = directory;
		self
	}

	/// The resolver of this account's dependencies.
	fn resolver(&self) -> PackageResolver {
		PackageResolver::new(self.pds.clone(), self.directory.clone())
	}

	/// The rkey of `package`'s `latest` release.
	pub fn latest_rkey(package: &PackageName) -> Rkey {
		Rkey::parse(&format!("{package}:{}", Self::LATEST))
			.expect("a package name is rkey safe")
	}

	/// Freeze the package record `package_record` names as a release at its
	/// version, in the space it lives in. A version already released with
	/// the same cid is `unchanged`; one released with another cid is refused,
	/// naming the version and both cids. A version with no prerelease newer
	/// than the current `latest` is then copied whole to `latest`.
	///
	/// ## Errors
	/// Errors when the package record moved past `package_record`, when a
	/// path dependency is unresolved or of another account, and on the
	/// refusal above.
	pub fn release<'a>(
		&'a self,
		package_record: &'a StrongRef,
	) -> LifetimeSendBoxedFuture<'a, Result<ReleaseReport>> {
		Box::pin(async move {
			let frozen = self.freeze(package_record).await?;
			let version = frozen.package.version.clone();
			self.create(frozen, version).await
		})
	}

	/// Release the package record `package_record` names at the version a
	/// deploy picks for it, its declared version a floor. Where its content
	/// (its files, its scenes as its patches resolve them and its
	/// declarations, not when it compiled or its version) is the newest
	/// release's, that release: the space's
	/// unchanged, else the public repo's, already published. Else a new
	/// release, at its declared version where that is newer than every
	/// release, else the newest's next patch. So a changed package releases
	/// without a bump, an unchanged one releases nothing, and a person bumps
	/// the minor or major by declaring it.
	///
	/// ## Errors
	/// Errors as [`release`](Self::release) does, and when a repo cannot be
	/// listed.
	pub async fn release_next(
		&self,
		package_record: &StrongRef,
	) -> Result<NextRelease> {
		let frozen = self.freeze(package_record).await?;
		let name = frozen.package.name.clone();
		// the newest of each repo, the space's where both hold one version
		let newest = [
			Self::releases(&self.public()?, &name)
				.await?
				.pop()
				.map(|entry| (entry, false)),
			Self::releases(&frozen.space, &name)
				.await?
				.pop()
				.map(|entry| (entry, true)),
		]
		.into_iter()
		.flatten()
		.max_by(|(a, _), (b, _)| Self::version_of(a).cmp(&Self::version_of(b)));
		let Some((newest, in_space)) = newest else {
			let version = frozen.package.version.clone();
			return self.create(frozen, version).await.map(NextRelease::Space);
		};
		let newest_version = Self::version_of(&newest);
		if PackageContent::of(&frozen.body)?
			== PackageContent::of(&EntityBodyRecord::try_from(
				newest.value.clone(),
			)?)? {
			return match in_space {
				true => Self::unchanged(frozen, newest)
					.await
					.map(NextRelease::Space),
				false => NextRelease::Published(newest.strong_ref()).xok(),
			};
		}
		let version = match frozen.package.version > newest_version {
			true => frozen.package.version.clone(),
			false => newest_version.next_patch(),
		};
		self.create(frozen, version).await.map(NextRelease::Space)
	}

	/// Every release of `package` in `repo` with no prerelease, oldest first,
	/// `latest` left out.
	///
	/// ## Errors
	/// Errors when the repo cannot be listed or a release has no version.
	pub async fn releases(
		repo: &Pds,
		package: &PackageName,
	) -> Result<Vec<RecordEntry>> {
		let prefix = format!("{package}:");
		let mut releases = repo
			.list_records(&ReleaseRecord::COLLECTION)
			.await?
			.into_iter()
			.filter(|entry| {
				entry
					.uri
					.rkey()
					.as_str()
					.strip_prefix(&prefix)
					.is_some_and(|version| version != Self::LATEST)
			})
			.map(|entry| {
				let version = EntityBodyRecord::try_from(entry.value.clone())?
					.get::<Package>()?
					.version;
				(version, entry).xok()
			})
			.collect::<Result<Vec<_>>>()?
			.into_iter()
			.filter(|(version, _)| !version.is_prerelease())
			.collect::<Vec<_>>();
		releases.sort_by(|(a, _), (b, _)| a.cmp(b));
		releases
			.into_iter()
			.map(|(_, entry)| entry)
			.collect::<Vec<_>>()
			.xok()
	}

	/// The version a release record holds, the implicit one where it holds
	/// none, which [`releases`](Self::releases) has already refused.
	fn version_of(entry: &RecordEntry) -> Version {
		EntityBodyRecord::try_from(entry.value.clone())
			.and_then(|body| body.get::<Package>())
			.map(|package| package.version)
			.unwrap_or_default()
	}

	/// The release body of the package record `package_record` names, each
	/// path dependency released first and pinned to its release.
	async fn freeze(&self, package_record: &StrongRef) -> Result<Frozen> {
		let space = self.pds.scoped(package_record.uri.scope().clone())?;
		// the space a release is created in exists before its first write
		space.create_space().await?;
		let entry = Self::read_exact(
			&space,
			&PackageRecord::COLLECTION,
			package_record,
		)
		.await?;
		let mut body = EntityBodyRecord::try_from(entry.value)?;
		let package = body.get::<Package>()?;

		// each document as its branch's patches resolve it, the patches
		// staying on the branch
		if let Some(scenes) = body.try_get::<Scenes>()?
			&& scenes.0.values().any(|scene| scene.patched.is_some())
		{
			let load_sets = body
				.try_get::<LoadSets>()?
				.unwrap_or_default()
				.frozen(&scenes)?;
			body.insert(&load_sets)?;
			body.insert(&Scenes(
				scenes
					.0
					.into_iter()
					.map(|(path, scene)| (path, scene.frozen()))
					.collect(),
			))?;
		}

		// path dependencies first, each pinned to its release, and every
		// dependency a release
		let mut dependencies = Vec::new();
		if let Some(mut declared) = body.try_get::<Dependencies>()? {
			for (key, dependency) in declared.0.iter_mut() {
				if let Some(released) =
					self.release_dependency(&package, key, dependency).await?
				{
					dependencies.push(released);
				}
			}
			body.insert(&declared)?;
		}
		Frozen {
			space,
			body,
			package,
			dependencies,
		}
		.xok()
	}

	/// Create `frozen` as a release at `version` in its space, `unchanged`
	/// where that version is already released with the same cid, then
	/// converge `latest`.
	async fn create(
		&self,
		frozen: Frozen,
		version: Version,
	) -> Result<ReleaseReport> {
		self.assert_evolves(&frozen.body).await?;
		let (rkey, value) = frozen.release_at(&version)?;
		let Frozen {
			space,
			mut package,
			dependencies,
			..
		} = frozen;
		package.version = version;
		let mut writes = ConvergeReport {
			dry_run: space.is_dry_run(),
			..default()
		};
		let record =
			match space.get_record(&ReleaseRecord::COLLECTION, &rkey).await? {
				Some(existing) if existing.cid == value.cid() => {
					writes.unchanged.push(existing.strong_ref());
					existing.strong_ref()
				}
				Some(existing) => bevybail!(
					"`{}@{}` is already released as {}, and releasing it again \
				 would write {}: a release is never rewritten, so give the \
				 package a new version",
					package.name,
					package.version,
					existing.cid,
					value.cid()
				),
				None => {
					let created = space
						.put_record_if(
							&ReleaseRecord::COLLECTION,
							Rkeyed::new(rkey.clone(), value.clone()),
							Precondition::Absent,
						)
						.await?;
					writes.created.push(created.clone());
					created
				}
			};
		Self::converge_latest(&space, &space, &package, value, &mut writes)
			.await?;
		ReleaseReport {
			package,
			record,
			writes,
			dependencies,
		}
		.xok()
	}

	/// Answer the release `existing` of `frozen`'s space unchanged, then
	/// converge `latest` there.
	async fn unchanged(
		frozen: Frozen,
		existing: RecordEntry,
	) -> Result<ReleaseReport> {
		let package = EntityBodyRecord::try_from(existing.value.clone())?
			.get::<Package>()?;
		let mut writes = ConvergeReport {
			dry_run: frozen.space.is_dry_run(),
			..default()
		};
		writes.unchanged.push(existing.strong_ref());
		Self::converge_latest(
			&frozen.space,
			&frozen.space,
			&package,
			existing.value.clone(),
			&mut writes,
		)
		.await?;
		ReleaseReport {
			package,
			record: existing.strong_ref(),
			writes,
			dependencies: frozen.dependencies,
		}
		.xok()
	}

	/// Copy the release `release` names, in its package's space, to the
	/// account's public repo: every scene record its [`Scenes`] names, then
	/// the release with every blob its [`Files`] and its scenes reference,
	/// then `latest` where it is the newest with no prerelease. Each is
	/// written only where the public copy is missing or behind, so a second
	/// run is `unchanged` throughout. `as_home` writes the account's
	/// [`HomeRecord`] naming this package, replacing one naming another,
	/// which nothing else does.
	///
	/// ## Errors
	/// Errors when the release, or a scene it names, is missing or no longer
	/// has the cid it was named by.
	pub fn publish<'a>(
		&'a self,
		release: &'a StrongRef,
		as_home: bool,
	) -> LifetimeSendBoxedFuture<'a, Result<ReleaseReport>> {
		Box::pin(async move {
			let space = self.pds.scoped(release.uri.scope().clone())?;
			let public = self.public()?;
			let entry =
				Self::read_exact(&space, &ReleaseRecord::COLLECTION, release)
					.await?;
			let body = EntityBodyRecord::try_from(entry.value.clone())?;
			let package = body.get::<Package>()?;
			self.assert_evolves(&body).await?;

			// path dependencies first, so nothing published depends on a
			// private release, and every other already published
			let mut dependencies = Vec::new();
			for (key, dependency) in
				body.try_get::<Dependencies>()?.unwrap_or_default().0.iter()
			{
				let resolved =
					dependency.resolved.as_ref().ok_or_else(|| {
						bevyhow!(
							"`{}` depends on `{key}` unresolved: compile and \
						 release it again",
							package.name
						)
					})?;
				if dependency.path.is_some() && &resolved.did == self.pds.did()
				{
					let resolved =
						self.path_dependency(&package, key, dependency)?;
					dependencies
						.push(self.publish(&resolved.record, false).await?);
				} else if !self.resolver().is_published(resolved).await? {
					bevybail!(
						"`{}` depends on `{key}`, pinned to {}, which is not \
						 published: publish it first, since an anonymous \
						 runtime reads only the public repo",
						package.name,
						resolved.record.uri
					);
				}
			}

			let mut writes = ConvergeReport {
				dry_run: public.is_dry_run(),
				..default()
			};
			let mut copied = HashSet::<Rkey>::default();
			for scene in
				body.try_get::<Scenes>()?.unwrap_or_default().0.values()
			{
				if !copied.insert(scene.record.uri.rkey().clone()) {
					continue;
				}
				let scene = Self::read_exact(
					&space,
					&SceneRecord::COLLECTION,
					&scene.record,
				)
				.await?;
				public
					.converge_copy(
						&space,
						&SceneRecord::COLLECTION,
						scene.into_rkeyed(),
						&mut writes,
					)
					.await?;
			}
			Self::converge_lexicons(&public, &body, &mut writes).await?;
			let value = entry.value.clone();
			// created and never put, as in the space
			if let Some(published) = public
				.get_record(&ReleaseRecord::COLLECTION, entry.uri.rkey())
				.await? && published.cid != entry.cid
			{
				bevybail!(
					"`{}@{}` is already published to {} as {}, and \
					 publishing it again would write {}: a release is never \
					 rewritten, so give the package a new version",
					package.name,
					package.version,
					public.describe(),
					published.cid,
					entry.cid
				);
			}
			let record = public
				.converge_copy(
					&space,
					&ReleaseRecord::COLLECTION,
					entry.into_rkeyed(),
					&mut writes,
				)
				.await?;
			Self::converge_latest(
				&public,
				&space,
				&package,
				value,
				&mut writes,
			)
			.await?;
			if as_home {
				Self::converge_home(&public, &package.name, &mut writes)
					.await?;
			}
			ReleaseReport {
				package,
				record,
				writes,
				dependencies,
			}
			.xok()
		})
	}

	/// Converge the lexicon of each collection the release declares into
	/// `public`, one `com.atproto.lexicon.schema` record at its id, so a
	/// stranger reading a record of it resolves its `$type`. A collection
	/// another package defined is its publisher's, and touched nowhere here.
	async fn converge_lexicons(
		public: &Pds,
		body: &EntityBodyRecord,
		writes: &mut ConvergeReport,
	) -> Result {
		let lexicons = body
			.try_get::<Collections>()?
			.unwrap_or_default()
			.lexicons()?;
		let wanted = lexicons
			.docs()
			.map(LexiconDoc::rkeyed)
			.collect::<Result<Vec<_>>>()?;
		if wanted.is_empty() {
			return OK;
		}
		let ids = wanted
			.iter()
			.map(|doc| doc.id.clone())
			.collect::<HashSet<_>>();
		let report = public
			.converge(
				wanted,
				&Converge::default()
					.with_scope(move |doc: &LexiconDoc| ids.contains(&doc.id)),
			)
			.await?;
		writes.created.extend(report.created);
		writes.updated.extend(report.updated);
		writes.unchanged.extend(report.unchanged);
		OK
	}

	/// Refuse `body` where a collection's lexicon breaks from the one the
	/// package last published at its id, by atproto's rule that records
	/// stored under the published lexicon stay valid: each break named with
	/// its collection and field, and atproto's fix. A collection first
	/// published compares against nothing.
	async fn assert_evolves(&self, body: &EntityBodyRecord) -> Result {
		let public = self.public()?;
		let lexicons = body
			.try_get::<Collections>()?
			.unwrap_or_default()
			.lexicons()?;
		for doc in lexicons.docs() {
			let Some(published) = public
				.get::<LexiconDoc>(&Rkey::parse(doc.id.as_str())?)
				.await?
			else {
				continue;
			};
			let breaks = doc.breaks_from(&published.value);
			if breaks.is_empty() {
				continue;
			}
			bevybail!(
				"the collection `{}` changed from the lexicon it last \
				 published in ways that strand the records stored under it: \
				 {}. Keep the old field and add a new one under a new name, \
				 or give the collection a new NSID",
				doc.id,
				breaks
					.iter()
					.map(ToString::to_string)
					.collect::<Vec<_>>()
					.join("; ")
			);
		}
		OK
	}

	/// The record at `strong_ref` in `repo`, refused when missing or when its
	/// cid is no longer the one it was named by.
	async fn read_exact(
		repo: &Pds,
		collection: &Nsid,
		strong_ref: &StrongRef,
	) -> Result<RecordEntry> {
		let entry = repo
			.get_record(collection, strong_ref.uri.rkey())
			.await?
			.ok_or_else(|| {
			bevyhow!("{} holds no record", strong_ref.uri)
		})?;
		if entry.cid != strong_ref.cid {
			bevybail!(
				"{} was named by {} but is now {}",
				strong_ref.uri,
				strong_ref.cid,
				entry.cid
			);
		}
		entry.xok()
	}

	/// Pin the dependency `key` of `package` to a release: a path
	/// dependency's own, released first and answered, or the release its
	/// address resolves to.
	///
	/// ## Errors
	/// Errors on a `#branch` dependency, on a path whose scenes and files are
	/// not those of the release another account's address resolves to, and
	/// as [`path_dependency`](Self::path_dependency) does.
	async fn release_dependency(
		&self,
		package: &Package,
		key: &PackageName,
		dependency: &mut Dependency,
	) -> Result<Option<ReleaseReport>> {
		if let Some(address) = &dependency.package
			&& address.parts().branch.is_some()
		{
			bevybail!(
				"`{}` depends on `{key}` at `{address}`, a branch, whose pin \
				 goes stale at its next compile: a release depends on \
				 releases, so name a version",
				package.name
			);
		}
		let foreign = match &dependency.package {
			Some(address) if dependency.path.is_some() => {
				let did = self.resolver().did(address).await?;
				(&did != self.pds.did()).then_some(address.clone())
			}
			_ => None,
		};
		match (&dependency.path, foreign) {
			// the path for development, the address for everyone else
			(Some(_), Some(address)) => {
				let pin = self.resolver().resolve(&address).await?;
				let path =
					self.path_dependency(package, key, dependency)?.clone();
				self.same_content(key, &path, &pin).await?;
				dependency.resolved = Some(pin);
				None.xok()
			}
			(Some(_), None) => {
				let resolved =
					self.path_dependency(package, key, dependency)?.clone();
				let released = self.release(&resolved.record).await?;
				dependency.resolved = Some(ResolvedDependency {
					did: resolved.did.clone(),
					version: released.package.version.clone(),
					record: released.record.clone(),
				});
				released.xsome().xok()
			}
			(None, _) => None.xok(),
		}
	}

	/// Refuse the release `pin` where its scenes and files are not those of
	/// the package record `path` compiled from the path beside it.
	async fn same_content(
		&self,
		key: &PackageName,
		path: &ResolvedDependency,
		pin: &ResolvedDependency,
	) -> Result {
		let loader = PackageLoader::new(self.pds.clone())
			.with_directory(self.directory.clone());
		let pinned = |resolved: &ResolvedDependency| Dependency {
			resolved: Some(resolved.clone()),
			..default()
		};
		let (_, compiled) = loader.dependency(key, &pinned(path)).await?;
		let (_, released) = loader.dependency(key, &pinned(pin)).await?;
		if compiled.scenes() != released.scenes()
			|| compiled.files() != released.files()
		{
			bevybail!(
				"the dependency `{key}` compiled from its path differs from \
				 {}, the release its address resolves to and a release pins: \
				 release the path's sources there first, or depend on the \
				 address alone",
				pin.record.uri
			);
		}
		Ok(())
	}

	/// What the path dependency `key` of `package` resolved to, refused
	/// when it is unresolved or of another account (design item 25).
	fn path_dependency<'a>(
		&self,
		package: &Package,
		key: &PackageName,
		dependency: &'a Dependency,
	) -> Result<&'a ResolvedDependency> {
		let Some(resolved) = &dependency.resolved else {
			bevybail!(
				"`{}` depends on `{key}` by path alone and it is unresolved: \
				 compile the package first",
				package.name
			);
		};
		if &resolved.did != self.pds.did() {
			bevybail!(
				"`{}` depends on `{key}` by path alone, a package of {} rather \
				 than {}: a release depends on another account's package by \
				 address",
				package.name,
				resolved.did,
				self.pds.did()
			);
		}
		resolved.xok()
	}

	/// Copy the release `value` of `package` to `latest` in `repo`, its blobs
	/// read from `from`, unless it is a prerelease or `latest` already holds
	/// a newer version.
	async fn converge_latest(
		repo: &Pds,
		from: &Pds,
		package: &Package,
		value: AtprotoValue,
		writes: &mut ConvergeReport,
	) -> Result {
		if package.version.is_prerelease() {
			return Ok(());
		}
		let rkey = Self::latest_rkey(&package.name);
		if let Some(latest) = repo.get::<ReleaseRecord>(&rkey).await?
			&& latest.value.body().get::<Package>()?.version > package.version
		{
			return Ok(());
		}
		repo.converge_copy(
			from,
			&ReleaseRecord::COLLECTION,
			Rkeyed::new(rkey, value),
			writes,
		)
		.await?;
		Ok(())
	}

	/// Write `public`'s home record naming `package`, left alone where it
	/// already does.
	async fn converge_home(
		public: &Pds,
		package: &PackageName,
		writes: &mut ConvergeReport,
	) -> Result {
		let rkey = Rkey::parse(HomeRecord::RKEY)?;
		if let Some(existing) =
			public.get_record(&HomeRecord::COLLECTION, &rkey).await?
			&& HomeRecord::accept(EntityBodyRecord::try_from(
				existing.value.clone(),
			)?)?
			.body()
			.get::<Home>()?
			.package == *package
		{
			writes.unchanged.push(existing.strong_ref());
			return Ok(());
		}
		let home = HomeRecord::accept(
			EntityBodyRecord::new(HomeRecord::COLLECTION)
				.with(&Provenance::new([]))?
				.with(&Home {
					package: package.clone(),
				})?,
		)?;
		public
			.converge_copy(
				public,
				&HomeRecord::COLLECTION,
				Rkeyed::new(rkey, AtprotoValue::from(home.into_body())),
				writes,
			)
			.await?;
		Ok(())
	}
}

/// A package record's body as it releases, before a version is picked.
struct Frozen {
	/// The package's space, where the release is created.
	space: Pds,
	/// The package record's body, its dependencies pinned.
	body: EntityBodyRecord,
	/// The package as the record declares it.
	package: Package,
	/// Each path dependency's own release.
	dependencies: Vec<ReleaseReport>,
}

impl Frozen {
	/// The release record this body becomes at `version`, with its rkey.
	fn release_at(&self, version: &Version) -> Result<(Rkey, AtprotoValue)> {
		let mut body = self.body.clone();
		body.insert(&Package {
			version: version.clone(),
			..self.package.clone()
		})?;
		let release = ReleaseRecord::accept(
			body.with_collection(ReleaseRecord::COLLECTION),
		)?;
		(
			release.rkey().clone(),
			AtprotoValue::from(release.into_body()),
		)
			.xok()
	}
}

/// What [`PackageReleaser::release_next`] answered.
#[derive(Debug, Clone)]
pub enum NextRelease {
	/// A release in the package's space, created or already there, for a
	/// publish to copy.
	Space(ReleaseReport),
	/// The public repo's newest release, whose content this already is, so
	/// there is nothing to release or publish.
	Published(StrongRef),
}

/// What one [`PackageReleaser::release`] or [`PackageReleaser::publish`]
/// wrote, for the package and each path dependency before it.
#[derive(Debug, Clone)]
pub struct ReleaseReport {
	/// The package and version released or published.
	pub package: Package,
	/// The release as it stands: in the space for a release, in the public
	/// repo for a publish.
	pub record: StrongRef,
	/// Each record written or left alone.
	pub writes: ConvergeReport,
	/// Each path dependency's own release or publish.
	pub dependencies: Vec<ReleaseReport>,
}

impl ReleaseReport {
	/// Whether this run and its dependencies' wrote nothing.
	pub fn is_noop(&self) -> bool {
		self.writes.is_noop() && self.dependencies.iter().all(Self::is_noop)
	}
}

/// Each dependency's lines, then `<package>@<version>` and one converge line
/// per record.
impl core::fmt::Display for ReleaseReport {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for dependency in &self.dependencies {
			write!(f, "{dependency}")?;
		}
		writeln!(f, "{}@{}", self.package.name, self.package.version)?;
		write!(f, "{}", self.writes)
	}
}

#[cfg(test)]
mod test {
	use super::super::package_compiler::test::WIDGETS;
	use super::super::package_compiler::test::compiler;
	use super::super::package_compiler::test::snapshot;
	use super::super::package_compiler::test::source;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const ENTRY: &str = "todos/main.bsx";

	/// The todos package at `version`, its page reading `page`.
	fn files(version: &str, page: &str) -> [(String, String); 3] {
		[
			(
				ENTRY.into(),
				format!(
					r#"<Package name="todos" version="{version}"/>
<Instance document="pages/About.bsx"/>"#
				),
			),
			("todos/pages/About.bsx".into(), format!("<p>{page}</p>")),
			("todos/logo.png".into(), "png".into()),
		]
	}

	/// Write `files` over `source`.
	async fn write(source: &BlobStore, files: &[(String, String)]) {
		for (path, text) in files {
			source
				.insert(&FwdPath::new(path).unwrap(), text.clone())
				.await
				.unwrap();
		}
	}

	async fn todos(version: &str) -> BlobStore {
		let source = source(&[]).await;
		write(&source, &files(version, "about")).await;
		source
	}

	/// Compile then release `source`'s todos package.
	async fn release(source: &BlobStore) -> Result<ReleaseReport> {
		let compiled =
			compiler(source).compile(source, &fwd_path!(ENTRY)).await?;
		releaser(source).release(&compiled.package_record).await
	}

	fn releaser(source: &BlobStore) -> PackageReleaser {
		PackageReleaser::new(PackageLoader::local_pds(source))
	}

	fn public(source: &BlobStore) -> Pds {
		PackageLoader::local_pds(source).public().unwrap()
	}

	fn space(source: &BlobStore, name: &str) -> Pds {
		PackageLoader::local_pds(source)
			.package_space(name)
			.unwrap()
	}

	/// The version `latest` holds in `repo`, `None` when there is none.
	async fn latest(repo: &Pds) -> Option<String> {
		repo.get::<ReleaseRecord>(&PackageReleaser::latest_rkey(
			&PackageName::parse("todos").unwrap(),
		))
		.await
		.unwrap()
		.map(|entry| {
			entry
				.value
				.body()
				.get::<Package>()
				.unwrap()
				.version
				.to_string()
		})
	}

	fn rkeys(refs: &[StrongRef]) -> Vec<String> {
		refs.iter()
			.map(|strong_ref| strong_ref.uri.rkey().to_string())
			.collect()
	}

	/// A release freezes the package record's body, and a second run
	/// changes nothing.
	#[beet_core::test]
	async fn releases_twice_unchanged() {
		let source = todos("1.2.0").await;
		let first = release(&source).await.unwrap();
		rkeys(&first.writes.created)
			.xpect_eq(vec!["todos:1.2.0", "todos:latest"]);
		let frozen = space(&source, "todos")
			.get::<ReleaseRecord>(first.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value;
		let package = space(&source, "todos")
			.get::<PackageRecord>(&Rkey::parse("todos:main").unwrap())
			.await
			.unwrap()
			.unwrap()
			.value;
		// the same components, collection and identity apart
		frozen
			.body()
			.clone()
			.with_collection(PackageRecord::COLLECTION)
			.xpect_eq(package.body().clone());
		let before = snapshot(&source).await;
		let second = release(&source).await.unwrap();
		second.is_noop().xpect_true();
		second.record.xpect_eq(first.record);
		snapshot(&source).await.xpect_eq(before);
	}

	/// A version is never rewritten: changed content at a released version
	/// is refused naming the version and both cids.
	#[beet_core::test]
	async fn refuses_a_rewritten_version() {
		let source = todos("1.2.0").await;
		let first = release(&source).await.unwrap();
		write(&source, &files("1.2.0", "changed")).await;
		let err = release(&source).await.unwrap_err().to_string();
		err.clone()
			.xpect_contains("todos@1.2.0")
			.xpect_contains(first.record.cid.as_str())
			.xpect_contains("new version");
		// the cid the rewrite would have written beside the one standing
		err.matches("bafyrei").count().xpect_eq(2);
		// the release stands as it was
		space(&source, "todos")
			.get_record(&ReleaseRecord::COLLECTION, first.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.cid
			.xpect_eq(first.record.cid);
	}

	/// The todos package at `version` declaring its todo collection with
	/// `fields`.
	async fn with_collection(source: &BlobStore, version: &str, fields: &str) {
		write(source, &[(
			ENTRY.into(),
			format!(
				r#"<Package name="todos" version="{version}"/>
<Collection name="org.beet.todos.todo" key="tid">{fields}</Collection>
<Instance document="pages/About.bsx"/>"#
			),
		)])
		.await;
	}

	/// A release whose collection's lexicon strands records stored under the
	/// one last published is refused naming the collection, the field and the
	/// fix, a first release and an allowed change published.
	#[beet_core::test]
	async fn refuses_a_breaking_lexicon_change() {
		let source = todos("1.0.0").await;
		let title = r#"<StringField name="title"/>"#;
		with_collection(&source, "1.0.0", title).await;
		let first = release(&source).await.unwrap();
		releaser(&source)
			.publish(&first.record, false)
			.await
			.unwrap();

		with_collection(
			&source,
			"1.1.0",
			&format!(r#"{title}<BoolField name="done"/>"#),
		)
		.await;
		let allowed = release(&source).await.unwrap();
		releaser(&source)
			.publish(&allowed.record, false)
			.await
			.unwrap();

		with_collection(&source, "1.2.0", r#"<I64Field name="title"/>"#).await;
		release(&source)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`org.beet.todos.todo`")
			.xpect_contains("`title` changed from string to integer")
			.xpect_contains("new NSID");
	}

	/// Compile then release `source`'s todos package at the version a
	/// deploy picks, into the space.
	async fn release_next(source: &BlobStore) -> Result<ReleaseReport> {
		let compiled =
			compiler(source).compile(source, &fwd_path!(ENTRY)).await?;
		match releaser(source)
			.release_next(&compiled.package_record)
			.await?
		{
			NextRelease::Space(report) => report.xok(),
			NextRelease::Published(record) => {
				bevybail!("{} is already published", record.uri)
			}
		}
	}

	/// The declared version is a floor: unchanged content releases nothing,
	/// changed content the newest's next patch, a newer declared version
	/// itself, and content the public repo already released is that
	/// release, however long after it compiled.
	#[beet_core::test]
	async fn release_next_picks_the_version() {
		let source = todos("1.2.0").await;
		let first = release_next(&source).await.unwrap();
		first.package.version.to_string().xpect_eq("1.2.0");
		releaser(&source)
			.publish(&first.record, false)
			.await
			.unwrap();
		release_next(&source).await.unwrap().is_noop().xpect_true();

		write(&source, &files("1.2.0", "changed")).await;
		let changed = release_next(&source).await.unwrap();
		changed.package.version.to_string().xpect_eq("1.2.1");
		releaser(&source)
			.publish(&changed.record, false)
			.await
			.unwrap();

		// another checkout of the same sources, compiled later
		let other = todos("1.2.0").await;
		write(&other, &files("1.2.0", "changed")).await;
		let compiled = compiler(&other)
			.compile(&other, &fwd_path!(ENTRY))
			.await
			.unwrap();
		let NextRelease::Published(record) = releaser(&other)
			.with_public(public(&source))
			.release_next(&compiled.package_record)
			.await
			.unwrap()
		else {
			panic!("the content is published");
		};
		record.cid.xpect_eq(changed.record.cid);

		write(&source, &files("1.3.0", "changed")).await;
		release_next(&source)
			.await
			.unwrap()
			.package
			.version
			.to_string()
			.xpect_eq("1.3.0");
	}

	/// `latest` follows the newest plain version: a prerelease and an older
	/// version leave it alone.
	#[beet_core::test]
	async fn latest_is_the_newest_plain_version() {
		let source = todos("1.0.0").await;
		release(&source).await.unwrap();
		let space = space(&source, "todos");
		latest(&space).await.xpect_eq(Some("1.0.0".into()));
		write(&source, &files("2.0.0-alpha.1", "alpha")).await;
		release(&source)
			.await
			.unwrap()
			.writes
			.created
			.len()
			.xpect_eq(1);
		latest(&space).await.xpect_eq(Some("1.0.0".into()));
		write(&source, &files("2.0.0", "two")).await;
		release(&source).await.unwrap();
		latest(&space).await.xpect_eq(Some("2.0.0".into()));
		write(&source, &files("1.1.0", "patch")).await;
		release(&source).await.unwrap();
		latest(&space).await.xpect_eq(Some("2.0.0".into()));
		// latest is a whole copy, the release's cid at another rkey
		space
			.get_record(
				&ReleaseRecord::COLLECTION,
				&PackageReleaser::latest_rkey(
					&PackageName::parse("todos").unwrap(),
				),
			)
			.await
			.unwrap()
			.unwrap()
			.cid
			.xpect_eq(
				space
					.get_record(
						&ReleaseRecord::COLLECTION,
						&Rkey::parse("todos:2.0.0").unwrap(),
					)
					.await
					.unwrap()
					.unwrap()
					.cid,
			);
	}

	/// A release is private until published: nothing reaches the public
	/// repo.
	#[beet_core::test]
	async fn a_release_stays_private() {
		let source = todos("1.0.0").await;
		release(&source).await.unwrap();
		for collection in [ReleaseRecord::COLLECTION, SceneRecord::COLLECTION] {
			public(&source)
				.list_records(&collection)
				.await
				.unwrap()
				.xpect_empty();
		}
		source
			.list()
			.await
			.unwrap()
			.into_iter()
			.filter(|path| {
				path.as_str().starts_with(".beet/pds/blobs")
					|| path.as_str().starts_with(".beet/pds/records")
			})
			.count()
			.xpect_eq(0);
	}

	/// A publish copies the release, its scenes and every blob byte for
	/// byte, and a second publish is unchanged throughout.
	#[beet_core::test]
	async fn publishes_byte_for_byte() {
		let source = todos("1.0.0").await;
		let released = release(&source).await.unwrap();
		let published = releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		published
			.record
			.cid
			.clone()
			.xpect_eq(released.record.cid.clone());
		published.record.uri.scope().xpect_eq(RepoScope::Public);
		// two scenes, the release and latest
		published.writes.created.len().xpect_eq(4);
		let public = public(&source);
		let release = public
			.get::<ReleaseRecord>(released.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value;
		for blob in release.body().get::<Files>().unwrap().0.values() {
			public.get_blob(&blob.cid).await.unwrap().xpect_some();
		}
		for scene in release.body().get::<Scenes>().unwrap().0.values() {
			let copy = public
				.get_record(&SceneRecord::COLLECTION, scene.record.uri.rkey())
				.await
				.unwrap()
				.unwrap();
			copy.cid.clone().xpect_eq(scene.record.cid.clone());
			let body = copy.into_typed::<SceneRecord>().unwrap().value;
			public
				.get_blob(&body.body().get::<BlobRef>().unwrap().cid)
				.await
				.unwrap()
				.xpect_some();
		}
		latest(&public).await.xpect_eq(Some("1.0.0".into()));
		let before = snapshot(&source).await;
		let again = releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		again.is_noop().xpect_true();
		again.writes.unchanged.len().xpect_eq(4);
		snapshot(&source).await.xpect_eq(before);
	}

	/// A publish into another public repo, a deploy's bucket, writes the
	/// same bytes there, unchanged a second time, and a version published
	/// with other bytes, ie released on another machine, is refused rather
	/// than put.
	#[beet_core::test]
	async fn publishes_into_another_public_repo() {
		let bucket = Pds::new(EmulatorPds::new(
			Did::parse(PackageLoader::LOCAL_DID).unwrap(),
			BlobStore::temp(),
		));
		let here = todos("1.0.0").await;
		let released = release(&here).await.unwrap();
		let publish = async |store: &BlobStore, record: &StrongRef| {
			releaser(store)
				.with_public(bucket.clone())
				.publish(record, false)
				.await
		};
		publish(&here, &released.record)
			.await
			.unwrap()
			.record
			.cid
			.xpect_eq(released.record.cid.clone());
		latest(&bucket).await.xpect_eq(Some("1.0.0".into()));
		// the account's own public repo is untouched
		latest(&public(&here)).await.xpect_none();
		publish(&here, &released.record)
			.await
			.unwrap()
			.is_noop()
			.xpect_true();

		let elsewhere = source(&[]).await;
		write(&elsewhere, &files("1.0.0", "changed")).await;
		let other = release(&elsewhere).await.unwrap();
		publish(&elsewhere, &other.record)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`todos@1.0.0` is already published")
			.xpect_contains(&released.record.cid.to_string());
	}

	/// A public copy deleted by hand is copied again by the next publish,
	/// and only it.
	#[beet_core::test]
	async fn repairs_a_missing_copy() {
		let source = todos("1.0.0").await;
		let released = release(&source).await.unwrap();
		releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		public(&source)
			.delete_record(
				&ReleaseRecord::COLLECTION,
				released.record.uri.rkey(),
			)
			.await
			.unwrap();
		let repaired = releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		rkeys(&repaired.writes.created).xpect_eq(vec!["todos:1.0.0"]);
		repaired.record.cid.xpect_eq(released.record.cid);
	}

	/// A dry publish reports what it would write and writes nothing.
	#[beet_core::test]
	async fn a_dry_publish_writes_nothing() {
		let source = todos("1.0.0").await;
		let released = release(&source).await.unwrap();
		let before = snapshot(&source).await;
		let dry = PackageReleaser::new(PackageLoader::local_pds(&source).dry())
			.publish(&released.record, true)
			.await
			.unwrap();
		dry.to_string().xpect_contains("would create");
		dry.writes.created.len().xpect_eq(5);
		snapshot(&source).await.xpect_eq(before);
	}

	/// The home record is written by the flag alone, and one naming another
	/// package is replaced only by it.
	#[beet_core::test]
	async fn writes_the_home_record_when_asked() {
		let source = todos("1.0.0").await;
		let released = release(&source).await.unwrap();
		let home = async || {
			public(&source)
				.get::<HomeRecord>(&Rkey::parse(HomeRecord::RKEY).unwrap())
				.await
				.unwrap()
				.map(|entry| {
					entry
						.value
						.body()
						.get::<Home>()
						.unwrap()
						.package
						.to_string()
				})
		};
		releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		home().await.xpect_none();
		// another package's home stands without the flag
		let other = HomeRecord::accept(
			EntityBodyRecord::new(HomeRecord::COLLECTION)
				.with(&Provenance::default())
				.unwrap()
				.with(&Home {
					package: PackageName::parse("site").unwrap(),
				})
				.unwrap(),
		)
		.unwrap();
		public(&source).put(&other.rkeyed()).await.unwrap();
		releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		home().await.xpect_eq(Some("site".into()));
		releaser(&source)
			.publish(&released.record, true)
			.await
			.unwrap();
		home().await.xpect_eq(Some("todos".into()));
		releaser(&source)
			.publish(&released.record, true)
			.await
			.unwrap()
			.is_noop()
			.xpect_true();
	}

	/// A path dependency is released first and pinned to that release, and
	/// published first.
	#[beet_core::test]
	async fn releases_a_path_dependency_first() {
		let source = source(&[
			(
				ENTRY,
				r#"<Package name="todos" version="1.0.0"><Dependency path="../widgets"/></Package>
<Instance document="widgets/Card.bsx"/>"#,
			),
			("widgets/main.bsx", WIDGETS),
			("widgets/Card.bsx", "<p>card</p>"),
		])
		.await;
		let released = release(&source).await.unwrap();
		released.dependencies.len().xpect_eq(1);
		let dependency = &released.dependencies[0];
		dependency
			.record
			.uri
			.to_string()
			.xpect_contains("/org.beet.release/widgets:0.2.0");
		let pinned = space(&source, "todos")
			.get::<ReleaseRecord>(released.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.body()
			.get::<Dependencies>()
			.unwrap()
			.0[&PackageName::parse("widgets").unwrap()]
			.resolved
			.clone()
			.unwrap();
		pinned.record.xpect_eq(dependency.record.clone());
		pinned.version.to_string().xpect_eq("0.2.0");
		let published = releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		published.dependencies[0]
			.record
			.cid
			.clone()
			.xpect_eq(dependency.record.cid.clone());
		public(&source)
			.get::<ReleaseRecord>(&Rkey::parse("widgets:0.2.0").unwrap())
			.await
			.unwrap()
			.xpect_some();
	}

	/// Every record a compile, a release and a publish as home write, in the
	/// package's space and its account's public repo, reads by beet's own
	/// lexicons: each component an export, a runtime, a path dependency, a
	/// schema, an import, a load set or a collection reaches.
	#[beet_core::test]
	async fn every_record_reads_by_beets_lexicons() {
		let source = source(&[
			(
				ENTRY,
				r#"<Package name="todos" version="1.0.0">
	<Dependency path="../widgets"/>
	<Runtime name="web" platform="browser"/>
	<Export name="." path="pages/Card.bsx"/>
</Package>
<main {Route{path:"/"}}>
	<Collection name="org.beet.beetmania.visit" owner="package" key="tid" read="anyone" create="signed-in">
		<StringField name="page" set="action:visits/create"/>
		<CounterField name="count" increment="anyone"/>
	</Collection>
	<Collection name="app.bsky.actor.profile" from="public"/>
	<Instance document="./pages/Card" props={{title:"One"}}/>
	<Instance document="pages/About.bsx" {LoadRoot}/>
</main>"#,
			),
			(
				"todos/pages/Card.bsx",
				r#"<StringField name="title"/>
<U32Field name="count" default={3}/>
<RequireCfg cfg="feature:web"/>
<section><h2>{$prop:title}</h2></section>"#,
			),
			(
				"todos/pages/About.bsx",
				r#"<p {Route{path:"/about"}}>about</p>"#,
			),
			("todos/logo.png", "png"),
			("widgets/main.bsx", WIDGETS),
			("widgets/Card.bsx", "<p>card</p>"),
		])
		.await;
		let released = release(&source).await.unwrap();
		releaser(&source)
			.publish(&released.record, true)
			.await
			.unwrap();

		let lexicons = LexiconSet::beet("beet.org").unwrap();
		let mut read = Vec::new();
		for pds in [space(&source, "todos"), public(&source)] {
			for collection in [
				BranchRecord::COLLECTION,
				PackageRecord::COLLECTION,
				ReleaseRecord::COLLECTION,
				SceneRecord::COLLECTION,
				HomeRecord::COLLECTION,
			] {
				for entry in pds.list_records(&collection).await.unwrap() {
					lexicons
						.validate(
							collection.as_str(),
							&Value::from(entry.value),
						)
						.unwrap();
					read.push(collection.clone());
				}
			}
		}
		// the branch, the package record, the release and latest, each
		// scene, and the home record
		for collection in [
			BranchRecord::COLLECTION,
			PackageRecord::COLLECTION,
			ReleaseRecord::COLLECTION,
			SceneRecord::COLLECTION,
			HomeRecord::COLLECTION,
		] {
			read.contains(&collection).xpect_true();
		}
	}
}
