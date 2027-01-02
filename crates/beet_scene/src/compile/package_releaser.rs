//! [`PackageReleaser`]: a package record frozen as a release in the package's
//! space, and a release published to the account's public repo.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The two verbs after a compile. *Release* freezes a package record in the
/// package's space under the version its changes require: its body copied
/// whole into a [`ReleaseRecord`], created and never put, so a version cannot
/// be rewritten, each document its branch patches resolved
/// ([`SceneRef::resolved`]), the patches staying on the branch, and each
/// draft left out ([`DraftDocuments`]). *Publish*
/// copies a release from the space to the account's public repo byte for byte, with every scene it names and every blob, so
/// the copy's cid is the space's and the two are known to agree by comparing
/// cids. A release never published stays private.
///
/// No caller names the version. It follows from what changed since the
/// newest release, in the space or the public repo ([`ReleaseBasis`]), the
/// declared `<Package version>` a floor, so a dependent's caret requirement
/// never resolves to a release that breaks it. Content the newest release
/// already holds is that release, and writes nothing.
///
/// A branch is a member's and a release its account's. On a group's package
/// a member compiles into their own repo of its space, and releasing it
/// first copies what they compiled, byte for byte, into the group's own repo
/// there ([`with_member`](PackageReleaser::with_member)), so a release never
/// rests on records its member may delete.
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
/// let parsers = DocParsers::of(&ScenePlugin.into_world());
/// let compiled = PackageCompiler::new(parsers.clone(), pds.clone())
/// 	.compile(&source, &fwd_path!("todos/main.bsx"))
/// 	.await?;
/// let releaser = PackageReleaser::new(parsers, pds);
/// let release = releaser.release(&compiled.package_record).await?;
/// release.record.uri.to_string().xpect_contains("/org.beet.release/todos:1.0.0");
/// let published = releaser.publish(&release.record, false).await?;
/// published.record.cid.xpect_eq(release.record.cid);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Clone)]
pub struct PackageReleaser {
	/// What this binary reads, a dependency resolved to a release it can.
	parsers: DocParsers,
	pds: Pds,
	/// What a member's own repo is read through, the account's own when
	/// `None`.
	member: Option<Pds>,
	/// Where a publish writes, the account's own public repo when `None`.
	public: Option<Pds>,
	/// Where another account's repos are read, a dependency's.
	directory: PdsDirectory,
	/// The folders whose backup a release keeps.
	frozen_folders: Vec<FwdPath>,
}

impl PackageReleaser {
	/// The rkey suffix of a package's newest release with no prerelease,
	/// `<package>:latest`, the one release rkey written by put.
	pub const LATEST: &'static str = "latest";

	/// A releaser over the account `pds` is a repo of, its binary reading
	/// what `parsers` does.
	pub fn new(parsers: DocParsers, pds: Pds) -> Self {
		Self {
			parsers,
			pds,
			member: None,
			public: None,
			directory: default(),
			frozen_folders: default(),
		}
	}

	/// Keep in each release a copy of these folders of the package, each with
	/// a store of its own: its latest backup ([`FrozenFolders`]), which a
	/// publish then makes public. A release leaves out any other, and a path
	/// dependency's own release every one.
	pub fn with_frozen_folders(
		mut self,
		folders: impl IntoIterator<Item = FwdPath>,
	) -> Self {
		self.frozen_folders = folders.into_iter().collect();
		self
	}

	/// Read what `member` compiled into their own repo of the account's
	/// package spaces through their own handle.
	pub fn with_member(mut self, member: Pds) -> Self {
		self.member = Some(member);
		self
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
		PackageResolver::new(
			self.parsers.clone(),
			self.pds.clone(),
			self.directory.clone(),
		)
	}

	/// The rkey of `package`'s `latest` release.
	pub fn latest_rkey(package: &PackageName) -> Rkey {
		Rkey::parse(&format!("{package}:{}", Self::LATEST))
			.expect("a package name is rkey safe")
	}

	/// Release the package record `package_record` names, in the space it
	/// lives in, at the version what changed since the newest release
	/// requires ([`ReleaseBasis`]), or its declared version where that is
	/// higher. Content (its files, its scenes as its patches resolve them
	/// and its declarations, not when it compiled or its version) the newest
	/// release already holds is that release, the space's where both repos
	/// hold it. A version with no prerelease newer than the current `latest`
	/// is then copied whole to `latest`. A member's package record is taken
	/// into the account's own repo first.
	///
	/// ## Errors
	/// Errors when the package record moved past `package_record`, when a
	/// finished document is made with a draft, which a release leaves out,
	/// when a path dependency is unresolved or of another account, when a
	/// collection's fields strand the records stored under the newest
	/// release's, when a repo cannot be read, and when the version is
	/// already released with other content, which only a declared prerelease
	/// or another release made meanwhile can be.
	pub fn release<'a>(
		&'a self,
		package_record: &'a StrongRef,
	) -> LifetimeSendBoxedFuture<'a, Result<ReleaseReport>> {
		Box::pin(async move {
			let package_record = &self.adopt(package_record).await?;
			let mut frozen = self.freeze(package_record).await?;
			let newest = frozen.newest.take();
			let basis = ReleaseBasis::of(
				&frozen.space,
				&frozen.body,
				&frozen.files,
				newest.as_ref().map(|(repo, entry)| (repo, entry)),
			)
			.await?;
			match (&basis, newest) {
				(ReleaseBasis::Unchanged { .. }, Some((repo, entry))) => {
					Self::unchanged(frozen, basis, &repo, entry).await
				}
				_ => self.create(frozen, basis).await,
			}
		})
	}

	/// What [`release`](Self::release) would answer for `package_record`,
	/// writing nothing: the version it would take and why.
	///
	/// ## Errors
	/// Errors as [`release`](Self::release) does.
	pub async fn preview(
		&self,
		package_record: &StrongRef,
	) -> Result<NextRelease> {
		let report = Self {
			pds: self.pds.dry(),
			member: self.member.as_ref().map(Pds::dry),
			public: self.public.as_ref().map(Pds::dry),
			..self.clone()
		}
		.release(package_record)
		.await?;
		NextRelease {
			package: report.package.name,
			version: report.package.version,
			basis: report.basis.ok_or_else(|| {
				bevyhow!("a release says what it follows from")
			})?,
		}
		.xok()
	}

	/// The newest release of `package` with no prerelease and the repo
	/// holding it, `space` or the public repo, the space's where both do.
	async fn newest(
		&self,
		space: &Pds,
		package: &PackageName,
	) -> Result<Option<(Pds, RecordEntry)>> {
		let mut newest = None::<(Version, Pds, RecordEntry)>;
		for repo in [space.clone(), self.public()?] {
			if let Some(entry) =
				PackageLoader::releases(&repo, package).await?.pop()
			{
				let version = PackageLoader::version_of(&entry)?;
				if newest.as_ref().is_none_or(|(found, ..)| version > *found) {
					newest = Some((version, repo, entry));
				}
			}
		}
		newest.map(|(_, repo, entry)| (repo, entry)).xok()
	}

	/// The package record `package_record` in the account's own repo of the
	/// package's space: itself where it is there already, and a member's
	/// copied with every record and blob it names, in place of what the
	/// account's repo held of that branch. The member's patches stay on
	/// theirs, each document they change copied as they resolve it too.
	///
	/// ## Errors
	/// Errors where the member's record moved past `package_record`, and
	/// where this session may not write the package's space.
	async fn adopt(&self, package_record: &StrongRef) -> Result<StrongRef> {
		let RepoScope::Space { space, author } = package_record.uri.scope()
		else {
			return package_record.clone().xok();
		};
		if author == self.pds.did() {
			return package_record.clone().xok();
		}
		let from = self
			.member
			.as_ref()
			.unwrap_or(&self.pds)
			.scoped(package_record.uri.scope().clone())?;
		let own = self
			.pds
			.scoped(RepoScope::space(space.clone(), self.pds.did().clone()))?;
		let entry =
			Self::read_exact(&from, &PackageRecord::COLLECTION, package_record)
				.await?;
		let body = EntityBodyRecord::try_from(entry.value.clone())?;
		own.create_package_space().await?;
		let mut writes = ConvergeReport::default();
		Self::copy_tree(&from, &own, &body, &mut writes).await?;
		own.converge_copy(
			&from,
			&PackageRecord::COLLECTION,
			entry.into_rkeyed(),
			&mut writes,
		)
		.await
	}

	/// Copy every scene record and folder the package record or release
	/// `body` names from `from` to `to`, each with the blobs it references,
	/// written only where missing or behind.
	async fn copy_tree(
		from: &Pds,
		to: &Pds,
		body: &EntityBodyRecord,
		writes: &mut ConvergeReport,
	) -> Result {
		let folders = FolderStore::new(from.clone());
		let root = body.try_get::<RootFolder>()?.map(|root| root.0);
		let files = folders.tree(root.as_ref()).await?.files;
		let mut copied = HashSet::<Cid>::default();
		for scene in files.scenes().flat_map(|(_, scene)| {
			[Some(&scene.record), scene.patched.as_ref()]
		}) {
			let Some(scene) =
				scene.filter(|scene| copied.insert(scene.body.clone()))
			else {
				continue;
			};
			let scene = Self::read_exact(
				from,
				&SceneRecord::COLLECTION,
				&from.scene_ref(scene),
			)
			.await?;
			to.converge_copy(
				from,
				&SceneRecord::COLLECTION,
				scene.into_rkeyed(),
				writes,
			)
			.await?;
		}
		for root in FolderStore::roots_of(body)? {
			Self::copy_folders(from, to, &root, writes).await?;
		}
		OK
	}

	/// Copy every folder of the tree at `root` from `from` to `to`, as
	/// [`copy_tree`](Self::copy_tree) does.
	async fn copy_folders(
		from: &Pds,
		to: &Pds,
		root: &Cid,
		writes: &mut ConvergeReport,
	) -> Result {
		for folder in FolderStore::new(from.clone()).records_of(root).await? {
			to.converge_copy(from, &FolderRecord::COLLECTION, folder, writes)
				.await?;
		}
		OK
	}

	/// The release body of the package record `package_record` names, each
	/// path dependency released first and pinned to its release.
	async fn freeze(&self, package_record: &StrongRef) -> Result<Frozen> {
		let space = self.pds.scoped(package_record.uri.scope().clone())?;
		let entry = Self::read_exact(
			&space,
			&PackageRecord::COLLECTION,
			package_record,
		)
		.await?;
		let mut body = EntityBodyRecord::try_from(entry.value)?;
		let package = body.get::<Package>()?;
		// refused before anything is written, a path dependency's release
		// included, and the space exists before its first write
		let newest = self.newest(&space, &package.name).await?;
		self.assert_evolves(&body, newest.as_ref().map(|(_, entry)| entry))
			.await?;
		space.create_package_space().await?;

		// each document as its branch's patches resolve it, the patches
		// staying on the branch, as does what its edits left behind and each
		// draft, and a folder with a store of its own left out but for its seed
		let folders = FolderStore::new(space.clone());
		let compiled = folders
			.tree(body.try_get::<RootFolder>()?.map(|root| root.0).as_ref())
			.await?;
		let mut files = compiled.files.clone().resolved();
		let drafts = DraftDocuments::of(&body, &files)?;
		drafts
			.refuse_named(
				&space,
				&package.name,
				&body.get::<EntryDocument>()?.0,
				&files,
			)
			.await?;
		drafts.leave_out(&self.parsers, &mut body, &mut files)?;
		let mut edit = folders
			.edit_backed(
				compiled.root.as_ref(),
				compiled.files.edits_to(&files),
				compiled.backings_to(&default()),
			)
			.await?;
		edit.dropped.clear();
		match &edit.root {
			Some(root) => {
				body.insert(&RootFolder(root.clone()))?;
			}
			None => {
				body.remove(&RootFolder::DEF);
			}
		}
		body.remove(&DroppedFolders::DEF);
		let backups = self
			.frozen_backups(&package.name, &compiled.backings)
			.await?;
		if !backups.is_empty() {
			body.insert(&FrozenFolders(
				backups
					.iter()
					.map(|(path, (_, root))| (path.clone(), root.clone()))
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
			folders,
			body,
			files,
			edit,
			backups,
			package,
			dependencies,
			newest,
		}
		.xok()
	}

	/// The latest backup of each folder this keeps in a release of `package`, by
	/// the repo it is in and the root of its files, one never written to left
	/// out.
	///
	/// ## Errors
	/// Errors where one has no store of its own among `backings`, where it was
	/// never backed up, and where this account may not read its backups.
	async fn frozen_backups(
		&self,
		package: &PackageName,
		backings: &BTreeMap<FwdPath, FolderBacking>,
	) -> Result<BTreeMap<FwdPath, (Pds, Cid)>> {
		let mut frozen = BTreeMap::default();
		let backups = BackupSpaces::of(&self.pds, package.as_str())?;
		for path in &self.frozen_folders {
			if !backings.contains_key(path) {
				bevybail!(
					"`{path}` of `{package}` has no store of its own, so a \
					 release holds it already: only a `<DocFolder/>` is \
					 frozen by name"
				);
			}
			let folder = BackupOf::new(package.clone(), path.clone());
			let Some((kept, backup)) = backups.latest(&folder).await? else {
				bevybail!(
					"`{path}` of `{package}` was never backed up, or its \
					 backup was removed, so there is no copy of it to release"
				);
			};
			if let Some(root) = backup.tree.root {
				frozen.insert(path.clone(), (kept, root));
			}
		}
		frozen.xok()
	}

	/// Who reads the copies of folders a release of `package` keeps, a line
	/// for a person, nothing where it keeps none: whoever the package's space
	/// lets in, whatever the folder's own `read` says, and once it
	/// `is_published` anyone.
	///
	/// ## Errors
	/// Errors where the package has no space this account names.
	pub async fn describe_copy_readers(
		&self,
		package: &PackageName,
		is_published: bool,
	) -> Result<String> {
		if self.frozen_folders.is_empty() {
			return String::new().xok();
		}
		let folders = self
			.frozen_folders
			.iter()
			.map(|path| format!("`{path}`"))
			.collect::<Vec<_>>()
			.join(", ");
		if is_published {
			return format!(
				"its copy of {folders} is public with it: anyone reads it\n"
			)
			.xok();
		}
		let space = self.pds.package_space(package.as_str())?;
		// the release is made, so what cannot be told of it fails nothing
		let readers = match space.package_readers().await {
			Ok(readers) if readers.is_empty() => {
				format!("{} alone", space.did())
			}
			Ok(readers) => {
				format!(
					"{} and {}",
					space.did(),
					PackageReader::name_all(&readers)
				)
			}
			Err(err) => {
				format!("whoever the package's space lets in, unread: {err}")
			}
		};
		format!(
			"its copy of {folders} is read by {readers}, and by anyone once \
			 the release is published\n"
		)
		.xok()
	}

	/// Create `frozen` as a release in its space, at the version `basis`
	/// requires, then converge `latest`. A declared prerelease is never the
	/// newest release, so one already released with this content is found
	/// here, and is `unchanged`.
	async fn create(
		&self,
		frozen: Frozen,
		basis: ReleaseBasis,
	) -> Result<ReleaseReport> {
		let version = basis.version(&frozen.package.version);
		let release = frozen.release_at(&version)?;
		let rkey = release.rkey().clone();
		let value = AtprotoValue::from(release.body().clone());
		if let Some(existing) = frozen
			.space
			.get_record(&ReleaseRecord::COLLECTION, &rkey)
			.await?
		{
			let same = existing.cid == value.cid()
				|| match EntityBodyRecord::try_from(existing.value.clone()) {
					Ok(body) => PackageContent::read(&frozen.space, &body)
						.await
						.is_ok_and(|content| {
							PackageContent::of(&frozen.body, &frozen.files)
								.is_ok_and(|frozen| frozen == content)
						}),
					Err(_) => false,
				};
			if same {
				let space = frozen.space.clone();
				return Self::unchanged(frozen, basis, &space, existing).await;
			}
			bevybail!(
				"`{}@{version}` is already released as {}, and releasing it \
				 again would write {}: a release is never rewritten, so \
				 declare a higher version",
				frozen.package.name,
				existing.cid,
				value.cid()
			);
		}
		let Frozen {
			space,
			folders,
			edit,
			backups,
			mut package,
			dependencies,
			..
		} = frozen;
		package.version = version;
		let copies = release
			.body()
			.try_get::<FrozenFolders>()?
			.unwrap_or_default();
		let mut writes = ConvergeReport {
			dry_run: space.is_dry_run(),
			..default()
		};
		// last of all, so no release refused leaves a copy where the package's
		// readers find it, and a release names only what its own space holds
		for (kept, root) in backups.values() {
			if kept.scope() != space.scope() {
				Self::copy_folders(kept, &space, root, &mut writes).await?;
			}
		}
		let record = folders
			.swap::<ReleaseRecord>(
				release.into_body(),
				&edit,
				Precondition::Absent,
			)
			.await?;
		Self::assert_frozen(&space, &record, &copies).await?;
		writes.created.push(record.clone());
		Self::converge_latest(&space, &space, &package, value, &mut writes)
			.await?;
		ReleaseReport {
			package,
			record,
			basis: Some(basis),
			writes,
			dependencies,
		}
		.xok()
	}

	/// Hold `release` to the `copies` it names, each in its space before it was
	/// written and kept by it from then: one removed between is no release, so
	/// goes again.
	async fn assert_frozen(
		space: &Pds,
		release: &StrongRef,
		copies: &FrozenFolders,
	) -> Result {
		if space.is_dry_run() {
			return OK;
		}
		// read anew, never as they were held
		let folders = FolderStore::new(space.clone());
		for (path, root) in &copies.0 {
			if let Err(err) = folders.tree(Some(root)).await {
				space
					.delete_record_if(
						&ReleaseRecord::COLLECTION,
						release.uri.rkey(),
						Precondition::Matches(release.cid.clone()),
					)
					.await?;
				bevybail!(
					"the copy of `{path}` was removed as it was released, so \
					 there is no release: {err}"
				);
			}
		}
		OK
	}

	/// Answer the release `existing` of `repo`, which `frozen` already is,
	/// then converge `latest` where `repo` is its space, a public repo's
	/// being a publish's to move.
	async fn unchanged(
		frozen: Frozen,
		basis: ReleaseBasis,
		repo: &Pds,
		existing: RecordEntry,
	) -> Result<ReleaseReport> {
		let package = EntityBodyRecord::try_from(existing.value.clone())?
			.get::<Package>()?;
		let mut writes = ConvergeReport {
			dry_run: repo.is_dry_run(),
			..default()
		};
		writes.unchanged.push(existing.strong_ref());
		if repo.scope() == frozen.space.scope() {
			Self::converge_latest(
				repo,
				repo,
				&package,
				existing.value.clone(),
				&mut writes,
			)
			.await?;
		}
		ReleaseReport {
			package,
			record: existing.strong_ref(),
			basis: Some(basis),
			writes,
			dependencies: frozen.dependencies,
		}
		.xok()
	}

	/// Copy the release `release` names, in its package's space, to the
	/// account's public repo: every scene record its files name, then every
	/// [`FolderRecord`] of its tree, each with the blobs it references and
	/// the bytes it has in the space, then the release naming the same root,
	/// then `latest` where it is the newest with no prerelease. Each is
	/// written only where the public copy is missing or behind, so a second
	/// run is `unchanged` throughout. A release only the public repo holds,
	/// what [`release`](Self::release) answers for content already
	/// published from elsewhere, copies nothing and moves `latest` alone.
	/// `as_home` writes the account's [`HomeRecord`] naming this package,
	/// replacing one naming another, which nothing else does.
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
			let public = self.public()?;
			if release.uri.scope() == public.scope() {
				return Self::published(&public, release, as_home).await;
			}
			let space = self.pds.scoped(release.uri.scope().clone())?;
			let entry =
				Self::read_exact(&space, &ReleaseRecord::COLLECTION, release)
					.await?;
			let body = EntityBodyRecord::try_from(entry.value.clone())?;
			let package = body.get::<Package>()?;
			let newest =
				PackageLoader::releases(&public, &package.name).await?.pop();
			self.assert_evolves(&body, newest.as_ref()).await?;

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
			Self::copy_tree(&space, &public, &body, &mut writes).await?;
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
				basis: None,
				writes,
				dependencies,
			}
			.xok()
		})
	}

	/// Publish the release `release` names, already in `public` with every
	/// record it names, each written before it: `latest` moved to it where
	/// it is the newest, and the home record.
	async fn published(
		public: &Pds,
		release: &StrongRef,
		as_home: bool,
	) -> Result<ReleaseReport> {
		let entry =
			Self::read_exact(public, &ReleaseRecord::COLLECTION, release)
				.await?;
		let package = EntityBodyRecord::try_from(entry.value.clone())?
			.get::<Package>()?;
		let mut writes = ConvergeReport {
			dry_run: public.is_dry_run(),
			..default()
		};
		writes.unchanged.push(entry.strong_ref());
		Self::converge_latest(
			public,
			public,
			&package,
			entry.value,
			&mut writes,
		)
		.await?;
		if as_home {
			Self::converge_home(public, &package.name, &mut writes).await?;
		}
		ReleaseReport {
			package,
			record: release.clone(),
			basis: None,
			writes,
			dependencies: Vec::new(),
		}
		.xok()
	}

	/// Delete `package`'s releases older than its newest `keep` from its
	/// space and from the public repo, then each repo's folder records no
	/// branch, package or release left there reaches and the space's scene
	/// records no other record there names, so the PDS collects every blob
	/// nothing still references. The release `latest` holds is always kept,
	/// as is each prerelease. A public scene record stays, since a document
	/// of the account's may link it.
	///
	/// While another process reads the account's directory
	/// ([`Pds::alone`]), its releases alone go: what that process opened may
	/// name the rest, which the next prune finds.
	///
	/// A pruned version is gone for whoever pinned it. Never run beside a
	/// compile or a publish of the same account over the network, whose
	/// folders and scenes no record names until its last write; one in its
	/// directory is waited for.
	///
	/// ## Errors
	/// Errors when a repo cannot be listed or a delete is refused.
	pub async fn prune(
		&self,
		package: &PackageName,
		keep: usize,
	) -> Result<PruneReport> {
		let _holding = self.pds.hold().await?;
		let alone = self.pds.alone()?;
		let space = self.pds.package_space(package.as_str())?;
		let mut report = PruneReport {
			package: package.clone(),
			dry_run: self.pds.is_dry_run(),
			releases: default(),
			folders: default(),
			scenes: default(),
			freed: 0,
		};
		for repo in [&self.public()?, &space] {
			let latest = repo
				.get_record(
					&ReleaseRecord::COLLECTION,
					&Self::latest_rkey(package),
				)
				.await?
				.map(|entry| entry.cid);
			let mut releases = PackageLoader::releases(repo, package).await?;
			releases.truncate(releases.len().saturating_sub(keep));
			releases.retain(|entry| Some(&entry.cid) != latest.as_ref());
			let removed = releases
				.iter()
				.map(|entry| entry.uri.clone())
				.collect::<HashSet<_>>();

			// what every other record names, read before anything is deleted
			let mut scenes = Vec::new();
			let mut folders = HashMap::<Cid, RecordEntry>::default();
			let mut named = String::new();
			let mut held = HashSet::<Cid>::default();
			let collections = match repo.scope() == space.scope() {
				true => repo
					.list_refs()
					.await?
					.into_iter()
					.map(|entry| entry.uri.collection().clone())
					.collect::<BTreeSet<_>>(),
				false => [
					BranchRecord::COLLECTION,
					PackageRecord::COLLECTION,
					ReleaseRecord::COLLECTION,
					FolderRecord::COLLECTION,
				]
				.into_iter()
				.collect(),
			};
			for collection in &collections {
				for entry in repo.list_records(collection).await? {
					if collection == &SceneRecord::COLLECTION {
						scenes.push(entry);
					} else if collection == &FolderRecord::COLLECTION {
						folders.insert(entry.cid.clone(), entry);
					} else if !removed.contains(&entry.uri) {
						named.push_str(&Self::names(&entry.value));
						held.extend(
							entry
								.value
								.blob_refs()
								.into_iter()
								.map(|blob| blob.cid),
						);
					}
				}
			}
			// every folder those reach names what is beneath it
			let mut reached = folders
				.keys()
				.filter(|cid| named.contains(cid.to_string().as_str()))
				.cloned()
				.collect::<Vec<_>>();
			while let Some(cid) = reached.pop() {
				let Some(entry) = folders.remove(&cid) else {
					continue;
				};
				named.push_str(&entry.value.to_json_string());
				let folder = entry.value.into_serde::<FolderRecord>()?;
				held.extend(folder.blobs().cloned());
				reached.extend(folder.children().cloned());
			}
			// a scene is keyed by its content's cid, so its rkey names it
			scenes.retain(|entry| {
				let kept = named.contains(entry.uri.rkey().as_str());
				if kept {
					held.extend(
						entry
							.value
							.blob_refs()
							.into_iter()
							.map(|blob| blob.cid),
					);
				}
				!kept
			});

			// what names a record goes before it
			let unnamed = folders
				.into_values()
				.chain(scenes)
				.filter(|_| alone.is_some());
			for entry in releases.into_iter().chain(unnamed) {
				repo.delete_record(entry.uri.collection(), entry.uri.rkey())
					.await?;
				for blob in entry.value.blob_refs() {
					// each blob once, one more reference to it frees nothing
					if held.insert(blob.cid) {
						report.freed += blob.size;
					}
				}
				let collection = entry.uri.collection();
				if collection == &ReleaseRecord::COLLECTION {
					&mut report.releases
				} else if collection == &FolderRecord::COLLECTION {
					&mut report.folders
				} else {
					&mut report.scenes
				}
				.push(entry.strong_ref());
			}
		}
		report.xok()
	}

	/// The text of `value`, which names every record it holds the cid of,
	/// without the [`DroppedFolders`] its edits left behind.
	fn names(value: &AtprotoValue) -> String {
		match EntityBodyRecord::try_from(value.clone()) {
			Ok(mut body) => {
				body.remove(&DroppedFolders::DEF);
				AtprotoValue::from(body).to_json_string()
			}
			Err(_) => value.to_json_string(),
		}
	}

	/// Converge the lexicon of each collection and each shape the release
	/// declares into `public`, one `com.atproto.lexicon.schema` record at
	/// its id, so a stranger reading a record of it resolves its `$type`. A
	/// def published before that the package no longer reaches is kept as it
	/// was. A collection or a shape another package defined is its
	/// publisher's, and touched nowhere here.
	async fn converge_lexicons(
		public: &Pds,
		body: &EntityBodyRecord,
		writes: &mut ConvergeReport,
	) -> Result {
		let mut lexicons = body
			.try_get::<Collections>()?
			.unwrap_or_default()
			.lexicons(&body.try_get()?.unwrap_or_default())?;
		let ids = lexicons
			.docs()
			.map(|doc| doc.id.clone())
			.collect::<HashSet<_>>();
		if ids.is_empty() {
			return OK;
		}
		for id in &ids {
			lexicons.keep_defs(
				public
					.get::<LexiconDoc>(&Rkey::parse(id.as_str())?)
					.await?
					.map(|entry| entry.value),
			);
		}
		let report = public
			.converge(
				lexicons
					.docs()
					.map(LexiconDoc::rkeyed)
					.collect::<Result<Vec<_>>>()?,
				&Converge::default()
					.with_scope(move |doc: &LexiconDoc| ids.contains(&doc.id)),
			)
			.await?;
		writes.created.extend(report.created);
		writes.updated.extend(report.updated);
		writes.unchanged.extend(report.unchanged);
		OK
	}

	/// Refuse `body` where a collection's fields strand the records stored
	/// under the `newest` release's, or a shape it offers the values stored
	/// under that, by atproto's rule ([`ValueSchema::record_breaks_from`]):
	/// each break named with its collection or shape and its field, and
	/// atproto's fix. One no release that reads declares is compared with
	/// the lexicon last published at its id, as is every group and document
	/// published beside them, whose name a stranger's lexicon may refer to.
	/// One first published is compared with nothing.
	async fn assert_evolves(
		&self,
		body: &EntityBodyRecord,
		newest: Option<&RecordEntry>,
	) -> Result {
		let public = self.public()?;
		let released = newest
			.and_then(|entry| {
				EntityBodyRecord::try_from(entry.value.clone()).ok()
			})
			.map(|body| {
				(
					body.try_get::<Collections>().ok().flatten(),
					body.try_get::<SchemaDefs>().ok().flatten(),
				)
			})
			.unwrap_or_default();
		let (before, before_defs) = (
			released.0.unwrap_or_default(),
			released.1.unwrap_or_default(),
		);
		let collections = body.try_get::<Collections>()?.unwrap_or_default();
		let defs = body.try_get::<SchemaDefs>()?.unwrap_or_default();
		// refused here too where one has no lexicon form
		let lexicons = collections.lexicons(&defs)?;
		let mut published = BTreeMap::new();
		for doc in lexicons.docs() {
			let rkey = Rkey::parse(doc.id.as_str())?;
			if let Some(entry) = public.get::<LexiconDoc>(&rkey).await? {
				published.insert(doc.id.clone(), (entry.value, doc));
			}
		}
		// each shape stored values are of, with the one released before it
		let shapes = collections
			.0
			.iter()
			.filter(|decl| !decl.typed)
			.filter_map(|decl| {
				let released = before
					.get(&decl.name)
					.and_then(|released| released.fields.as_ref());
				(
					"collection",
					"NSID",
					decl.name.main(),
					decl.fields.as_ref()?,
					released,
				)
					.xsome()
			})
			.chain(defs.offered().map(|(def, schema)| {
				let released = before_defs
					.offered()
					.find(|(released, _)| *released == def)
					.map(|(_, schema)| schema);
				("schema", "name", def.clone(), schema, released)
			}));
		let listed = |breaks: &[SchemaChange]| {
			breaks
				.iter()
				.map(ToString::to_string)
				.collect::<Vec<_>>()
				.join("; ")
		};
		// each side read from its lexicon, so what one names stands alike
		let since_published = |def: &DefId| -> Result<Vec<SchemaChange>> {
			match published.get(&def.lexicon()) {
				Some((before, after))
					if before.defs.contains_key(def.name()) =>
				{
					before.broken_by(def.name(), &after.def_schema(def.name())?)
				}
				_ => Vec::new().xok(),
			}
		};
		let mut compared = Vec::new();
		for (kind, renamed, def, fields, released) in shapes {
			let (since, breaks) = match released {
				Some(released) => {
					("its last release", fields.record_breaks_from(released))
				}
				None => ("the lexicon last published", since_published(&def)?),
			};
			if !breaks.is_empty() {
				bevybail!(
					"the {kind} `{def}` changed from {since} in ways that \
					 strand the records stored under it or the readers of \
					 its lexicon: {}. Keep the old field and add a new one \
					 under a new name, or give the {kind} a new {renamed}",
					listed(&breaks)
				);
			}
			compared.push(def);
		}
		// a group or a document takes a def of its own, which may be one
		// published for another
		for (_, after) in published.values() {
			for name in after.defs.keys() {
				let def = DefId::new(&after.id, name)?;
				if compared.contains(&def) {
					continue;
				}
				let breaks = since_published(&def)?;
				if !breaks.is_empty() {
					bevybail!(
						"`{def}` is published already for another shape, \
						 which a stranger's lexicon may refer to: {}. Rename \
						 the field or the document it is taken from, or \
						 offer the document under a name of its own with \
						 `<SchemaDef>`",
						listed(&breaks)
					);
				}
			}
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
				let released = Self {
					frozen_folders: default(),
					..self.clone()
				}
				.release(&resolved.record)
				.await?;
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

	/// What a release of `body`, a package record in `repo`, holds: its
	/// content with its drafts left out.
	///
	/// ## Errors
	/// Errors as [`PackageContent::read`] does.
	pub async fn content(
		&self,
		repo: &Pds,
		body: &EntityBodyRecord,
	) -> Result<PackageContent> {
		let mut body = body.clone();
		let mut files = FolderStore::new(repo.clone()).files_of(&body).await?;
		DraftDocuments::of(&body, &files)?.leave_out(
			&self.parsers,
			&mut body,
			&mut files,
		)?;
		PackageContent::of(&body, &files)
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
		// as the release of the path would hold them
		let mut files = compiled.files().clone().resolved();
		compiled.drafts().leave_out(
			&self.parsers,
			&mut compiled.body().clone(),
			&mut files,
		)?;
		if &files != released.files() {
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
	/// The folders of the space.
	folders: FolderStore,
	/// The package record's body, its dependencies pinned and its root the
	/// release's.
	body: EntityBodyRecord,
	/// Every file as the release holds it.
	files: FileIndex,
	/// The folders the release takes that its package record does not name.
	edit: FolderEdit,
	/// The backup of each folder the release keeps a copy of, by the repo it is
	/// in and the root of its files.
	backups: BTreeMap<FwdPath, (Pds, Cid)>,
	/// The package as the record declares it.
	package: Package,
	/// Each path dependency's own release.
	dependencies: Vec<ReleaseReport>,
	/// The newest release before it and the repo holding it.
	newest: Option<(Pds, RecordEntry)>,
}

impl Frozen {
	/// The release record this body becomes at `version`.
	fn release_at(&self, version: &Version) -> Result<ReleaseRecord> {
		let mut body = self.body.clone();
		body.insert(&Package {
			version: version.clone(),
			..self.package.clone()
		})?;
		ReleaseRecord::accept(body.with_collection(ReleaseRecord::COLLECTION))
	}
}

/// What one [`PackageReleaser::release`] or [`PackageReleaser::publish`]
/// wrote, for the package and each path dependency before it.
#[derive(Debug, Clone)]
pub struct ReleaseReport {
	/// The package and version released or published.
	pub package: Package,
	/// The release as it stands: in the public repo for a publish, and for a
	/// release in the space, unless only the public repo holds what it is.
	pub record: StrongRef,
	/// What the version follows from, `None` for a publish, which copies a
	/// release as it is.
	pub basis: Option<ReleaseBasis>,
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

/// What one [`PackageReleaser::prune`] deleted, or would.
#[derive(Debug, Clone)]
pub struct PruneReport {
	/// The package pruned.
	pub package: PackageName,
	/// Whether nothing was deleted, over a [`Pds::dry`] handle.
	pub dry_run: bool,
	/// The release records, the public repo's then the space's.
	pub releases: Vec<StrongRef>,
	/// The folder records nothing reached, the public repo's then the
	/// space's.
	pub folders: Vec<StrongRef>,
	/// The space's scene records nothing named.
	pub scenes: Vec<StrongRef>,
	/// The bytes of the blobs each repo no longer references, counted per
	/// repo, so a blob both held is counted twice though an account's PDS
	/// keeps one.
	pub freed: u64,
}

/// A line per release, then the totals.
impl core::fmt::Display for PruneReport {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let verb = if self.dry_run {
			"would delete"
		} else {
			"deleted"
		};
		for release in &self.releases {
			writeln!(f, "{verb} {}", release.uri)?;
		}
		writeln!(
			f,
			"{}: {verb} {} release(s), {} unreached folder(s) and {} unnamed \
			 scene(s), {:.1} MB",
			self.package,
			self.releases.len(),
			self.folders.len(),
			self.scenes.len(),
			self.freed as f64 / 1e6
		)
	}
}

/// Each dependency's lines, then `<package>@<version>`, what a release's
/// version follows from, and one converge line per record.
impl core::fmt::Display for ReleaseReport {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for dependency in &self.dependencies {
			write!(f, "{dependency}")?;
		}
		write!(f, "{}@{}", self.package.name, self.package.version)?;
		match &self.basis {
			Some(basis) => write!(f, ", {basis}")?,
			None => writeln!(f)?,
		}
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
		PackageReleaser::new(default(), PackageLoader::local_pds(source))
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

	const PLANS: &str = r#"<article {DocMeta{title:"Unannounced", draft:true}}><p>nine plans</p><Instance document="./Budget.bsx"/></article>"#;
	const BUDGET: &str =
		r#"<article {DocMeta{draft:true}}><p>one dollar</p></article>"#;

	/// The todos package with two drafts, one made with the other and edited,
	/// its entry ending in `more`.
	async fn with_drafts(more: &str) -> BlobStore {
		let source = todos("1.2.0").await;
		write(&source, &[
			(
				ENTRY.into(),
				format!(
					r#"<Package name="todos" version="1.2.0"/>
<Instance document="pages/About.bsx"/>
<a href="/plans">soon</a>{more}"#
				),
			),
			("todos/pages/Plans.bsx".into(), PLANS.into()),
			("todos/pages/Budget.bsx".into(), BUDGET.into()),
		])
		.await;
		source
	}

	/// The files the newest release of `source` in `repo` holds.
	async fn released(repo: &Pds, release: &ReleaseReport) -> FileIndex {
		let release = repo
			.get::<ReleaseRecord>(release.record.uri.rkey())
			.await
			.unwrap()
			.unwrap();
		FolderStore::new(repo.clone())
			.files_of(release.value.body())
			.await
			.unwrap()
	}

	/// What is published of a package holds no word of its drafts, neither
	/// their files, their scenes, their names nor the patches laid over
	/// them, which its branch keeps.
	#[beet_core::test]
	async fn leaves_its_drafts_out() {
		let source = with_drafts("").await;
		compiler(&source)
			.compile(&source, &fwd_path!(ENTRY))
			.await
			.unwrap();
		let patch = PatchRecord::parse(
			"pages/Plans.bsx#0/org.beet.core#docMeta.title",
			PatchOp::Set(Value::str("Renamed in secret")),
		)
		.unwrap();
		space(&source, "todos")
			.put_record(
				&PatchRecord::COLLECTION,
				Rkeyed::new(
					patch.rkey(),
					AtprotoValue::from_serde(&patch).unwrap(),
				),
			)
			.await
			.unwrap();
		let release = release(&source).await.unwrap();
		releaser(&source)
			.publish(&release.record, true)
			.await
			.unwrap();

		let files = released(&public(&source), &release).await;
		files
			.paths()
			.map(ToString::to_string)
			.collect::<Vec<_>>()
			.xpect_eq(vec!["logo.png", "main.bsx", "pages/About.bsx"]);
		let secrets = [
			"nine plans",
			"one dollar",
			"Unannounced",
			"Renamed in secret",
			"Plans.bsx",
			"Budget.bsx",
		];
		let holds = |bytes: &[u8], text: &str| {
			bytes
				.windows(text.len())
				.any(|window| window == text.as_bytes())
		};
		let snapshot = snapshot(&source).await;
		for secret in secrets {
			let named = |is_space: bool| {
				snapshot.iter().any(|(path, bytes)| {
					path.as_str().strip_prefix(".beet/pds/").is_some_and(
						|path| path.starts_with("space/") == is_space,
					) && holds(bytes, secret)
				})
			};
			(secret, named(true), named(false)).xpect_eq((secret, true, false));
		}

		// what a checkout compiles to is compared as it would release
		let compiled = compiler(&source)
			.compile(&source, &fwd_path!(ENTRY))
			.await
			.unwrap();
		let repo = space(&source, "todos");
		let record = repo
			.get::<PackageRecord>(compiled.package_record.uri.rkey())
			.await
			.unwrap()
			.unwrap();
		let frozen = repo
			.get::<ReleaseRecord>(release.record.uri.rkey())
			.await
			.unwrap()
			.unwrap();
		PackageContent::read(&repo, frozen.value.body())
			.await
			.unwrap()
			.differences(
				&releaser(&source)
					.content(&repo, record.value.body())
					.await
					.unwrap(),
			)
			.xpect_empty();
	}

	/// A package showing its drafts in production releases them.
	#[beet_core::test]
	async fn keeps_drafts_a_package_shows() {
		let source = with_drafts("<DraftPolicy in_production=true/>").await;
		let release = release(&source).await.unwrap();
		released(&space(&source, "todos"), &release)
			.await
			.scene(&fwd_path!("pages/Plans.bsx"))
			.xpect_some();
	}

	/// A finished document made with a draft stops its release, which would
	/// hold the page without the part, and so does an entry that is one.
	#[beet_core::test]
	async fn refuses_to_release_what_is_made_with_a_draft() {
		release(
			&with_drafts(r#"<Instance document="pages/Plans.bsx"/>"#).await,
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("- `main.bsx` names `pages/Plans.bsx`")
		.xpect_contains("Remove `draft = true`")
		.xnot()
		.xpect_contains("names `pages/Budget.bsx`");
		let source = todos("1.2.0").await;
		write(&source, &[(
			ENTRY.into(),
			r#"<Package name="todos" version="1.2.0" {DocMeta{draft:true}}/>"#
				.into(),
		)])
		.await;
		release(&source)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`main.bsx` is the entry of `todos` and a draft");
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
	/// one last published is refused at every version, naming the collection,
	/// the field and the fix, with nothing written, a first release and an
	/// allowed change published.
	#[beet_core::test]
	async fn refuses_a_breaking_lexicon_change() {
		let title = r#"<StringField name="title"/>"#;
		for version in ["0.0.3", "0.2.3", "1.2.3"] {
			let source = todos(version).await;
			for fields in
				[title, &format!(r#"{title}<BoolField name="done"/>"#)]
			{
				with_collection(&source, version, fields).await;
				let released = release(&source).await.unwrap();
				releaser(&source)
					.publish(&released.record, false)
					.await
					.unwrap();
			}
			let releases = async || {
				PackageLoader::releases(
					&space(&source, "todos"),
					&PackageName::parse("todos").unwrap(),
				)
				.await
				.unwrap()
				.len()
			};
			releases().await.xpect_eq(2);
			// no declared version permits it
			with_collection(&source, "9.0.0", r#"<I64Field name="title"/>"#)
				.await;
			release(&source)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("`org.beet.todos.todo`")
				.xpect_contains("`title` changed from a string to an integer")
				.xpect_contains("new NSID");
			releases().await.xpect_eq(2);
		}
	}

	/// A shape offered by its id is published in its lexicon and evolves as
	/// a collection's fields do: a bound moved is refused naming the id,
	/// and one no longer offered stays published.
	#[beet_core::test]
	async fn an_offered_shape_evolves_as_a_collection_does() {
		let source = todos("0.0.3").await;
		let publish = async |max: u8, offered: &[&str]| {
			let defs = offered
				.iter()
				.map(|name| {
					format!(
						r#"<SchemaDef name="org.beet.todos.shapes#{name}" document="{name}.bsx"/>"#
					)
				})
				.collect::<String>();
			let shape = |name: &str, fields: String| {
				(format!("todos/{name}.bsx"), fields)
			};
			write(&source, &[
				shape("item", format!(r#"<U8Field name="effort" max={max}/>"#)),
				shape("place", r#"<StringField name="town"/>"#.into()),
				(
					ENTRY.into(),
					format!(r#"<Package name="todos" version="0.0.3"/>{defs}"#),
				),
			])
			.await;
			let released = release(&source).await?;
			releaser(&source).publish(&released.record, false).await
		};
		let defs = async || {
			public(&source)
				.get::<LexiconDoc>(
					&Rkey::parse("org.beet.todos.shapes").unwrap(),
				)
				.await
				.unwrap()
				.unwrap()
				.value
				.defs
				.into_keys()
				.collect::<Vec<_>>()
		};
		publish(5, &["item", "place"]).await.unwrap();
		defs().await.xpect_eq(vec!["item", "place"]);
		publish(4, &["item", "place"])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`org.beet.todos.shapes#item`")
			.xpect_contains("changed from its last release")
			.xpect_contains("lowered its maximum value from 5 to 4");
		publish(6, &["item", "place"])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("raised its maximum value from 5 to 6");
		publish(5, &["item"]).await.unwrap();
		defs().await.xpect_eq(vec!["item", "place"]);
	}

	/// A shape naming itself and another's, no longer offered then offered
	/// again as it was, is no change from the lexicon last published.
	#[beet_core::test]
	async fn an_unchanged_shape_is_offered_again() {
		let source = todos("0.0.3").await;
		let mut people = LexiconSet::default();
		people
			.insert_value_schema(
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
		let lexicons = PublishedLexicons::offline()
			.with_lexicon(people.get("com.example.people").unwrap().clone());
		let id = "org.beet.todos.shapes#comment";
		let publish = async |defs: String| {
			write(&source, &[
				(
					"todos/Comment.bsx".into(),
					format!(
						r#"<StringField name="text"/>
<SchemaField name="author" schema="com.example.people#author"/>
<ListField name="replies"><SchemaField schema="{id}"/></ListField>"#
					),
				),
				(
					ENTRY.into(),
					format!(r#"<Package name="todos" version="0.0.3"/>{defs}"#),
				),
			])
			.await;
			let compiled = compiler(&source)
				.with_lexicons(lexicons.clone())
				.compile(&source, &FwdPath::new(ENTRY).unwrap())
				.await?;
			let released =
				releaser(&source).release(&compiled.package_record).await?;
			releaser(&source).publish(&released.record, false).await
		};
		let offer =
			format!(r#"<SchemaDef name="{id}" document="Comment.bsx"/>"#);
		publish(offer.clone()).await.unwrap();
		source
			.remove(&fwd_path!("todos/Comment.bsx"))
			.await
			.unwrap();
		write(&source, &files("0.0.3", "about")).await;
		let released = release(&source).await.unwrap();
		releaser(&source)
			.publish(&released.record, false)
			.await
			.unwrap();
		// the newest release offers it no more, so the lexicon answers
		publish(offer).await.unwrap();
	}

	/// A group is published as a def, and a document a field names as one of
	/// its name: a bound tightened within one strands what is stored where a
	/// new name for it does not, and a def published is never withdrawn, a
	/// lexicon published before groups had defs compared by what it said.
	#[beet_core::test]
	async fn a_group_evolves_as_its_collection_does() {
		let fields = |cover: &str, most: u8| {
			format!(
				r#"<StringField name="title"/>
<DocumentField name="cover" document="./{cover}.bsx"/>
<GroupField name="framing"><U8Field name="tone" max={most}/></GroupField>"#
			)
		};
		let source = todos("0.0.3").await;
		write(
			&source,
			&["Cover", "Sleeve"].map(|name| {
				(
					format!("todos/{name}.bsx"),
					r#"<U8Field name="hue"/>"#.to_string(),
				)
			}),
		)
		.await;
		let publish = async |fields: &str| {
			with_collection(&source, "0.0.3", fields).await;
			let released = release(&source).await?;
			releaser(&source).publish(&released.record, false).await
		};
		let rkey = Rkey::parse("org.beet.todos.todo").unwrap();
		let defs = async || {
			public(&source)
				.get::<LexiconDoc>(&rkey)
				.await
				.unwrap()
				.unwrap()
				.value
				.defs
				.into_keys()
				.collect::<Vec<_>>()
		};
		publish(&fields("Cover", 9)).await.unwrap();
		defs().await.xpect_eq(vec!["cover", "framing", "main"]);
		publish(&fields("Cover", 8))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"`framing.tone` lowered its maximum value from 9 to 8",
			);
		// the published lexicon of a release that said `unknown` of a group,
		// which the newest release's fields answer for
		let mut older = public(&source)
			.get::<LexiconDoc>(&rkey)
			.await
			.unwrap()
			.unwrap()
			.value;
		let LexiconKind::Record { record, .. } =
			&mut older.defs.get_mut("main").unwrap().kind
		else {
			panic!("a collection's main is its record");
		};
		record.shape = None;
		let LexiconKind::Object(object) = &mut record.kind else {
			panic!("a record is an object");
		};
		object
			.properties
			.insert("framing".into(), LexiconSchema::unknown(""));
		public(&source).put(&older.rkeyed().unwrap()).await.unwrap();
		let style =
			r#"<GroupField name="style"><BoolField name="flat"/></GroupField>"#;
		publish(&format!("{}{style}", fields("Cover", 9)))
			.await
			.unwrap();
		defs()
			.await
			.xpect_eq(vec!["cover", "framing", "main", "style"]);
		publish(&fields("Sleeve", 9)).await.unwrap();
		defs()
			.await
			.xpect_eq(vec!["cover", "framing", "main", "sleeve", "style"]);
		// a name once published stays the shape it was
		let other =
			r#"<GroupField name="style"><U8Field name="flat"/></GroupField>"#;
		publish(&format!("{}{other}", fields("Sleeve", 9)))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`org.beet.todos.todo#style` is published already")
			.xpect_contains(
				"`flat` changed from a boolean to an unsigned integer",
			);
	}

	/// The todos package at `version`, its card exported and declaring
	/// `fields`.
	async fn with_card(source: &BlobStore, version: &str, fields: &str) {
		write(source, &[
			(
				ENTRY.into(),
				format!(
					r#"<Package name="todos" version="{version}"><Export path="Card.bsx"/></Package>"#
				),
			),
			("todos/Card.bsx".into(), fields.into()),
		])
		.await;
	}

	const TITLE: &str = r#"<StringField name="title"/>"#;
	const TITLE_BODY: &str =
		r#"<StringField name="title"/><h2>{$prop:title}</h2>"#;
	const TITLE_COUNT: &str =
		r#"<StringField name="title"/><U8Field name="count"/>"#;
	const COUNT: &str = r#"<U8Field name="count"/>"#;

	/// Each level of change takes its version from the newest release,
	/// whether or not the declared one moved, and the declared one is a
	/// floor alone.
	#[beet_core::test]
	async fn the_version_follows_the_change() {
		for (newest, declared, card, expected) in [
			// a fix, an addition and a break, nothing declared
			("0.0.3", "0.0.3", TITLE_BODY, "0.0.4"),
			("0.0.3", "0.0.3", TITLE_COUNT, "0.0.4"),
			("0.0.3", "0.0.3", COUNT, "0.0.4"),
			("0.2.3", "0.2.3", TITLE_BODY, "0.2.4"),
			("0.2.3", "0.2.3", TITLE_COUNT, "0.2.4"),
			("0.2.3", "0.2.3", COUNT, "0.3.0"),
			("1.2.3", "1.2.3", TITLE_BODY, "1.2.4"),
			("1.2.3", "1.2.3", TITLE_COUNT, "1.3.0"),
			("1.2.3", "1.2.3", COUNT, "2.0.0"),
			// a floor below the newest, between it and what the change
			// requires, and above that
			("1.2.3", "0.9.0", TITLE_COUNT, "1.3.0"),
			("1.2.3", "1.2.9", TITLE_COUNT, "1.3.0"),
			("1.2.3", "1.2.9", TITLE_BODY, "1.2.9"),
			("1.2.3", "3.0.0", COUNT, "3.0.0"),
		] {
			let source = source(&[]).await;
			with_card(&source, newest, TITLE).await;
			let first = release(&source).await.unwrap();
			first.package.version.to_string().xpect_eq(newest);
			first.basis.xpect_eq(Some(ReleaseBasis::First));
			with_card(&source, declared, card).await;
			release(&source)
				.await
				.unwrap()
				.package
				.version
				.to_string()
				.xpect_eq(expected);
		}
	}

	/// A release says what it compared with and each change, and one that
	/// changes nothing says so and is the release it already is.
	#[beet_core::test]
	async fn a_release_says_why() {
		let source = source(&[]).await;
		with_card(&source, "0.2.3", TITLE).await;
		release(&source)
			.await
			.unwrap()
			.to_string()
			.xpect_contains("todos@0.2.3, the first release\n");
		with_card(&source, "0.2.3", COUNT).await;
		let broken = release(&source).await.unwrap();
		broken.to_string().xpect_contains(
			"todos@0.3.0, a break from 0.2.3\n  break: `Card.bsx` prop \
			 `title` removed\n  addition: `Card.bsx` prop `count` added\n",
		);
		let again = release(&source).await.unwrap();
		again.is_noop().xpect_true();
		again.record.xpect_eq(broken.record);
		again
			.to_string()
			.xpect_contains("todos@0.3.0, unchanged from 0.3.0\n");
	}

	/// Content the public repo already released, ie from another checkout,
	/// is that release however long after it compiled, and a publish of it
	/// moves `latest` alone.
	#[beet_core::test]
	async fn a_published_release_is_not_made_again() {
		let bucket = Pds::new(EmulatorPds::new(
			Did::parse(LinkedRepo::LOCAL_DID).unwrap(),
			BlobStore::temp(),
		));
		let releaser =
			|source: &BlobStore| releaser(source).with_public(bucket.clone());
		let release = async |source: &BlobStore| {
			let compiled = compiler(source)
				.compile(source, &fwd_path!(ENTRY))
				.await
				.unwrap();
			releaser(source)
				.release(&compiled.package_record)
				.await
				.unwrap()
		};
		let here = todos("1.2.0").await;
		let first = release(&here).await;
		releaser(&here).publish(&first.record, false).await.unwrap();

		let elsewhere = todos("1.2.0").await;
		let same = release(&elsewhere).await;
		same.is_noop().xpect_true();
		same.record.uri.scope().xpect_eq(RepoScope::Public);
		same.record.cid.clone().xpect_eq(first.record.cid.clone());
		releaser(&elsewhere)
			.publish(&same.record, false)
			.await
			.unwrap()
			.is_noop()
			.xpect_true();

		// changed there, it follows the release published from here
		write(&elsewhere, &files("1.2.0", "changed")).await;
		let changed = release(&elsewhere).await;
		changed.package.version.to_string().xpect_eq("1.2.1");
		releaser(&elsewhere)
			.publish(&changed.record, false)
			.await
			.unwrap();
		latest(&bucket).await.xpect_eq(Some("1.2.1".into()));
	}

	/// A path dependency released from another checkout changes nothing of
	/// its dependent, whichever repo its pin was read from.
	#[beet_core::test]
	async fn a_dependency_published_elsewhere_changes_nothing() {
		let bucket = Pds::new(EmulatorPds::new(
			Did::parse(LinkedRepo::LOCAL_DID).unwrap(),
			BlobStore::temp(),
		));
		let checkout = async || {
			source(&[
				(
					ENTRY,
					r#"<Package name="todos" version="1.0.0"><Dependency path="../widgets"/></Package>
<Instance document="widgets/Card.bsx"/>"#,
				),
				("widgets/main.bsx", WIDGETS),
				("widgets/Card.bsx", "<p>card</p>"),
			])
			.await
		};
		let push = async |source: &BlobStore| {
			let compiled = compiler(source)
				.compile(source, &fwd_path!(ENTRY))
				.await
				.unwrap();
			let releaser = releaser(source).with_public(bucket.clone());
			let released =
				releaser.release(&compiled.package_record).await.unwrap();
			releaser.publish(&released.record, false).await.unwrap();
			released
		};
		let first = push(&checkout().await).await;
		let elsewhere = push(&checkout().await).await;
		elsewhere.is_noop().xpect_true();
		elsewhere.record.cid.xpect_eq(first.record.cid);
	}

	/// The newest release holds no prerelease, so one declared is a floor
	/// like any other, stands while its content does and is refused once
	/// that changes.
	#[beet_core::test]
	async fn a_declared_prerelease_is_never_rewritten() {
		let source = source(&[]).await;
		with_card(&source, "0.2.3", TITLE).await;
		release(&source).await.unwrap();
		with_card(&source, "1.0.0-alpha.1", COUNT).await;
		let alpha = release(&source).await.unwrap();
		alpha.package.version.to_string().xpect_eq("1.0.0-alpha.1");
		let again = release(&source).await.unwrap();
		again.is_noop().xpect_true();
		again.record.xpect_eq(alpha.record.clone());

		with_card(&source, "1.0.0-alpha.1", TITLE_COUNT).await;
		let err = release(&source).await.unwrap_err().to_string();
		err.clone()
			.xpect_contains("todos@1.0.0-alpha.1")
			.xpect_contains(alpha.record.cid.as_str())
			.xpect_contains("declare a higher version");
		// the cid the rewrite would have written beside the one standing
		err.matches("bafyrei").count().xpect_eq(2);
		with_card(&source, "1.0.0-alpha.2", TITLE_COUNT).await;
		release(&source)
			.await
			.unwrap()
			.package
			.version
			.to_string()
			.xpect_eq("1.0.0-alpha.2");
	}

	/// A newest release whose surface does not read is a break saying why,
	/// since nothing shows the two compatible.
	#[beet_core::test]
	async fn an_unreadable_release_is_a_break() {
		let source = source(&[]).await;
		with_card(&source, "0.2.3", TITLE).await;
		let first = release(&source).await.unwrap();
		let space = space(&source, "todos");
		let scene = space
			.get::<ReleaseRecord>(first.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value
			.into_body()
			.xmap(async |body| {
				FolderStore::new(space.clone()).files_of(&body).await
			})
			.await
			.unwrap()
			.scene(&fwd_path!("Card.bsx"))
			.unwrap()
			.record
			.clone();
		space
			.delete_record(
				&SceneRecord::COLLECTION,
				space.scene_ref(&scene).uri.rkey(),
			)
			.await
			.unwrap();
		with_card(&source, "0.2.3", TITLE_BODY).await;
		release(&source)
			.await
			.unwrap()
			.to_string()
			.xpect_contains("todos@0.3.0, a break from 0.2.3")
			.xpect_contains("the release before it does not read")
			.xpect_contains("the scene of `Card.bsx`");
	}

	/// A newest release naming no root folder shows nothing of its surface,
	/// so it is a break rather than one that offered nothing.
	#[beet_core::test]
	async fn a_release_with_no_files_is_a_break() {
		let source = source(&[]).await;
		with_card(&source, "0.2.3", TITLE).await;
		let first = release(&source).await.unwrap();
		let space = space(&source, "todos");
		let rkey = first.record.uri.rkey();
		let mut body = space
			.get::<ReleaseRecord>(rkey)
			.await
			.unwrap()
			.unwrap()
			.value
			.into_body();
		body.remove(&RootFolder::DEF);
		space
			.put_record(
				&ReleaseRecord::COLLECTION,
				Rkeyed::new(rkey.clone(), body.into()),
			)
			.await
			.unwrap();
		release(&source)
			.await
			.unwrap()
			.to_string()
			.xpect_contains("todos@0.3.0, a break from 0.2.3")
			.xpect_contains("it names no root folder");
	}

	/// `latest` follows the newest plain version: a prerelease leaves it
	/// alone.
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

	/// A prune keeps the newest releases and `latest`'s, deletes the older
	/// with the scenes only they named, frees their blobs, and leaves the
	/// kept release and the branch readable. A dry one deletes nothing.
	#[beet_core::test]
	async fn prunes_the_oldest_releases() {
		let source = todos("1.0.0").await;
		for (version, page) in
			[("1.0.0", "one"), ("1.1.0", "two"), ("1.2.0", "three")]
		{
			write(&source, &files(version, page)).await;
			let released = release(&source).await.unwrap();
			releaser(&source)
				.publish(&released.record, false)
				.await
				.unwrap();
		}
		let name = PackageName::parse("todos").unwrap();
		let versions = async |repo: Pds| {
			PackageLoader::releases(&repo, &name)
				.await
				.unwrap()
				.iter()
				.map(|entry| entry.uri.rkey().to_string())
				.collect::<Vec<_>>()
		};
		let scenes = async || {
			space(&source, "todos")
				.list_records(&SceneRecord::COLLECTION)
				.await
				.unwrap()
				.len()
		};
		let (before, blobs) = (
			scenes().await,
			space(&source, "todos").list_blobs().await.unwrap().len(),
		);

		let dry = PackageReleaser::new(
			default(),
			PackageLoader::local_pds(&source).dry(),
		)
		.prune(&name, 1)
		.await
		.unwrap();
		dry.dry_run.xpect_true();
		scenes().await.xpect_eq(before);
		versions(public(&source)).await.len().xpect_eq(3);

		let pruned = releaser(&source).prune(&name, 1).await.unwrap();
		rkeys(&pruned.releases).xpect_eq(rkeys(&dry.releases));
		rkeys(&pruned.scenes).xpect_eq(rkeys(&dry.scenes));
		pruned.folders.len().xpect_eq(dry.folders.len());
		pruned.freed.xpect_eq(dry.freed);
		(pruned.freed > 0).xpect_true();
		pruned.scenes.is_empty().xpect_false();
		for repo in [public(&source), space(&source, "todos")] {
			versions(repo.clone()).await.xpect_eq(vec!["todos:1.2.0"]);
			latest(&repo).await.xpect_eq(Some("1.2.0".into()));
			// both repos lose the folders of what was pruned
			let scope = repo.scope().clone();
			pruned
				.folders
				.iter()
				.any(|folder| folder.uri.scope() == &scope)
				.xpect_true();
		}
		(space(&source, "todos").list_blobs().await.unwrap().len() < blobs)
			.xpect_true();
		// everything left still loads, and nothing is left to prune
		release(&source).await.unwrap().is_noop().xpect_true();
		let again = releaser(&source).prune(&name, 0).await.unwrap();
		again.releases.is_empty().xpect_true();
		again.folders.is_empty().xpect_true();
		again.scenes.is_empty().xpect_true();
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
		// two scenes, their two folders, the release and latest
		published.writes.created.len().xpect_eq(6);
		let public = public(&source);
		let release = public
			.get::<ReleaseRecord>(released.record.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.value;
		let files = FolderStore::new(public.clone())
			.files_of(release.body())
			.await
			.unwrap();
		for (_, blob) in files.blobs() {
			public.get_blob(&blob.cid).await.unwrap().xpect_some();
		}
		for (_, scene) in files.scenes() {
			let copy = public
				.get_record(&SceneRecord::COLLECTION, &scene.record.rkey())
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
		again.writes.unchanged.len().xpect_eq(6);
		snapshot(&source).await.xpect_eq(before);
	}

	/// A publish into another public repo, a deploy's bucket, writes the
	/// same bytes there, unchanged a second time, and a version published
	/// with other bytes, ie released on another machine, is refused rather
	/// than put.
	#[beet_core::test]
	async fn publishes_into_another_public_repo() {
		let bucket = Pds::new(EmulatorPds::new(
			Did::parse(LinkedRepo::LOCAL_DID).unwrap(),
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
		let dry = PackageReleaser::new(
			default(),
			PackageLoader::local_pds(&source).dry(),
		)
		.publish(&released.record, true)
		.await
		.unwrap();
		dry.to_string().xpect_contains("would create");
		dry.writes.created.len().xpect_eq(7);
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
	<Collection name="org.beet.beetmania.visitLabel" owner="package" labels="org.beet.beetmania.visit" create="role:moderator"/>
	<Collection name="app.bsky.actor.profile" from="public"/>
	<Instance document="./pages/Card" props={title:"One"}/>
	<Instance document="pages/About.bsx" {LoadRoot}/>
</main>"#,
			),
			(
				"todos/pages/Card.bsx",
				r#"<StringField name="title"/>
<U32Field name="count" default=3/>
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

		let lexicons = LexiconSet::beet("beet.org", []).unwrap();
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
