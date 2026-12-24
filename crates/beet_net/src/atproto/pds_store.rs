//! [`PdsStore`]: a package on a PDS as a store, its paths answered from a
//! record's [`Files`] and its bytes fetched by cid.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::RwLock;
use bytes::Bytes;
use core::ops::Range;

/// A package on a PDS as a [`BlobStore`], over a scoped [`Pds`] and nothing
/// else: the package store of a runtime booted from records alone.
///
/// The path-keyed half walks a record's [`Files`]: in the package's space a
/// branch's working files ([`BranchRecord`]), in the public repo a published
/// version's ([`ReleaseRecord`]), and a release frozen in the space reads the
/// same way. The content-keyed half is the protocol's own: a path's bytes are
/// the blob its [`BlobRef`] names, fetched through [`Pds::get_blob`] and so
/// hashed against that cid before they are answered, a mismatch an error
/// naming the path and both cids.
///
/// The record is read once, on first use, and held: a runtime runs one
/// version of its package, and [`refresh`](Self::refresh) reads it again. A
/// branch is written by uploading the blob and rewriting the branch record's
/// [`Files`] under a precondition on the cid it was read at, so two writers
/// conflict rather than overwrite; a release is never written. Which
/// credential reaches the space is the [`Pds`]'s business, so over an
/// anonymous [`XrpcPds`](crate::prelude::XrpcPds) a write is refused by the
/// PDS itself.
///
/// The table half ([`TableProvider`]) is the repo's collections: a table is a
/// collection, named by its NSID, a key an rkey, so a declaration keeping rows
/// on a PDS keeps records. The converge and the blob upload stay inherent on
/// the [`Pds`], as SQL is on the sqlite store.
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
/// let mut files = Files::default();
/// files.0.insert(fwd_path!("hello.txt"), blob);
/// let release = EntityBodyRecord::new(ReleaseRecord::COLLECTION)
/// 	.with(&Provenance::default())?
/// 	.with(&Package::new(name.clone(), Version::parse("1.0.0")?))?
/// 	.with(&SourceBranch(StrongRef::new(
/// 		pds.uri(&BranchRecord::COLLECTION, &PackageVariant::Branch(BranchName::MAIN).rkey(&name)),
/// 		Cid::new(Cid::DAG_CBOR, b"branch"),
/// 	)))?
/// 	.with(&files)?;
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
	/// The record's files once read, shared by every view of one store.
	files: Arc<RwLock<Option<Files>>>,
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
	/// A file is taken whole up to 100 MiB, as much as this end holds: a PDS
	/// states a limit of its own, usually lower, and refuses over it.
	const FILES: WholeFiles = WholeFiles::up_to(100 * 1024 * 1024);

	/// The package `name` at its `variant` in the repo `pds` is scoped to.
	pub fn new(pds: Pds, name: PackageName, variant: PackageVariant) -> Self {
		Self {
			pds,
			name,
			variant,
			subfolder: default(),
			files: default(),
			cache: None,
		}
	}

	/// Keep every blob read in `cache`, so a path read twice, or a blob
	/// another package holds too, is fetched once.
	pub fn with_cache(mut self, cache: BlobCache) -> Self {
		self.cache = Some(cache);
		self
	}

	/// The store a package uri names: its PDS (the did's own over xrpc, or
	/// one emulated in the store `?pds=` names), scoped to the repo it names.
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
		*self.files.write().unwrap() = Some(self.read_files().await?);
		Ok(())
	}

	/// The record's files as read, reading them on first use.
	async fn files(&self) -> Result<Files> {
		if let Some(files) = self.files.read().unwrap().clone() {
			return files.xok();
		}
		let files = self.read_files().await?;
		*self.files.write().unwrap() = Some(files.clone());
		files.xok()
	}

	async fn read_files(&self) -> Result<Files> {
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
		EntityBodyRecord::try_from(Value::from(entry.value))?
			.try_get::<Files>()?
			.unwrap_or_default()
			.xok()
	}

	/// `path` within the package, this view's folder joined.
	fn resolve(&self, path: &FwdPath) -> FwdPath { self.subfolder.join(path) }

	/// The reference `path` names, `None` where the package holds none.
	async fn blob_ref(&self, path: &FwdPath) -> Result<Option<BlobRef>> {
		self.files()
			.await?
			.0
			.get(&self.resolve(path))
			.cloned()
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

	/// Rewrite the branch record's files through `edit`, refusing a release
	/// and conflicting with a writer that moved it since it was read.
	async fn edit_files(&self, edit: impl FnOnce(&mut Files)) -> Result {
		if self.variant.is_release() {
			bevybail!(
				"`{}` is a release, which is never written: write the \
				 package's branch",
				self.record_uri()
			);
		}
		let rkey = self.variant.rkey(&self.name);
		let entry =
			self.pds.get::<BranchRecord>(&rkey).await?.ok_or_else(|| {
				bevyhow!("{} holds no branch `{rkey}`", self.pds.describe())
			})?;
		let mut body = entry.value.into_body();
		let mut files = body.try_get::<Files>()?.unwrap_or_default();
		edit(&mut files);
		body.insert(&files)?;
		self.pds
			.put_if(
				&BranchRecord::accept(body)?.rkeyed(),
				Precondition::Matches(entry.cid),
			)
			.await?;
		*self.files.write().unwrap() = Some(files);
		Ok(())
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
			let media_type = path.media_type().unwrap_or(MediaType::Bytes);
			let blob = this.pds.upload_blob(body, media_type).await?;
			this.edit_files(|files| {
				files.0.insert(path, blob);
			})
			.await
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let this = self.clone();
		Box::pin(async move {
			this.files()
				.await?
				.0
				.into_keys()
				.filter_map(|path| match this.subfolder.is_empty() {
					true => Some(path),
					false => path
						.strip_prefix(&this.subfolder)
						.filter(|path| !path.is_empty()),
				})
				.collect::<Vec<_>>()
				.xok()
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
						bevyhow!(
							"{} holds no blob {}",
							this.pds.describe(),
							blob.cid
						)
					})
				}),
			}
			.map_err(|err| bevyhow!("`{path}`: {err}"))
		})
	}

	/// One `uploadBlob` of the whole file, then the branch record's reference.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		Self::FILES.insert_from(self, path, source)
	}

	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		Self::FILES.get_range(self, path, range)
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move { this.blob_ref(&path).await?.is_some().xok() })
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
		Box::pin(async move {
			this.edit_files(|files| {
				files.0.remove(&path);
			})
			.await
		})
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

#[cfg(feature = "json")]
mod tables {
	use super::*;

	impl PdsStore {
		/// The collection `table` names, refused where it is no NSID.
		fn table_collection(table: &TableSpec) -> Result<Nsid> {
			table.collection().ok_or_else(|| {
				bevyhow!(
					"a PDS keeps records, so a table on one is a collection \
					 named by its NSID, not `{}`",
					table.name
				)
			})
		}

		/// The row a record reads as.
		fn row_of(entry: RecordEntry) -> Result<StoredRow> {
			StoredRow::from_parts(
				TableKey::from(entry.uri.rkey().as_str()),
				entry.cid,
				Row::from_value(Value::from(entry.value))?,
			)
			.xok()
		}
	}

	impl TableProvider for PdsStore {
		fn box_clone_table(&self) -> Box<dyn TableProvider> {
			Box::new(self.clone())
		}

		/// Refused: another repo of the same account is another scope of
		/// its [`Pds`], never a partition of this one.
		fn partition(
			&self,
			id: &PartitionId,
		) -> Result<Box<dyn TableProvider>> {
			bevybail!(
				"`{}` has no partition `{id}`: a repo of the same account is \
				 another scope of its `Pds` (`Pds::scoped`)",
				self.describe()
			)
		}

		/// A batch alone, the repo's `applyWrites`.
		fn supports(&self, capability: Capability) -> bool {
			capability == Capability::AtomicApply
		}

		/// Every precondition checked, then the batch applied as one
		/// `applyWrites`, which takes no precondition of its own per record:
		/// correct for one writer, racing a second.
		fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
			let pds = self.pds.clone();
			Box::pin(async move {
				let mut batch = Vec::with_capacity(writes.len());
				for write in writes {
					let collection = Self::table_collection(write.table())?;
					let rkey = Rkey::parse(write.key().as_str())?;
					let found = pds
						.get_record(&collection, &rkey)
						.await?
						.map(|entry| entry.cid);
					let (precondition, table) = match &write {
						TableWrite::Put {
							precondition,
							table,
							..
						}
						| TableWrite::Remove {
							precondition,
							table,
							..
						} => (precondition, table),
					};
					TableError::check(
						precondition,
						&table.name,
						write.key(),
						found.as_ref(),
					)?;
					match (write, found) {
						(TableWrite::Put { row, .. }, found) => {
							let record = Rkeyed::new(
								rkey,
								AtprotoValue::try_from(
									row.into_row().into_value(),
								)?,
							);
							batch.push(match found {
								Some(_) => {
									RecordWrite::Update { collection, record }
								}
								None => {
									RecordWrite::Create { collection, record }
								}
							});
						}
						(TableWrite::Remove { .. }, Some(_)) => {
							batch
								.push(RecordWrite::Delete { collection, rkey });
						}
						// already gone
						(TableWrite::Remove { .. }, None) => {}
					}
				}
				if !batch.is_empty() {
					pds.apply_writes(batch).await?;
				}
				Ok(())
			})
		}

		fn get_row(
			&self,
			table: &TableSpec,
			key: &TableKey,
		) -> SendBoxedFuture<Result<Option<StoredRow>>> {
			let pds = self.pds.clone();
			let table = table.clone();
			let key = key.clone();
			Box::pin(async move {
				let collection = Self::table_collection(&table)?;
				pds.get_record(&collection, &Rkey::parse(key.as_str())?)
					.await?
					.map(Self::row_of)
					.transpose()
			})
		}

		fn put_row(
			&self,
			table: &TableSpec,
			row: StoredRow,
			precondition: Precondition,
		) -> SendBoxedFuture<Result> {
			let pds = self.pds.clone();
			let table = table.clone();
			Box::pin(async move {
				let collection = Self::table_collection(&table)?;
				let rkey = Rkey::parse(row.key().as_str())?;
				let value =
					AtprotoValue::try_from(row.into_row().into_value())?;
				pds.put_record_if(
					&collection,
					Rkeyed::new(rkey, value),
					precondition,
				)
				.await?;
				Ok(())
			})
		}

		fn remove_row(
			&self,
			table: &TableSpec,
			key: &TableKey,
			precondition: Precondition,
		) -> SendBoxedFuture<Result> {
			let pds = self.pds.clone();
			let table = table.clone();
			let key = key.clone();
			Box::pin(async move {
				let collection = Self::table_collection(&table)?;
				let rkey = Rkey::parse(key.as_str())?;
				// checked then deleted, since a delete takes no precondition
				// here: correct for one writer, racing a second
				let found = pds
					.get_record(&collection, &rkey)
					.await?
					.map(|entry| entry.cid);
				TableError::check(
					&precondition,
					&table.name,
					&key,
					found.as_ref(),
				)?;
				pds.delete_record(&collection, &rkey).await
			})
		}

		/// Refused: a repo's tables are its collections, which the [`Pds`]
		/// seam lists none of.
		fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
			let refusal = bevyhow!(
				"{} cannot list its collections: name the tables, ie \
				 `TableCopy::with_tables`",
				self.describe()
			);
			Box::pin(async move { Err(refusal) })
		}

		fn scan_rows(
			&self,
			table: &TableSpec,
			scan: Scan,
		) -> SendBoxedFuture<Result<ScanPage>> {
			let pds = self.pds.clone();
			let table = table.clone();
			Box::pin(async move {
				let collection = Self::table_collection(&table)?;
				let scan = scan.after_key_cursor();
				// a listing is in rkey order, its bounds applied here
				let mut rows = pds
					.list_records(&collection)
					.await?
					.into_iter()
					.map(Self::row_of)
					.collect::<Result<Vec<_>>>()?
					.into_iter()
					.filter(|row| scan.contains(row.key()))
					.collect::<Vec<_>>();
				if scan.reverse {
					rows.reverse();
				}
				let more = scan.limit.is_some_and(|limit| rows.len() > limit);
				if let Some(limit) = scan.limit {
					rows.truncate(limit);
				}
				ScanPage {
					cursor: match more {
						true => rows
							.last()
							.map(|row| ScanCursor::new(row.key().as_str())),
						false => None,
					},
					rows,
				}
				.xok()
			})
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const BRANCH: PackageVariant = PackageVariant::Branch(BranchName::MAIN);

	fn name() -> PackageName { PackageName::parse("todos").unwrap() }

	/// A package space holding a branch of `files`.
	async fn space(files: &[(&str, &str)]) -> Pds {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let mut listing = Files::default();
		for (path, text) in files {
			let blob = space
				.upload_blob(text.as_bytes().to_vec(), MediaType::Text)
				.await
				.unwrap();
			listing.0.insert(FwdPath::new(*path).unwrap(), blob);
		}
		let body = EntityBodyRecord::new(BranchRecord::COLLECTION)
			.with(&Provenance::default())
			.unwrap()
			.with(&Branch::new(name(), BranchName::MAIN))
			.unwrap()
			.with(&listing)
			.unwrap();
		space
			.put(&BranchRecord::accept(body).unwrap().rkeyed())
			.await
			.unwrap();
		space
	}

	/// A branch reads, lists, scopes and writes through its record, and its
	/// writes land in the branch record's files.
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
		let mut files = Files::default();
		files.0.insert(fwd_path!("main.bsx"), blob.clone());
		let body = EntityBodyRecord::new(BranchRecord::COLLECTION)
			.with(&Provenance::default())
			.unwrap()
			.with(&Branch::new(name(), BranchName::MAIN))
			.unwrap()
			.with(&files)
			.unwrap();
		space
			.put(&BranchRecord::accept(body).unwrap().rkeyed())
			.await
			.unwrap();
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

	/// Rows are records: a table is a collection, written under a
	/// precondition and scanned in rkey order.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn rows_are_records() {
		let store = PdsStore::new(Pds::temp(), name(), BRANCH);
		let table = TableSpec::new("com.example.note");
		for key in ["b", "a", "c"] {
			let row = Row::from_value(
				value!({"$type": "com.example.note", "text": key}),
			)
			.unwrap();
			store
				.put_row(
					&table,
					StoredRow::new(key, row).unwrap(),
					Precondition::Absent,
				)
				.await
				.unwrap();
		}
		let page = store
			.scan_rows(&table, Scan::default().limit(2))
			.await
			.unwrap();
		page.rows
			.iter()
			.map(|row| row.key().as_str().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["a".to_string(), "b".to_string()]);
		page.cursor.xpect_some();
		let found = store
			.get_row(&table, &TableKey::from("a"))
			.await
			.unwrap()
			.unwrap();
		store
			.remove_row(&table, &TableKey::from("a"), Precondition::Absent)
			.await
			.unwrap_err();
		store
			.remove_row(
				&table,
				&TableKey::from("a"),
				Precondition::Matches(found.cid().clone()),
			)
			.await
			.unwrap();
		store
			.get_row(&TableSpec::new("not-an-nsid"), &TableKey::from("a"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("named by its NSID");
	}
}
