//! [`PdsStore`]: a package on a PDS as a store, its paths answered from the
//! tree of folders a record names and its bytes fetched by cid.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::RwLock;
use bytes::Bytes;
use core::ops::Range;

/// A package on a PDS as a [`BlobStore`], over a scoped [`Pds`] and nothing
/// else: the package store of a runtime booted from records alone.
///
/// The path-keyed half walks the folders beneath a record's [`RootFolder`],
/// reading a path's ancestors alone: in the package's space a
/// branch's working files ([`BranchRecord`]), in the public repo a published
/// version's ([`ReleaseRecord`]), and a release frozen in the space reads the
/// same way. The content-keyed half is the protocol's own: a path's bytes are
/// the blob its [`BlobRef`] names, fetched through [`Pds::get_blob`] and so
/// hashed against that cid before they are answered, a mismatch an error
/// naming the path and both cids.
///
/// The record is read once, on first use, and its root held: a runtime runs
/// one version of its package, and [`refresh`](Self::refresh) reads it again.
/// A branch is written by uploading the blob, writing the folders above the
/// file and swapping the root its record names, under a precondition on the
/// version read. A writer finding another moved it edits the tree it left
/// instead, so two writing different files both land, and only one whose own
/// file moved is refused, a [`BlobConflict`]; several files written together
/// ([`BlobProvider::insert_many`]) are one swap. A release is never written. Which
/// credential reaches the space is the [`Pds`]'s business, so over an
/// anonymous [`XrpcPds`](crate::prelude::XrpcPds) a write is refused by the
/// PDS itself. A file of any length is uploaded a part at a time, up to what
/// the server takes ([`Pds::check_blob_limit`]), and a range is read from the
/// cache, or without one from the blob as it arrives.
///
/// A repo's records as tables are another store's, `PdsTableStore`.
///
/// Selected by a package uri through [`BlobStoreProvider::from_uri`]:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let pds = Pds::temp();
/// let name = PackageName::parse("todos").unwrap();
/// let blob = pds.upload_blob(b"hi".to_vec(), MediaType::Text).await?;
/// let files = FileIndex::from_iter([(fwd_path!("hello.txt"), blob)]);
/// let root = FolderStore::new(pds.clone()).write_files(files).await?.unwrap();
/// let release = EntityBodyRecord::new(ReleaseRecord::COLLECTION)
/// 	.with(&Provenance::default())?
/// 	.with(&Package::new(name.clone(), Version::parse("1.0.0")?))?
/// 	.with(&SourceBranch(StrongRef::new(
/// 		pds.uri(&BranchRecord::COLLECTION, &PackageVariant::Branch(BranchName::MAIN).rkey(&name)),
/// 		Cid::new(Cid::DAG_CBOR, b"branch"),
/// 	)))?
/// 	.with(&root)?;
/// pds.put(&ReleaseRecord::accept(release)?.rkeyed()).await?;
/// let store = BlobStore::new(PdsStore::new(
/// 	pds,
/// 	name,
/// 	PackageVariant::Version(Version::parse("1.0.0")?),
/// ));
/// store.get(&fwd_path!("hello.txt")).await?.to_vec().xpect_eq(b"hi".to_vec());
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
///
/// A component landing its [`BlobStore`] on insert, as every concrete store
/// does, though it reflects nothing, a [`Pds`] being erased.
#[derive(Clone, Component)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct PdsStore {
	pds: Pds,
	name: PackageName,
	variant: PackageVariant,
	/// The folder this view is scoped to within the package.
	subfolder: FwdPath,
	folders: FolderStore,
	/// The root the record names once read, `None` within for a package
	/// holding no file, shared by every view of one store.
	root: Arc<RwLock<Option<Option<Cid>>>>,
	/// Held as the record is first read, so readers at once share the read.
	reading: KeyedLocks,
	/// Where fetched blobs are kept, `None` to fetch every read.
	cache: Option<BlobCache>,
}

impl core::fmt::Debug for PdsStore {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("PdsStore")
			.field("pds", &self.pds)
			.field("package", &self.name)
			.field("variant", &self.variant)
			.finish()
	}
}

impl PdsStore {
	/// The provider id.
	pub const ID: &'static str = "pds";

	/// The package `name` at its `variant` in the repo `pds` is scoped to.
	pub fn new(pds: Pds, name: PackageName, variant: PackageVariant) -> Self {
		Self {
			folders: FolderStore::new(pds.clone()),
			pds,
			name,
			variant,
			subfolder: default(),
			root: default(),
			reading: default(),
			cache: None,
		}
	}

	/// Read folders through `folders`, those of this store's repo another
	/// reader of the package keeps.
	pub fn with_folders(mut self, folders: FolderStore) -> Self {
		self.folders = folders;
		self
	}

	/// Keep every blob read in `cache`, so a path read twice, or a blob
	/// another package holds too, is fetched once.
	pub fn with_cache(mut self, cache: BlobCache) -> Self {
		self.cache = Some(cache);
		self
	}

	/// Read from `root` on, in every view of this store: the one the record
	/// names as another reader of the package just read it, `None` for a
	/// package holding no file.
	pub fn hold_root(&self, root: Option<Cid>) {
		*self.root.write().unwrap() = Some(root);
	}

	/// Read the record again on the next read, in every view of this store:
	/// it may have moved.
	pub fn forget_root(&self) { *self.root.write().unwrap() = None; }

	/// The folders this keeps, for another reader of the package to share.
	pub fn folders(&self) -> &FolderStore { &self.folders }

	/// Where fetched blobs are kept, `None` where every read fetches.
	pub fn cache(&self) -> Option<&BlobCache> { self.cache.as_ref() }

	/// The store a package uri names: its PDS (the did's own over xrpc, or
	/// one emulated in the store `?pds=` names), scoped to the repo it names.
	/// A space of the did's own PDS is read as the account this machine is
	/// signed in to ([`XrpcPds::signed_in`]).
	///
	/// ## Errors
	/// Errors on a uri naming no emulated PDS in a build with no network
	/// half (`atproto`).
	#[cfg(feature = "std")]
	pub fn from_uri(uri: &PackageUri) -> Result<Self> {
		let pds = match &uri.pds {
			Some(store) => Pds::new(EmulatorPds::new(
				uri.did.clone(),
				BlobStoreProvider::from_uri(store)?.into_blob_store(),
			)),
			// a space answers its account alone, where the public repo asks
			// for no session
			#[cfg(feature = "atproto")]
			None if uri.space.is_some() => Pds::new(XrpcPds::signed_in(uri.did.clone())),
			#[cfg(feature = "atproto")]
			None => Pds::new(XrpcPds::new(uri.did.clone())),
			#[cfg(not(feature = "atproto"))]
			None => bevybail!(
				"`{uri}` names the did's own PDS, reached over xrpc (enable \
				 the `atproto` feature), or name an emulated one with `?pds=`"
			),
		};
		Self::new(
			pds.scoped(uri.scope()?)?,
			uri.name.clone(),
			uri.variant.clone(),
		)
		.xok()
	}

	/// This store beside the other processes sharing its repo's directory
	/// ([`Pds::shared`]), one reader still with every other view of it.
	///
	/// ## Errors
	/// Errors as [`Pds::shared`] does.
	pub async fn shared(mut self) -> Result<Self> {
		self.pds = self.pds.shared().await?;
		self.xok()
	}

	/// The repo this reads.
	pub fn pds(&self) -> &Pds { &self.pds }

	/// The package.
	pub fn name(&self) -> &PackageName { &self.name }

	/// Its variant, a branch or a release.
	pub fn variant(&self) -> &PackageVariant { &self.variant }

	/// The collection the record holding the files is in: a branch's working
	/// files, or a release.
	fn collection(&self) -> Nsid {
		match self.variant.is_release() {
			true => ReleaseRecord::COLLECTION,
			false => BranchRecord::COLLECTION,
		}
	}

	/// The record holding the files.
	pub fn record_uri(&self) -> AtUri {
		self.pds
			.uri(&self.collection(), &self.variant.rkey(&self.name))
	}

	/// Read the record again, so a change since it was first read is seen.
	pub async fn refresh(&self) -> Result {
		let (_, root) = self.read_root().await?;
		self.hold_root(root);
		Ok(())
	}

	/// The root as read, reading the record on first use.
	async fn root(&self) -> Result<Option<Cid>> {
		if let Some(root) = self.held_root() {
			return root.xok();
		}
		let _reading = self.reading.lock("root").await;
		if let Some(root) = self.held_root() {
			return root.xok();
		}
		let (_, root) = self.read_root().await?;
		self.hold_root(root.clone());
		root.xok()
	}

	fn held_root(&self) -> Option<Option<Cid>> {
		self.root.read().unwrap().clone()
	}

	/// The record as it stands and the root it names.
	async fn read_root(&self) -> Result<(RecordEntry, Option<Cid>)> {
		let rkey = self.variant.rkey(&self.name);
		let entry = self
			.pds
			.get_record(&self.collection(), &rkey)
			.await?
			.ok_or_else(|| {
				bevyhow!(
					"{} holds no `{}` at `{rkey}`: compile it, or release it",
					self.pds.describe(),
					self.collection()
				)
			})?;
		let root = EntityBodyRecord::try_from(entry.value.clone())?
			.try_get::<RootFolder>()?
			.map(|root| root.0);
		(entry, root).xok()
	}

	/// `path` within the package, this view's folder joined.
	fn resolve(&self, path: &FwdPath) -> FwdPath { self.subfolder.join(path) }

	/// What `read` answers of the tree held, asked again of the one the
	/// record names now where an edit has since retired a folder it reads.
	async fn read<T, Fut>(
		&self,
		read: impl Fn(FolderStore, Option<Cid>) -> Fut,
	) -> Result<T>
	where
		Fut: Future<Output = Result<T>>,
	{
		let answer = read(self.folders.clone(), self.root().await?).await;
		match answer {
			Err(err) if err.downcast_ref::<FolderMissing>().is_some() => {
				self.refresh().await?;
				read(self.folders.clone(), self.root().await?).await
			}
			answer => answer,
		}
	}

	/// The reference `path` names, `None` where the package holds none.
	async fn blob_ref(&self, path: &FwdPath) -> Result<Option<BlobRef>> {
		let path = self.resolve(path);
		self.read(|folders, root| {
			let path = path.clone();
			async move { folders.file(root.as_ref(), &path).await }
		})
		.await?
		.map(|file| file.blob)
		.xok()
	}

	/// The bytes of `blob`, a file of the package, from the cache or as its PDS
	/// sends them.
	async fn open(&self, blob: &BlobRef) -> Result<BlobContent> {
		match &self.cache {
			Some(cache) => cache.open(&self.pds, blob).await,
			None => self.pds.open_blob(&blob.cid).await?.ok_or_else(|| {
				BlobMissing {
					repo: self.pds.describe(),
					cid: blob.cid.clone(),
				}
				.into()
			}),
		}
	}

	/// Every file beneath the folder at `path` of the package, by its path
	/// within it.
	async fn files_beneath(&self, path: &FwdPath) -> Result<Vec<FwdPath>> {
		self.read(|folders, root| {
			let path = path.clone();
			async move { folders.files(root.as_ref(), &path).await }
		})
		.await?
		.0
		.into_keys()
		.collect::<Vec<_>>()
		.xok()
	}

	/// The error a path the package holds no file at reads as: a 404, as
	/// every backend answers one.
	fn not_found(&self, path: &FwdPath) -> BevyError {
		HttpError::new(
			StatusCode::NOT_FOUND,
			format!("`{}` holds no file `{path}`", self.record_uri()),
		)
		.into()
	}

	/// How many times a write whose branch another moved edits the tree it
	/// left: each time, another writer landed.
	const MAX_ATTEMPTS: usize = 16;

	/// Make each path of the branch hold the blob beside it, or none, in one
	/// swap of its root, refusing a release.
	///
	/// ## Errors
	/// A [`BlobConflict`] where another writer changed one of the paths since
	/// this began.
	async fn edit_files(
		&self,
		edits: Vec<(FwdPath, Option<BlobRef>)>,
	) -> Result {
		if self.variant.is_release() {
			bevybail!(
				"`{}` is a release, which is never written: write the \
				 package's branch",
				self.record_uri()
			);
		}
		// what each path held as this began, what another's change is told by
		let mut began = None;
		for attempt in 1.. {
			let (entry, root) = self.read_root().await?;
			let edit =
				match self.edit_tree(root.as_ref(), &edits, &mut began).await {
					// another writer retired a folder of the root just read
					Err(err)
						if err.downcast_ref::<FolderMissing>().is_some()
							&& attempt < Self::MAX_ATTEMPTS =>
					{
						continue;
					}
					edit => edit?,
				};
			if edit.root == root {
				self.hold_root(root);
				return OK;
			}
			let swapped = self
				.folders
				.swap::<BranchRecord>(
					EntityBodyRecord::try_from(entry.value)?,
					&edit,
					Precondition::Matches(entry.cid),
				)
				.await;
			match swapped {
				Ok(_) => {
					self.hold_root(edit.root);
					return OK;
				}
				Err(err)
					if RecordConflict::of(&err).is_some()
						&& attempt < Self::MAX_ATTEMPTS => {}
				Err(err) => return Err(err),
			}
		}
		unreachable!("the last attempt answers")
	}

	/// The tree at `root` with `edits` made, where each path holds what it
	/// `began` with, landed there by the first call.
	async fn edit_tree(
		&self,
		root: Option<&Cid>,
		edits: &[(FwdPath, Option<BlobRef>)],
		began: &mut Option<Vec<Option<BlobRef>>>,
	) -> Result<FolderEdit> {
		let mut found = Vec::with_capacity(edits.len());
		for (path, _) in edits {
			found.push(
				self.folders.file(root, path).await?.map(|file| file.blob),
			);
		}
		let began = began.get_or_insert_with(|| found.clone());
		for (((path, _), began), found) in
			edits.iter().zip(began.iter()).zip(&found)
		{
			if began != found {
				return Err(BlobConflict::error(path));
			}
		}
		self.folders
			.edit(
				root,
				edits.iter().map(|(path, blob)| {
					(path.clone(), blob.clone().map(PackageFile::new))
				}),
			)
			.await
	}

	/// Upload `body`, the blob a file at `path` references.
	async fn upload(&self, path: &FwdPath, body: Bytes) -> Result<BlobRef> {
		let media_type = path.media_type().unwrap_or(MediaType::Bytes);
		self.pds.upload_file(path, body, media_type).await
	}
}

impl StoreBackend for PdsStore {
	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String { self.record_uri().to_string() }

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move {
			this.pds
				.get_record(&this.collection(), &this.variant.rkey(&this.name))
				.await?
				.is_some()
				.xok()
		})
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let refusal = bevyhow!(
			"`{}` is created by compiling the package, never by its store",
			self.record_uri()
		);
		Box::pin(async move { Err(refusal) })
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let refusal = bevyhow!(
			"`{}` is removed with its package, never by its store",
			self.record_uri()
		);
		Box::pin(async move { Err(refusal) })
	}
}

impl BlobProvider for PdsStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subfolder: self.subfolder.join(&path),
			..self.clone()
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subfolder: default(),
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr {
		format!("{}:{}", Self::ID, self.record_uri()).into()
	}

	fn subfolder(&self) -> FwdPath { self.subfolder.clone() }

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let path = self.resolve(path);
		Box::pin(async move {
			let blob = this.upload(&path, body).await?;
			this.edit_files(vec![(path, Some(blob))]).await
		})
	}

	/// Every blob uploaded, then one swap of the branch naming them all.
	fn insert_many(
		&self,
		entries: Vec<(FwdPath, Bytes)>,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let edits = async_ext::try_join_all_bounded(
				16,
				entries.into_iter().map(|(path, body)| {
					let path = this.resolve(&path);
					let this = &this;
					async move {
						let blob = this.upload(&path, body).await?;
						(path, Some(blob)).xok::<BevyError>()
					}
				}),
			)
			.await?;
			this.edit_files(edits).await
		})
	}

	/// One swap of the branch naming none of the folder's files.
	fn remove_folder(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let path = self.resolve(path);
		Box::pin(async move {
			let edits = this
				.files_beneath(&path)
				.await?
				.iter()
				.map(|file| (path.join(file), None))
				.collect();
			this.edit_files(edits).await
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let this = self.clone();
		Box::pin(async move { this.files_beneath(&this.subfolder).await })
	}

	/// The one folder read, and its ancestors.
	fn list_folder(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<BlobFolder>> {
		let this = self.clone();
		let path = self.resolve(path);
		Box::pin(async move {
			this.read(|folders, root| {
				let path = path.clone();
				async move { folders.list_folder(root.as_ref(), &path).await }
			})
			.await
		})
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			let blob = this
				.blob_ref(&path)
				.await?
				.ok_or_else(|| this.not_found(&path))?;
			match &this.cache {
				Some(cache) => cache
					.get(&this.pds, &blob.cid)
					.await
					.map(|cached| cached.bytes),
				None => this.pds.get_blob(&blob.cid).await.and_then(|bytes| {
					bytes.ok_or_else(|| {
						BlobMissing {
							repo: this.pds.describe(),
							cid: blob.cid.clone(),
						}
						.into()
					})
				}),
			}
			.map_err(|err| bevyhow!("`{path}`: {err}"))
		})
	}

	/// The file read once to name its blob and once more to upload it, then
	/// the branch record's reference.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let path = self.resolve(path);
		Box::pin(async move {
			let declared = path.media_type().unwrap_or(MediaType::Bytes);
			let blob = source.hash().await?.blob_ref(declared);
			this.pds
				.check_blob_limit(&[(path.as_str().into(), blob.clone())])
				.await?;
			let blob = this.pds.upload_blob_from(source, &blob).await?;
			this.edit_files(vec![(path, Some(blob))]).await
		})
	}

	/// Read from the cache, the whole blob kept there first. Without one a
	/// blob in a store is read there, and one arriving from a server is read
	/// up to the range's end, its bytes unchecked, a part of a blob hashing
	/// to nothing.
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			let blob = this
				.blob_ref(&path)
				.await?
				.ok_or_else(|| this.not_found(&path))?;
			let content = this.open(&blob).await;
			async move { content?.into_range(range).await }
				.await
				.map_err(|err: BevyError| bevyhow!("`{path}`: {err}"))
		})
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move { this.blob_ref(&path).await?.is_some().xok() })
	}

	/// Digested as the blob arrives, a record naming no MD5.
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			let Some(blob) = this.blob_ref(&path).await? else {
				return Ok(None);
			};
			let body = this.open(&blob).await?.into_body();
			BlobStat::of_body(body).await?.xsome().xok()
		})
	}

	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			this.blob_ref(&path).await?.map(|blob| blob.size).xok()
		})
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let path = self.resolve(path);
		Box::pin(async move { this.edit_files(vec![(path, None)]).await })
	}

	/// None: a blob is reached through its PDS, never a public url of its
	/// own.
	fn public_url(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		Box::pin(async { Ok(None) })
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bytes::Bytes;

	const BRANCH: PackageVariant = PackageVariant::Branch(BranchName::MAIN);

	fn name() -> PackageName { PackageName::parse("todos").unwrap() }

	/// A package space holding a branch of `files`.
	async fn space(files: &[(&str, &str)]) -> Pds {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let mut listing = Vec::new();
		for (path, text) in files {
			let blob = space
				.upload_blob(text.as_bytes().to_vec(), MediaType::Text)
				.await
				.unwrap();
			listing.push((FwdPath::new(*path).unwrap(), blob));
		}
		branch(&space, FileIndex::from_iter(listing)).await;
		space
	}

	/// Write the branch of `space` holding `files`.
	async fn branch(space: &Pds, files: FileIndex) {
		let root = FolderStore::new(space.clone())
			.write_files(files)
			.await
			.unwrap()
			.unwrap();
		let body = EntityBodyRecord::new(BranchRecord::COLLECTION)
			.with(&Provenance::default())
			.unwrap()
			.with(&Branch::new(name(), BranchName::MAIN))
			.unwrap()
			.with(&root)
			.unwrap();
		space
			.put(&BranchRecord::accept(body).unwrap().rkeyed())
			.await
			.unwrap();
	}

	/// A branch reads, lists, scopes and writes through its record, and its
	/// writes land in the tree the record names.
	#[beet_core::test]
	async fn reads_and_writes_a_branch() {
		let space =
			space(&[("main.bsx", "<a/>"), ("routes/index.md", "# hi")]).await;
		let store =
			BlobStore::new(PdsStore::new(space.clone(), name(), BRANCH));
		store
			.get(&fwd_path!("routes/index.md"))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"# hi".to_vec());
		store
			.with_subfolder(fwd_path!("routes"))
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("index.md")]);
		store
			.list_folder(&fwd_path!(""))
			.await
			.unwrap()
			.xpect_eq(BlobFolder {
				folders: vec!["routes".into()],
				files: vec!["main.bsx".into()],
			});
		store
			.exists(&fwd_path!("missing"))
			.await
			.unwrap()
			.xpect_false();
		store
			.insert(&fwd_path!("notes.txt"), "noted")
			.await
			.unwrap();
		// a fresh store reads the rewritten record
		BlobStore::new(PdsStore::new(space, name(), BRANCH))
			.get(&fwd_path!("notes.txt"))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"noted".to_vec());
	}

	/// The paths a fresh store of `space`'s branch lists.
	async fn listed(space: &Pds) -> Vec<String> {
		BlobStore::new(PdsStore::new(space.clone(), name(), BRANCH))
			.list()
			.await
			.unwrap()
			.into_iter()
			.map(|path| path.to_string())
			.collect()
	}

	/// Two writers holding one version both land where they write different
	/// files, the one whose swap another beat editing the tree it left.
	#[cfg(feature = "std")]
	#[beet_core::test]
	async fn writers_of_different_files_both_land() {
		let space = space(&[("main.bsx", "<a/>")]).await;
		let (gated, gate) = space.gated(BranchRecord::COLLECTION);
		let late = BlobStore::new(PdsStore::new(gated, name(), BRANCH));
		let first =
			BlobStore::new(PdsStore::new(space.clone(), name(), BRANCH));
		let late =
			async { late.insert(&fwd_path!("docs/late.md"), "late").await };
		let first = async {
			gate.arrived().await;
			first.insert(&fwd_path!("docs/first.md"), "first").await?;
			gate.open();
			OK
		};
		let (late, first) =
			beet_core::exports::futures_lite::future::zip(late, first).await;
		late.unwrap();
		first.unwrap();
		listed(&space).await.xpect_eq(vec![
			"docs/first.md".to_string(),
			"docs/late.md".to_string(),
			"main.bsx".to_string(),
		]);
	}

	/// Two writers of one file conflict, and the first's stays.
	#[cfg(feature = "std")]
	#[beet_core::test]
	async fn writers_of_one_file_conflict() {
		let space = space(&[("main.bsx", "<a/>")]).await;
		let (gated, gate) = space.gated(BranchRecord::COLLECTION);
		let late = BlobStore::new(PdsStore::new(gated, name(), BRANCH));
		let first =
			BlobStore::new(PdsStore::new(space.clone(), name(), BRANCH));
		let late =
			async { late.insert(&fwd_path!("main.bsx"), "<late/>").await };
		let first = async {
			gate.arrived().await;
			first.insert(&fwd_path!("main.bsx"), "<first/>").await?;
			gate.open();
			OK
		};
		let (late, first) =
			beet_core::exports::futures_lite::future::zip(late, first).await;
		first.unwrap();
		late.unwrap_err()
			.downcast_ref::<BlobConflict>()
			.xpect_some();
		BlobStore::new(PdsStore::new(space, name(), BRANCH))
			.get(&fwd_path!("main.bsx"))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"<first/>".to_vec());
	}

	/// Several files written together land as one swap of the branch.
	#[cfg(feature = "std")]
	#[beet_core::test]
	async fn files_written_together_are_one_swap() {
		let space = space(&[("main.bsx", "<a/>")]).await;
		let (gated, gate) = space.gated(BranchRecord::COLLECTION);
		gate.open();
		let revision =
			async || space.latest_commit().await.unwrap().unwrap().rev;
		let before = revision().await;
		BlobStore::new(PdsStore::new(gated, name(), BRANCH))
			.insert_many(vec![
				(fwd_path!("a/one.md"), "1".into()),
				(fwd_path!("b/two.md"), "2".into()),
				(fwd_path!("three.md"), "3".into()),
			])
			.await
			.unwrap();
		space
			.list_repo_ops(Some(before))
			.await
			.unwrap()
			.ops
			.into_iter()
			.filter(|op| op.collection == BranchRecord::COLLECTION)
			.count()
			.xpect_eq(1);
		listed(&space).await.len().xpect_eq(4);
	}

	/// A file is written from another store and read by range, with a cache
	/// and without, the cache holding it whole.
	#[beet_core::test]
	async fn takes_a_file_from_a_store_and_reads_ranges() {
		let space = space(&[("main.bsx", "<a/>")]).await;
		let from = BlobStore::temp();
		let path = fwd_path!("film.mp4");
		from.insert(&path, "a long film").await.unwrap();
		let store = PdsStore::new(space, name(), BRANCH);
		let source = BlobSource::open(&from, &path)
			.await
			.unwrap()
			.with_part_size(3);
		BlobStore::new(store.clone())
			.insert_from(&path, source)
			.await
			.unwrap();
		let cache = BlobCache::new(BlobStore::temp());
		for store in [store.clone(), store.with_cache(cache.clone())] {
			let store = BlobStore::new(store);
			for (range, expected) in
				[(2..6, "long"), (7..99, "film"), (11..12, ""), (0..0, "")]
			{
				store
					.get_range(&path, range)
					.await
					.unwrap()
					.xpect_eq(expected);
			}
			store.get(&path).await.unwrap().xpect_eq("a long film");
		}
		cache.store().list().await.unwrap().len().xpect_eq(1);
	}

	/// A cache out of room costs a reader nothing: every file is handed over as
	/// it came, read whole or in part, short or longer than a part, and a short
	/// one is still fetched once.
	///
	/// REGRESSION: a file was kept before it was handed over, so where a
	/// browser had no room left a page went without one it had been sent.
	#[cfg(feature = "std")]
	#[beet_core::test]
	async fn reads_past_a_full_cache() {
		let root = BlobStore::temp();
		let did = Did::parse(EmulatorPds::TEST_DID).unwrap();
		let writer = Pds::new(EmulatorPds::new(did.clone(), root.clone()))
			.package_space("todos")
			.unwrap();
		writer.create_space().await.unwrap();
		let short = Bytes::from_static(b"const draw = () => 1");
		let long = Bytes::from(vec![7; BlobSource::PART_SIZE as usize + 9]);
		let files = [
			(fwd_path!("draw.js"), short.clone()),
			(fwd_path!("film.mp4"), long.clone()),
		];
		let mut listing = Vec::new();
		for (path, bytes) in &files {
			let blob = writer
				.upload_blob(bytes.to_vec(), MediaType::Bytes)
				.await
				.unwrap();
			listing.push((path.clone(), blob));
		}
		branch(&writer, FileIndex::from_iter(listing)).await;
		let counting = CountingBlobStore::new(root);
		let space =
			Pds::new(EmulatorPds::new(did, BlobStore::new(counting.clone())))
				.package_space("todos")
				.unwrap();
		let full = CountingBlobStore::new(InMemoryBlobStore::new())
			.with_refused_writes();
		let store = BlobStore::new(
			PdsStore::new(space, name(), BRANCH)
				.with_cache(BlobCache::new(BlobStore::new(full))),
		);
		for (path, bytes) in &files {
			let end = bytes.len() as u64;
			store
				.get_range(path, end - 9..end)
				.await
				.unwrap()
				.xpect_eq(bytes.slice(bytes.len() - 9..));
			(store.get(path).await.unwrap() == bytes).xpect_true();
			store.stat(path).await.unwrap().unwrap().size.xpect_eq(end);
		}
		counting
			.repeated_reads()
			.into_iter()
			.filter(|(path, _)| {
				path.as_str().contains(Cid::raw(&short).as_str())
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![]);
	}

	/// Readers of one store asking together, ie the pictures of a page each
	/// reading its script, ask the PDS for each thing once: the record, each
	/// folder above the files and each blob, whichever they wait on.
	#[cfg(feature = "std")]
	#[beet_core::test]
	async fn readers_at_once_share_each_fetch() {
		let root = BlobStore::temp();
		let did = Did::parse(EmulatorPds::TEST_DID).unwrap();
		let writer = Pds::new(EmulatorPds::new(did.clone(), root.clone()))
			.package_space("todos")
			.unwrap();
		writer.create_space().await.unwrap();
		let mut files = Vec::new();
		for path in ["scripts/art/one.js", "scripts/art/two.js"] {
			let blob = writer
				.upload_blob(path.as_bytes().to_vec(), MediaType::Text)
				.await
				.unwrap();
			files.push((FwdPath::new(path).unwrap(), blob));
		}
		branch(&writer, FileIndex::from_iter(files)).await;
		// held from each call in turn, so every reader reaches it before the
		// first is answered
		for calls in 0.. {
			let counting = CountingBlobStore::new(root.clone());
			let space = Pds::new(EmulatorPds::new(
				did.clone(),
				BlobStore::new(counting.clone()),
			))
			.package_space("todos")
			.unwrap();
			let store = BlobStore::new(
				PdsStore::new(space, name(), BRANCH)
					.with_cache(BlobCache::new(BlobStore::temp())),
			);
			let paths = ["scripts/art/one.js", "scripts/art/two.js"];
			let mut readers = Box::pin(async_ext::try_join_all(
				paths.iter().cycle().take(12).map(|path| {
					let store = store.clone();
					async move {
						let bytes = store.get(&FwdPath::new(*path)?).await?;
						(bytes == path.as_bytes()).xok::<BevyError>()
					}
				}),
			));
			let held = counting.hold_from(calls);
			let answered = futures_lite::future::poll_once(&mut readers).await;
			drop(held);
			let was_over = answered.is_some();
			match answered {
				Some(answered) => answered,
				None => readers.await,
			}
			.unwrap()
			.iter()
			.all(|right| *right)
			.xpect_true();
			counting.repeated_reads().xpect_eq(vec![]);
			if was_over {
				break;
			}
		}
	}

	/// Bytes altered under their cid are refused naming the path and both
	/// cids.
	#[beet_core::test]
	async fn refuses_an_altered_blob() {
		let root = BlobStore::temp();
		let pds = Pds::new(EmulatorPds::new(
			Did::parse(EmulatorPds::TEST_DID).unwrap(),
			root.clone(),
		));
		let space = pds.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let blob = space
			.upload_blob(b"<a/>".to_vec(), MediaType::Bsx)
			.await
			.unwrap();
		branch(
			&space,
			FileIndex::from_iter([(fwd_path!("main.bsx"), blob.clone())]),
		)
		.await;
		// the one blob under the root, rewritten in place
		let path = root
			.list()
			.await
			.unwrap()
			.into_iter()
			.find(|path| path.as_str().contains(blob.cid.as_str()))
			.unwrap();
		root.insert(&path, "<b/>").await.unwrap();
		BlobStore::new(PdsStore::new(space, name(), BRANCH))
			.get(&fwd_path!("main.bsx"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`main.bsx`")
			.xpect_contains(blob.cid.as_str())
			.xpect_contains("hashing to");
	}

	/// A package uri selects the store, an emulated PDS in another store.
	#[beet_core::test]
	async fn selected_by_a_package_uri() {
		let uri = StoreUri::parse(
			"at:space/did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/org.beet.space.package/todos?pds=memory://pds-store-uri",
		)
		.unwrap();
		let store =
			BlobStoreProvider::from_uri(&uri).unwrap().into_blob_store();
		store.id().xpect_eq(PdsStore::ID);
		store
			.describe()
			.xpect_contains("org.beet.branch/todos:main");
		// a public repo's branch is refused as the uri parses
		StoreUri::parse("at://did:plc:aaaaaaaaaaaaaaaaaaaaaaaa/todos#dev")
			.unwrap_err()
			.to_string()
			.xpect_contains("holds releases alone");
	}
}
