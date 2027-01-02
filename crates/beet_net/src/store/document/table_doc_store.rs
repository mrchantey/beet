//! [`TableDocStore`]: documents as the rows of any table store.
use crate::prelude::*;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bytes::Bytes;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;

/// Documents in one table of a [`TableStore`], `org.beet.document`, a row a
/// document keyed by its path: in process memory, SQLite, a Durable Object,
/// DynamoDB or a PDS's records alike.
///
/// - A document too large for its row spills its largest components to
///   [`DocBlobs`] ([`DocumentRecord::spill`]), each kept before the row that
///   names it is written, so a write cut short leaves the last version
///   readable. What an index reads never spills, and with nowhere to spill
///   to ([`DocBlobs::None`]) a document is whole in its row.
/// - A blob no document of its partition has named for a week is removed by
///   a [`sweep`](Self::sweep), beside any number of writers ([`RowBlobs`]).
/// - Under [`DocPartition::Child`] each folder directly beneath is a
///   partition of its own, isolated and written in batches of its own. The
///   listing above them holds each one's index document, a copy brought up
///   to date after it is written, so a list of threads opens none. One a
///   crash left behind is made as the folder next opens, and one that failed
///   before the listing is next read ([`settle`](Self::settle)).
#[derive(Debug, Clone)]
pub struct TableDocStore {
	tables: TableStore,
	blobs: DocBlobs,
	partition: DocPartition,
	indexes: Vec<TableIndex>,
	/// The partitions this knows [`PARTITIONS`](Self::PARTITIONS) lists.
	listed: Arc<Mutex<HashSet<PartitionId>>>,
	/// Whether a copy this was to make failed, so the listing is behind.
	is_behind: Arc<AtomicBool>,
}

/// How a folder's documents are divided among its store's partitions.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Default)]
pub enum DocPartition {
	/// All in one.
	#[default]
	Whole,
	/// Each folder directly beneath in its own, ie one a thread.
	Child,
}

/// A copy of a partition's index document that is owed to the listing above:
/// noted before the document is written and forgotten once it is copied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct OwedCopy {
	/// The write it is owed for, one of its own each so no writer forgets
	/// another's.
	write: Tid,
	/// The folder the partition is.
	folder: SmolStr,
	/// The index document, by its path there.
	path: FwdPath,
}

impl TableStoreRow for OwedCopy {
	fn table_name() -> SmolStr { "document_copies_owed".into() }
	fn key(&self) -> TableKey { self.write.to_string().into() }
}

/// Which partition holds a document, and its path there.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TablePlace {
	/// The folder the partition is, `None` for the store's own.
	folder: Option<PathSegment>,
	path: FwdPath,
}

impl TableDocStore {
	/// The table listing every partition written under
	/// [`DocPartition::Child`], a row each by its name, for what reads them
	/// all, ie a backup.
	pub const PARTITIONS: &'static str = "document_partitions";
	/// The name of a partition's index document, its extension left off.
	const INDEX: &'static str = "index";
	/// How long a write may yet be landing whose copy is owed.
	const LANDING: Duration = Duration::from_secs(60);
	/// How many partitions are read or written at once.
	#[cfg(feature = "sqlite")]
	const IN_FLIGHT: usize = 8;

	/// Documents in `tables`, what they spill in `blobs`.
	pub fn new(tables: TableStore, blobs: DocBlobs) -> Self {
		Self {
			tables,
			blobs,
			partition: default(),
			indexes: default(),
			listed: default(),
			is_behind: default(),
		}
	}

	/// Documents in process memory, gone with the last handle.
	pub fn temp() -> Self {
		Self::new(
			TableStore::new(InMemoryTableStore::new()),
			DocBlobs::Store(BlobStore::temp()),
		)
	}

	/// Documents as the records of the repo `pds` is scoped to.
	pub fn of_pds(pds: Pds) -> Self {
		Self::new(
			TableStore::new(PdsTableStore::new(pds.clone())),
			DocBlobs::Pds(pds),
		)
	}

	/// The blobs documents name kept in `blobs`.
	pub fn with_blobs(mut self, blobs: DocBlobs) -> Self {
		self.blobs = blobs;
		self
	}

	/// Divided as `partition` says.
	pub fn with_partition(mut self, partition: DocPartition) -> Self {
		self.partition = partition;
		self
	}

	/// Keeping these indexes over the documents' components
	/// ([`TableIndex::over`]).
	pub fn with_indexes(
		mut self,
		indexes: impl IntoIterator<Item = TableIndex>,
	) -> Self {
		self.indexes.extend(indexes);
		self
	}

	/// The table store beneath.
	pub fn tables(&self) -> &TableStore { &self.tables }

	/// Where the blobs documents name are kept.
	pub fn blobs(&self) -> &DocBlobs { &self.blobs }

	/// The table every document is a row of, with the indexes it keeps.
	pub fn spec(&self) -> TableSpec {
		TableSpec::new(DocumentRecord::COLLECTION.as_str())
			.with_indexes(self.indexes.clone())
	}

	/// Whether an index reads the component `def`.
	fn is_indexed(&self, def: &DefId) -> bool {
		let component = FieldSegment::key(def.as_str());
		self.indexes
			.iter()
			.flat_map(|index| &index.fields)
			.any(|field| field.first() == Some(&component))
	}

	/// Where the document at `path` is, or for a folder the documents
	/// beneath it.
	fn place(&self, path: &FwdPath, is_folder: bool) -> Result<TablePlace> {
		let whole = || TablePlace {
			folder: None,
			path: path.clone(),
		};
		if self.partition == DocPartition::Whole {
			return whole().xok();
		}
		let (name, within) = match path.as_str().split_once('/') {
			Some((name, within)) => (name, FwdPath::new(within)?),
			None if is_folder && !path.is_empty() => {
				(path.as_str(), FwdPath::default())
			}
			None => return whole().xok(),
		};
		TablePlace {
			folder: PathSegment::parse(name)?.xsome(),
			path: within,
		}
		.xok()
	}

	/// The partition holding the folder `folder`, the store's own for none.
	fn partition(&self, folder: Option<&PathSegment>) -> Result<TableStore> {
		self.partition_of(Self::partition_id(folder)?.as_ref())
	}

	fn partition_of(&self, id: Option<&PartitionId>) -> Result<TableStore> {
		match id {
			Some(id) => self.tables.partition(id),
			None => self.tables.clone().xok(),
		}
	}

	/// The id of the partition holding the folder `folder`.
	fn partition_id(
		folder: Option<&PathSegment>,
	) -> Result<Option<PartitionId>> {
		folder
			.map(|name| DocKey::partition(name.as_str()))
			.transpose()
	}

	/// The rows of the partition `id` and the blobs they name, `None` where
	/// this removes no blob: a repo, which reclaims its own, and tables
	/// without atomic batches, where nothing says that a blob is about to be
	/// named.
	fn row_blobs(&self, id: Option<&PartitionId>) -> Result<Option<RowBlobs>> {
		match &self.blobs {
			DocBlobs::Store(store)
				if self.tables.supports(Capability::AtomicApply)
					&& !self.tables.is_records_only() =>
			{
				RowBlobs::new(
					self.partition_of(id)?,
					DocBlobs::of_partition(store, id)?,
				)?
				.xsome()
			}
			_ => None,
		}
		.xok()
	}

	/// Land `writes` in the partition holding `folder`, each of `blobs` kept
	/// first.
	async fn land(
		&self,
		folder: Option<&PathSegment>,
		blobs: Vec<DocumentBlob>,
		writes: Vec<TableWrite>,
	) -> Result {
		let id = Self::partition_id(folder)?;
		match self.row_blobs(id.as_ref())? {
			Some(row_blobs) => {
				let blobs = blobs.into_iter().map(|blob| blob.bytes).collect();
				row_blobs.apply(blobs, writes).await
			}
			None => {
				async_ext::try_join_all(
					blobs
						.into_iter()
						.map(|blob| self.blobs.insert(id.as_ref(), blob)),
				)
				.await?;
				self.partition_of(id.as_ref())?.apply(writes).await
			}
		}
	}

	/// Remove each blob no document of its partition has named for a week,
	/// a partition at a time, answering `None` where this removes none: a
	/// repo, which reclaims its own, and tables without atomic batches.
	///
	/// Safe beside any number of writers of these documents ([`RowBlobs`]),
	/// and of no others: whatever other tables name must be kept in another
	/// folder.
	///
	/// ## Errors
	/// Errors as [`RowBlobs::sweep`] does, once every partition was tried.
	pub async fn sweep(&self) -> Result<Option<BlobSweepReport>> {
		self.sweep_after(RowBlobs::GRACE).await
	}

	/// [`sweep`](Self::sweep), a blob removed once unnamed for `grace`.
	pub(crate) async fn sweep_after(
		&self,
		grace: Duration,
	) -> Result<Option<BlobSweepReport>> {
		let DocBlobs::Store(blobs) = &self.blobs else {
			return Ok(None);
		};
		// a partition that never spilled has no folder, so is never read
		let folders = blobs
			.list()
			.await?
			.iter()
			.filter_map(|path| path.as_str().split_once('/'))
			.map(|(folder, _)| SmolStr::from(folder))
			.collect::<BTreeSet<_>>();
		let mut total = BlobSweepReport::default();
		let mut failed = None;
		for folder in folders {
			// a folder no partition could have is somebody else's
			let Ok(id) = PartitionId::of_folder(&folder) else {
				continue;
			};
			let Some(row_blobs) = self.row_blobs(id.as_ref())? else {
				return Ok(None);
			};
			match row_blobs.with_grace(grace).sweep().await {
				Ok(report) => {
					total.removed.extend(report.removed);
					total.unnamed += report.unnamed;
					total.named += report.named;
				}
				Err(err) => failed = failed.or(Some(err)),
			}
		}
		match failed {
			Some(err) => Err(err),
			None => total.xsome().xok(),
		}
	}

	/// List the partition of `folder` before anything is first written there,
	/// so none exists that [`PARTITIONS`](Self::PARTITIONS) does not name.
	async fn list_partition(&self, folder: &PathSegment) -> Result {
		let id = DocKey::partition(folder.as_str())?;
		if self.listed.lock().unwrap().contains(&id) {
			return OK;
		}
		let row = StoredRow::new(id.as_str(), Row::default())?;
		match self
			.tables
			.put(Self::PARTITIONS, row, Precondition::Absent)
			.await
		{
			Err(err) if !TableError::is_conflict(&err) => return Err(err),
			_ => {}
		}
		self.listed.lock().unwrap().insert(id);
		OK
	}

	/// Bring the store's own copy of the index document at `path` of
	/// `partition` up to date with it, whichever of two writers is last.
	async fn copy_index(
		&self,
		partition: &TableStore,
		folder: &PathSegment,
		path: &FwdPath,
	) -> Result {
		let spec = self.spec();
		let source = DocKey::of(path)?;
		let copy = DocKey::of(&FwdPath::new(folder.as_str())?.join(path))?;
		ConflictRetry::default()
			.run(|| async {
				// the copy first, so what is written over is never newer
				let held = self
					.tables
					.get(&spec, &copy)
					.await?
					.map(|row| row.cid().clone());
				let over = Precondition::over(held.as_ref());
				match partition.get(&spec, &source).await? {
					Some(row) if Some(row.cid()) == held.as_ref() => OK,
					Some(row) => {
						let (_, cid, row) = row.into_parts();
						let row = StoredRow::from_parts(copy.clone(), cid, row);
						self.tables.put(&spec, row, over).await
					}
					None if held.is_none() => OK,
					None => self.tables.remove(&spec, &copy, over).await,
				}
			})
			.await
	}

	/// Make every copy again from the partition it is of, for a store restored
	/// from a backup, which read the two at two moments.
	#[cfg(feature = "sqlite")]
	pub(crate) async fn copy_indexes(&self) -> Result {
		let spec = self.spec();
		// a copy whose index is gone goes with it
		let mut indexes = self
			.copies()
			.await?
			.iter()
			.map(|key| self.place(&DocKey::path(key)?, false))
			.collect::<Result<Vec<_>>>()?
			.into_iter()
			.filter_map(|place| (place.folder?, place.path).xsome())
			.collect::<HashSet<_>>();
		let listed = self
			.tables
			.scan_all(Self::PARTITIONS, Scan::default())
			.await?;
		let found = async_ext::try_join_all_bounded(
			Self::IN_FLIGHT,
			listed.iter().map(|row| async {
				let folder = DocKey::path(row.key())?;
				let folder = PathSegment::parse(folder.as_str())?;
				// each at the partition's top, its extension after its name
				let scan = Scan::default()
					.from(Self::INDEX)
					.before(format!("{}/", Self::INDEX));
				self.partition(Some(&folder))?
					.scan_all(&spec, scan)
					.await?
					.iter()
					.map(|row| DocKey::path(row.key()))
					.filter(|path| path.as_ref().map_or(true, Self::is_index))
					.map(|path| (folder.clone(), path?).xok::<BevyError>())
					.collect::<Result<Vec<_>>>()
			}),
		)
		.await?;
		indexes.extend(found.into_iter().flatten());
		async_ext::try_join_all_bounded(
			Self::IN_FLIGHT,
			indexes.iter().map(|(folder, path)| async {
				self.copy_index(&self.partition(Some(folder))?, folder, path)
					.await
			}),
		)
		.await?;
		OK
	}

	/// Remove every copy, for a restore cut short once it had made some, which
	/// the backup does not hold as they are.
	#[cfg(feature = "sqlite")]
	pub(crate) async fn remove_copies(&self) -> Result {
		let spec = self.spec();
		for key in self.copies().await? {
			self.tables.remove(&spec, &key, Precondition::Any).await?;
		}
		OK
	}

	/// The key of every copy the store's own partition holds.
	#[cfg(feature = "sqlite")]
	async fn copies(&self) -> Result<Vec<TableKey>> {
		self.tables
			.scan_all(self.spec(), Scan::default())
			.await?
			.into_iter()
			.map(|row| row.key().clone())
			.filter(|key| self.is_copy(key))
			.collect::<Vec<_>>()
			.xok()
	}

	/// Whether the row at `key` of the store's own partition is its copy
	/// of a partition's index, which is read with what it spilled from there.
	#[cfg(feature = "sqlite")]
	pub(crate) fn is_copy(&self, key: &TableKey) -> bool {
		self.partition == DocPartition::Child && key.contains(DocKey::SEPARATOR)
	}

	/// The page an index would answer, over every row of a `partition` that
	/// keeps none: its documents read and sorted here.
	async fn scan_unindexed(
		&self,
		partition: &TableStore,
		find: &DocFind,
	) -> Result<ScanPage> {
		let spec = self.spec();
		let index = spec.index(&find.index)?;
		let rows = partition.scan_all(&spec, Scan::default()).await?;
		let mut held = PartitionRows::default();
		for row in rows {
			held.apply(&TableWrite::Put {
				table: spec.clone(),
				row,
				precondition: Precondition::Any,
			})?;
		}
		held.scan_index(&spec, index, &find.scan)
	}

	/// Make every copy a process that died left owed, answering how many were:
	/// a folder is settled as it opens, before anything lists it.
	pub async fn settle(&self) -> Result<usize> {
		if self.partition == DocPartition::Whole {
			return 0.xok();
		}
		let owed = self.tables.table::<OwedCopy>();
		let copies = owed.get_all().await?;
		for copy in &copies {
			let folder = PathSegment::parse(&copy.folder)?;
			self.copy_index(
				&self.partition(Some(&folder))?,
				&folder,
				&copy.path,
			)
			.await?;
			// one another process may still be landing is owed until it has
			let begun = copy.write.timestamp();
			if (begun + Self::LANDING).millis() < Timestamp::now().millis() {
				owed.remove(copy.key()).await?;
			}
		}
		copies.len().xok()
	}

	/// The partition of `folder` to list, the store's own for none, which
	/// first has any copy this failed to make.
	async fn listing(
		&self,
		folder: Option<&PathSegment>,
	) -> Result<TableStore> {
		if folder.is_none() && self.is_behind.swap(false, Ordering::AcqRel) {
			self.settle().await.inspect_err(|_| {
				self.is_behind.store(true, Ordering::Release)
			})?;
		}
		self.partition(folder)
	}

	/// Whether the document at `path` is its folder's index.
	fn is_index(path: &FwdPath) -> bool {
		path.as_smol_path().file_stem() == Some(Self::INDEX)
			&& path.segments().len() == 1
	}

	/// The document a row is, `folder` the partition it was read from.
	fn read(
		folder: Option<&PathSegment>,
		row: StoredRow,
	) -> Result<StoredDocument> {
		let (key, cid, row) = row.into_parts();
		let path = DocKey::path(&key)?;
		let path = match folder {
			Some(folder) => FwdPath::new(folder.as_str())?.join(&path),
			None => path,
		};
		let record = AtprotoValue::from_wire(row.into_json_form())
			.and_then(EntityBodyRecord::try_from)
			.and_then(DocumentRecord::try_from)
			.map_err(|err| {
				UnreadDocument::new(
					path.clone(),
					bevyhow!("the document `{path}`: {err}"),
				)
			})?;
		StoredDocument { path, cid, record }.xok()
	}

	/// The row `record` is at `path`, and what it spills, which must be kept
	/// before that is written.
	fn write(
		&self,
		path: &FwdPath,
		mut record: DocumentRecord,
	) -> Result<(StoredRow, Vec<DocumentBlob>)> {
		let spilled = match self.blobs {
			// whole in its row, the store's own limit the only one
			DocBlobs::None => Vec::new(),
			_ => record.spill(|def| self.is_indexed(def))?,
		};
		let row = StoredRow::new(
			DocKey::of(path)?,
			Row::from_value(
				AtprotoValue::from(EntityBodyRecord::from(record)).into_wire(),
			)?,
		)?;
		(row, spilled).xok()
	}

	/// `err` naming a document by its path where it is a conflict.
	fn conflict(folder: Option<&PathSegment>, err: BevyError) -> BevyError {
		let Some(TableError::Conflict {
			table,
			key,
			expected,
			found,
		}) = TableError::of(&err)
		else {
			return err;
		};
		let Ok(path) = DocKey::path(key) else {
			return err;
		};
		TableError::Conflict {
			table: table.clone(),
			key: match folder {
				Some(folder) => format!("{folder}/{path}").into(),
				None => path.as_str().into(),
			},
			expected: expected.clone(),
			found: found.clone(),
		}
		.into()
	}

	async fn apply_writes(
		&self,
		writes: Vec<DocWrite>,
	) -> Result<Vec<Option<Cid>>> {
		// one partition, and each write by its path there
		let mut held = None::<(FwdPath, Option<PathSegment>)>;
		let mut placed = Vec::with_capacity(writes.len());
		for write in writes {
			let place = self.place(write.path(), false)?;
			let (first, folder) = held.get_or_insert_with(|| {
				(write.path().clone(), place.folder.clone())
			});
			if folder != &place.folder {
				bevybail!(
					"`{first}` and `{}` are in two partitions of {}, so no \
					 one batch writes both",
					write.path(),
					self.tables.describe()
				);
			}
			placed.push(write.at(place.path));
		}
		let Some((_, folder)) = held else {
			return Vec::new().xok();
		};
		let partition = self.partition(folder.as_ref())?;
		let indexes = placed
			.iter()
			.map(DocWrite::path)
			.filter(|path| Self::is_index(path))
			.cloned()
			.collect::<Vec<_>>();
		let spec = self.spec();
		let mut kept = Vec::new();
		let mut cids = Vec::with_capacity(placed.len());
		let mut rows = Vec::with_capacity(placed.len());
		for write in placed {
			match write {
				DocWrite::Set {
					path,
					record,
					precondition,
					blobs,
				} => {
					let (row, spilled) = self.write(&path, record)?;
					kept.extend(blobs.into_iter().chain(spilled));
					cids.push(row.cid().clone().xsome());
					rows.push(TableWrite::Put {
						table: spec.clone(),
						row,
						precondition,
					});
				}
				DocWrite::Remove { path, precondition } => {
					cids.push(None);
					rows.push(TableWrite::Remove {
						table: spec.clone(),
						key: DocKey::of(&path)?,
						precondition,
					});
				}
			}
		}
		let copies = self.tables.table::<OwedCopy>();
		let mut owed = Vec::new();
		if let Some(folder) = &folder {
			self.list_partition(folder).await?;
			for path in indexes {
				let copy = OwedCopy {
					write: Tid::now(),
					folder: folder.as_str().into(),
					path,
				};
				copies.put(copy.clone()).await?;
				owed.push((folder, copy));
			}
		}
		let written = self.land(folder.as_ref(), kept, rows).await;
		for (folder, copy) in owed {
			// the write stands whether or not its copy does, so what fails
			// here is made before the listing is next read
			let copied = async {
				if written.is_ok() {
					self.copy_index(&partition, folder, &copy.path).await?;
				}
				copies.remove(copy.key()).await
			};
			if let Err(err) = copied.await {
				self.is_behind.store(true, Ordering::Release);
				warn!(
					"the listing of {} is behind its folder `{folder}`: {err}",
					self.tables.describe()
				);
			}
		}
		written.map_err(|err| Self::conflict(folder.as_ref(), err))?;
		cids.xok()
	}
}

impl StoreBackend for TableDocStore {
	fn id(&self) -> &'static str { "table_docs" }
	fn describe(&self) -> String { self.tables.describe() }
	fn region(&self) -> Option<String> { self.tables.provider().region() }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.tables.provider().store_exists()
	}
	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.tables.provider().store_create()
	}
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.tables.provider().store_remove()
	}
}

impl DocProvider for TableDocStore {
	fn supports_documents(&self, capability: Capability) -> bool {
		self.tables.supports(capability)
	}

	fn doc_partition(&self) -> Option<DocPartition> {
		(!self.tables.is_records_only()).then_some(self.partition)
	}

	fn get_document(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<StoredDocument>>> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			let place = this.place(&path, false)?;
			this.partition(place.folder.as_ref())?
				.get(this.spec(), DocKey::of(&place.path)?)
				.await?
				.map(|row| Self::read(place.folder.as_ref(), row))
				.transpose()
		})
	}

	fn list_documents(
		&self,
		scan: DocScan,
	) -> SendBoxedFuture<Result<TablePage<StoredDocument>>> {
		let this = self.clone();
		Box::pin(async move {
			let folder = this.place(&scan.folder, true)?.folder;
			let scan = match &folder {
				Some(folder) => {
					let folder = FwdPath::new(folder.as_str())?;
					scan.try_map_paths(|path| {
						path.strip_prefix(&folder).ok_or_else(|| {
							bevyhow!("`{path}` is not beneath `{folder}`")
						})
					})?
				}
				None => scan,
			};
			this.listing(folder.as_ref())
				.await?
				.scan(this.spec(), scan.keys()?)
				.await
				.map_err(|err| UnreadDocument::of_row(folder.as_ref(), err))?
				.try_map(|row| Self::read(folder.as_ref(), row))
		})
	}

	fn find_documents(
		&self,
		find: DocFind,
	) -> SendBoxedFuture<Result<TablePage<StoredDocument>>> {
		let this = self.clone();
		Box::pin(async move {
			let place = this.place(&find.folder, true)?;
			let beneath = DocKey::beneath(&place.path);
			let partition = this.listing(place.folder.as_ref()).await?;
			let mut page = match partition.supports(Capability::Indexes) {
				true => {
					partition
						.scan_index(this.spec(), &find.index, find.scan)
						.await?
				}
				false => this.scan_unindexed(&partition, &find).await?,
			};
			page.rows.retain(|row| {
				beneath.as_ref().is_none_or(|(first, past)| {
					row.key() >= first && row.key() < past
				})
			});
			page.try_map(|row| Self::read(place.folder.as_ref(), row))
		})
	}

	fn apply_documents(
		&self,
		writes: Vec<DocWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<Cid>>>> {
		let this = self.clone();
		Box::pin(async move { this.apply_writes(writes).await })
	}

	fn wants_seed(&self) -> SendBoxedFuture<Result<bool>> {
		let tables = self.tables.clone();
		Box::pin(async move {
			(!Records::is_marked(&tables, &DocumentRecord::COLLECTION).await?)
				.xok()
		})
	}

	fn set_seeded(&self, mark: SeededMark) -> SendBoxedFuture<Result> {
		let tables = self.tables.clone();
		Box::pin(async move {
			let row = Records::mark_row(&DocumentRecord::COLLECTION, &mark)?;
			tables
				.put(SeededMark::COLLECTION.as_str(), row, Precondition::Any)
				.await
		})
	}

	fn get_document_blob(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
	) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		let (path, blob) = (path.clone(), blob.clone());
		Box::pin(async move {
			let folder = this.place(&path, false)?.folder;
			let id = Self::partition_id(folder.as_ref())?;
			this.blobs.get(id.as_ref(), &blob).await
		})
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::store::document::doc_test;
	use crate::store::document::doc_test::Progress;
	use crate::store::document::doc_test::Words;
	use crate::store::document::doc_test::words;

	/// Every table store of this process, by name.
	fn stores() -> Vec<(TableStore, DocBlobs)> {
		vec![
			(
				TableStore::new(InMemoryTableStore::new()),
				DocBlobs::Store(BlobStore::temp()),
			),
			(
				JsonTableStore::over(BlobStore::temp()).unwrap(),
				DocBlobs::Store(BlobStore::temp()),
			),
		]
	}

	#[beet_core::test]
	async fn runs_the_suite() {
		for (tables, blobs) in stores() {
			for partition in [DocPartition::Whole, DocPartition::Child] {
				let store = DocStore::new(
					TableDocStore::new(tables.clone(), blobs.clone())
						.with_partition(partition),
				);
				doc_test::run_all(store).await;
				tables.store_remove().await.unwrap();
			}
		}
	}

	/// A repo's own records are documents too.
	#[beet_core::test]
	async fn runs_the_suite_on_a_pds() {
		doc_test::run_all(DocStore::new(TableDocStore::of_pds(Pds::temp())))
			.await;
	}

	/// A listing behind an index, its writer dead before the copy was made,
	/// is put right as the folder next opens.
	#[beet_core::test]
	async fn settles_a_copy_left_owed() {
		let docs = TableDocStore::temp().with_partition(DocPartition::Child);
		let store = DocStore::new(docs.clone());
		let chat = fwd_path!("chat/index");
		store.create(&chat, words("a chat")).await.unwrap();
		docs.settle().await.unwrap().xpect_eq(0);
		// what a writer leaves dying after its row and before the copy
		let folder = PathSegment::parse("chat").unwrap();
		let (row, _) =
			docs.write(&fwd_path!("index"), words("renamed")).unwrap();
		docs.partition(Some(&folder))
			.unwrap()
			.put(docs.spec(), row, Precondition::Any)
			.await
			.unwrap();
		let owed = docs.tables().table::<OwedCopy>();
		owed.put(OwedCopy {
			write: Tid::from_parts(1, 0),
			folder: "chat".into(),
			path: fwd_path!("index"),
		})
		.await
		.unwrap();
		let title = async || {
			store
				.list_all::<Words>(DocScan::beneath(default()))
				.await
				.unwrap()[0]
				.0
				.clone()
		};
		title().await.xpect_eq("a chat");
		docs.settle().await.unwrap().xpect_eq(1);
		title().await.xpect_eq("renamed");
		docs.settle().await.unwrap().xpect_eq(0);
	}

	/// A document whose copy failed is listed all the same, as soon as the
	/// store answers again and not once the folder next opens.
	#[beet_core::test]
	async fn a_failed_copy_is_made_before_the_next_listing() {
		// each document is four writes of a row: its partition listed, its
		// copy owed, itself, and last the copy, the second of which fails
		let tables = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault_after(TableOp::Put, 7, TableFault::Unavailable);
		let store = TableDocStore::new(
			TableStore::new(tables.clone()),
			DocBlobs::Store(BlobStore::temp()),
		)
		.with_partition(DocPartition::Child)
		.xmap(DocStore::new);
		let listed = async || {
			store
				.list::<()>(DocScan::beneath(default()))
				.await
				.map(|page| page.rows.len())
		};
		store
			.create(&fwd_path!("a/index"), words("a"))
			.await
			.unwrap();
		store
			.create(&fwd_path!("b/index"), words("b"))
			.await
			.unwrap();
		listed().await.xpect_err();
		tables.set_fault(TableOp::Put, None);
		listed().await.unwrap().xpect_eq(2);
	}

	/// The folder above its partitions lists the index of each and nothing
	/// else of it, at the version its partition holds.
	#[beet_core::test]
	async fn lists_the_index_of_each_partition() {
		let docs = TableDocStore::temp().with_partition(DocPartition::Child);
		let store = DocStore::new(docs.clone());
		let chat = fwd_path!("chat/index");
		store.create(&chat, words("a chat")).await.unwrap();
		store
			.create(&fwd_path!("chat/posts/a"), words("a post"))
			.await
			.unwrap();
		store
			.create(&fwd_path!("plans/posts/a"), words("a post"))
			.await
			.unwrap();
		store
			.create(&fwd_path!("about"), words("us"))
			.await
			.unwrap();
		let cid = store.set(&chat, words("a renamed chat")).await.unwrap();
		let listed = async || {
			store
				.list_all::<Words>(DocScan::beneath(default()))
				.await
				.unwrap()
				.into_iter()
				.map(|document| {
					(document.path().to_string(), document.value().0.clone())
				})
				.collect::<Vec<_>>()
		};
		listed().await.xpect_eq(vec![
			("about".to_string(), "us".to_string()),
			("chat/index".to_string(), "a renamed chat".to_string()),
		]);
		store
			.list::<()>(DocScan::beneath(default()))
			.await
			.unwrap()
			.rows[1]
			.cid()
			.clone()
			.xpect_eq(cid);
		store.remove(&chat).await.unwrap();
		listed().await.len().xpect_eq(1);
		// each partition is named, index or not
		docs.tables()
			.scan(TableDocStore::PARTITIONS, Scan::default())
			.await
			.unwrap()
			.rows
			.iter()
			.map(|row| row.key().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["chat".to_string(), "plans".to_string()]);
		// and no batch spans two
		store
			.apply(vec![
				DocWrite::remove(fwd_path!("chat/posts/a"), default()),
				DocWrite::remove(fwd_path!("plans/posts/a"), default()),
			])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("two partitions");
	}

	/// An index reads a field of a component, in its order beneath one
	/// folder, a document without it first. What it reads never spills.
	#[beet_core::test]
	async fn finds_by_a_component() {
		for (tables, blobs) in stores() {
			let store = DocStore::new(
				TableDocStore::new(tables, blobs).with_indexes([
					TableIndex::over("by_subject", &Progress::DEF, ["subject"]),
				]),
			);
			let progress = |subject: String| {
				words("w".repeat(80_000)).with(&Progress {
					done: 0.5,
					subject: Some(subject.into()),
				})
			};
			for (path, record) in [
				("posts/a", progress("sow".into())),
				("posts/b", progress("p".repeat(80_000))),
				("posts/c", words("no progress").xok()),
				("other/a", progress("reap".into())),
			] {
				store
					.create(&FwdPath::new(path).unwrap(), record.unwrap())
					.await
					.unwrap();
			}
			let find = async |scan: IndexScan| {
				store
					.find::<()>(
						DocFind::new(fwd_path!("posts"), "by_subject")
							.with_scan(scan),
					)
					.await
					.unwrap()
					.rows
					.into_iter()
					.map(|document| document.path().to_string())
					.collect::<Vec<_>>()
			};
			find(default())
				.await
				.xpect_eq(vec!["posts/c", "posts/b", "posts/a"]);
			find(IndexScan::default().eq(["sow"]))
				.await
				.xpect_eq(vec!["posts/a"]);
		}
	}

	/// A listing reads no blob, so one goes on over a store whose blobs are
	/// gone, and only what had spilled is missed, by name.
	#[beet_core::test]
	async fn a_listing_reads_no_blob() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let open = |blobs: BlobStore| {
			DocStore::new(TableDocStore::new(
				tables.clone(),
				DocBlobs::Store(blobs),
			))
		};
		let progress = doc_test::Progress::new(0.5);
		open(BlobStore::temp())
			.create(
				&fwd_path!("post"),
				words("a".repeat(80_000)).with(&progress).unwrap(),
			)
			.await
			.unwrap();
		let store = open(BlobStore::temp());
		store
			.list::<doc_test::Progress>(DocScan::beneath(default()))
			.await
			.unwrap()
			.rows[0]
			.value()
			.xpect_eq(progress);
		store
			.list::<Words>(DocScan::beneath(default()))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("post");
	}

	/// A sweep removes the blob an edit left and that of a document removed,
	/// a partition at a time, and none a document names, a file among them.
	#[beet_core::test]
	async fn sweeps_what_no_document_names() {
		for (tables, blobs) in stores() {
			for partition in [DocPartition::Whole, DocPartition::Child] {
				let docs = TableDocStore::new(tables.clone(), blobs.clone())
					.with_partition(partition);
				let store = DocStore::new(docs.clone());
				let sweep = async || {
					docs.sweep_after(Duration::ZERO).await.unwrap().unwrap()
				};
				let long = |text: &str| text.repeat(80_000);
				let index = fwd_path!("chat/index");
				let post = fwd_path!("chat/post");
				let other = fwd_path!("plans/post");
				let photo =
					DocumentBlob::new(b"a photo".to_vec(), MediaType::Png);
				for path in [&index, &other] {
					store.create(path, words(long("a"))).await.unwrap();
				}
				let record = words("see it")
					.with(&doc_test::Photo(photo.blob.clone()))
					.unwrap();
				store
					.apply(vec![
						DocWrite::set(
							post.clone(),
							record,
							Precondition::Absent,
						)
						.with_blobs([photo.clone()]),
					])
					.await
					.unwrap();
				sweep().await.unnamed.xpect_eq(0);

				// one partition's edit leaves the other's blob, the same bytes
				store.set(&index, words(long("b"))).await.unwrap();
				store
					.edit(&post, |record| record.insert(&Words("again".into())))
					.await
					.unwrap();
				let is_whole = partition == DocPartition::Whole;
				let left = if is_whole { 0 } else { 1 };
				sweep().await.unnamed.xpect_eq(left);
				sweep().await.removed.len().xpect_eq(left);
				for (path, text) in [(&index, "b"), (&other, "a")] {
					let words = store.get::<Words>(path).await.unwrap();
					words.unwrap().0.xref().xpect_eq(long(text));
				}
				store
					.get_blob(&post, &photo.blob)
					.await
					.unwrap()
					.xpect_eq(photo.bytes);

				for path in [&index, &other, &post] {
					store.remove(path).await.unwrap();
				}
				sweep().await;
				sweep().await.unnamed.xpect_eq(0);
				let DocBlobs::Store(blobs) = &blobs else {
					unreachable!()
				};
				blobs.list().await.unwrap().xpect_empty();
				tables.store_remove().await.unwrap();
			}
		}
	}

	/// Folders whose names differ only in letter case, or in what a disk drops
	/// from a name, are kept in files and folders no disk takes for one, their
	/// rows and what they spilled alike.
	///
	/// REGRESSION: `Notes` and `notes` shared one database and one folder of
	/// blobs on a Mac or on Windows, and the sweep of either removed the
	/// other's.
	#[cfg(all(
		feature = "fs",
		feature = "sqlite",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test(timeout_ms = 20_000)]
	async fn no_two_folders_share_a_file() {
		let open_json = |dir: &AbsPath| {
			JsonTableStore::over(BlobStore::new(FsStore::new(dir.join("rows"))))
				.unwrap()
		};
		let open_sqlite = |dir: &AbsPath| {
			TableStore::new(SqliteStore::new(dir.join("rows/all.db")))
		};
		let open: [&dyn Fn(&AbsPath) -> TableStore; 2] =
			[&open_json, &open_sqlite];
		for open in open {
			let dir = TempDir::new_ws().unwrap();
			let docs = TableDocStore::new(
				open(dir.path()),
				DocBlobs::Store(BlobStore::new(FsStore::new(
					dir.path().join("blobs"),
				))),
			)
			.with_partition(DocPartition::Child);
			let store = DocStore::new(docs.clone());
			let folders = ["Notes", "notes", "NOTES", "notes.", "aux", "Été"];
			for name in folders {
				let path = FwdPath::new(format!("{name}/a")).unwrap();
				store
					.create(&path, words(name.repeat(40_000)))
					.await
					.unwrap();
			}
			for _ in 0..2 {
				let swept = docs.sweep_after(Duration::ZERO).await.unwrap();
				(swept.unwrap().named).xpect_eq(folders.len());
			}
			// as a disk that ignores case names them, and Windows
			let mut names = HashSet::<String>::default();
			for path in ReadDir::files_recursive(dir.path()).unwrap() {
				let path = path.to_string_lossy().to_lowercase();
				for name in path.split('/') {
					name.ends_with('.').xpect_false();
					["aux", "aux.db", "aux.json"].contains(&name).xpect_false();
				}
				names.insert(path).xpect_true();
			}
			for name in folders {
				let path = FwdPath::new(format!("{name}/a")).unwrap();
				let words = store.get::<Words>(&path).await.unwrap().unwrap();
				words.0.xref().xpect_eq(name.repeat(40_000));
			}
		}
	}

	/// Whoever read a document just before it was written over has the whole
	/// while to fetch what it spilled, however long ago the blob was first let
	/// go of.
	///
	/// REGRESSION: a blob named again between two sweeps went at the second.
	#[beet_core::test]
	async fn the_while_begins_again_with_each_name() {
		let docs = TableDocStore::temp();
		let store = DocStore::new(docs.clone());
		let path = fwd_path!("post");
		let long = |text: &str| words(text.repeat(80_000));
		let grace = Duration::from_millis(100);
		store.create(&path, long("a")).await.unwrap();
		store.set(&path, long("b")).await.unwrap();
		docs.sweep_after(grace)
			.await
			.unwrap()
			.unwrap()
			.unnamed
			.xpect_eq(1);
		time_ext::sleep(grace).await;
		store.set(&path, long("a")).await.unwrap();
		let held = store.get::<()>(&path).await.unwrap().unwrap();
		store.set(&path, long("b")).await.unwrap();
		docs.sweep_after(grace).await.unwrap();
		store
			.load::<Words>(&held)
			.await
			.unwrap()
			.0
			.len()
			.xpect_eq(80_000);
		time_ext::sleep(grace).await;
		docs.sweep_after(grace)
			.await
			.unwrap()
			.unwrap()
			.removed
			.len()
			.xpect_eq(1);
	}

	/// The same where it is named and let go of as the sweep that would remove
	/// it begins.
	#[beet_core::test]
	async fn the_while_begins_again_as_a_sweep_does() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let blobs = BlobStore::temp();
		let open = |tables: TableStore| {
			TableDocStore::new(tables, DocBlobs::Store(blobs.clone()))
		};
		let store = DocStore::new(open(tables.clone()));
		let path = fwd_path!("post");
		let long = |text: &str| words(text.repeat(80_000));
		store.create(&path, long("a")).await.unwrap();
		store.set(&path, long("b")).await.unwrap();
		let faulty = FaultyTableStore::over(tables);
		let docs = open(TableStore::new(faulty.clone()));
		docs.sweep_after(Duration::ZERO).await.unwrap();

		faulty.race({
			let (store, path) = (store.clone(), path.clone());
			async move {
				store.set(&path, long("a")).await.unwrap();
				store.set(&path, long("b")).await.unwrap();
			}
		});
		for removed in [0, 1] {
			let swept = docs.sweep_after(Duration::ZERO).await.unwrap();
			swept.unwrap().removed.len().xpect_eq(removed);
		}
	}

	/// A backup reads a partition and the store's copy of its index at two
	/// moments, so a restore makes each copy again, one stopped anywhere
	/// finished by the next.
	///
	/// REGRESSION: a folder restored listed the index its backup had read
	/// before another was written.
	#[cfg(all(feature = "sqlite", feature = "postcard"))]
	#[beet_core::test(timeout_ms = 20_000)]
	async fn a_restored_listing_is_its_indexes() {
		let docs = TableDocStore::temp().with_partition(DocPartition::Child);
		let store = DocStore::new(docs.clone());
		let long = |text: &str| text.repeat(80_000);
		for name in ["attic", "lobby"] {
			let path = FwdPath::new(format!("{name}/index.md")).unwrap();
			store.create(&path, words(long("a"))).await.unwrap();
		}
		// as one read before each of these was written and the other after
		let write = async |folder: &str, words: Option<String>| {
			let segment = PathSegment::parse(folder).unwrap();
			let partition = docs.partition(Some(&segment)).unwrap();
			let path = fwd_path!("index.md");
			let Some(text) = words else {
				partition
					.remove(
						docs.spec(),
						DocKey::of(&path).unwrap(),
						Precondition::Any,
					)
					.await
					.unwrap();
				return;
			};
			docs.list_partition(&segment).await.unwrap();
			let (row, blobs) =
				docs.write(&path, doc_test::words(text)).unwrap();
			let write = TableWrite::Put {
				table: docs.spec(),
				row,
				precondition: Precondition::Any,
			};
			docs.land(Some(&segment), blobs, vec![write]).await.unwrap();
		};
		write("lobby", Some(long("b"))).await;
		write("attic", None).await;
		write("hall", Some("c".into())).await;

		let pds = Pds::temp().package_space("todos").unwrap();
		pds.create_space().await.unwrap();
		let folder = BackupOf::new(
			PackageName::parse("todos").unwrap(),
			fwd_path!("threads"),
		);
		TableBackup::of_documents(&docs, pds.clone(), folder.clone())
			.run()
			.await
			.unwrap()
			.missing
			.xpect_empty();
		for writes in 0.. {
			let (tables, blobs) = (
				TableStore::new(InMemoryTableStore::new()),
				BlobStore::temp(),
			);
			let restore = async |tables: TableStore| {
				let docs =
					TableDocStore::new(tables, DocBlobs::Store(blobs.clone()))
						.with_partition(DocPartition::Child);
				TableBackup::of_documents(&docs, pds.clone(), folder.clone())
					.restore()
					.await
					.map(|_| DocStore::new(docs))
			};
			let stopping =
				FaultyTableStore::over(tables.clone()).stop_after(writes);
			let is_over = restore(TableStore::new(stopping)).await.is_ok();
			if is_over {
				break;
			}
			restore(tables)
				.await
				.unwrap()
				.list_all::<Words>(DocScan::beneath(default()))
				.await
				.unwrap()
				.into_iter()
				.map(|document| {
					(document.path().to_string(), document.value().0.clone())
				})
				.collect::<Vec<_>>()
				.xpect_eq(vec![
					("hall/index.md".to_string(), "c".to_string()),
					("lobby/index.md".to_string(), long("b")),
				]);
		}
	}

	/// A repo reclaims its own blobs, and no sweep is had over tables without
	/// atomic batches.
	#[beet_core::test]
	async fn sweeps_nothing_it_may_not() {
		let files = RowFileTableStore::over(BlobStore::temp()).unwrap();
		let blobs = BlobStore::temp();
		for docs in [
			TableDocStore::of_pds(Pds::temp()),
			TableDocStore::new(files, DocBlobs::Store(blobs.clone())),
		] {
			let store = DocStore::new(docs.clone());
			for text in ["a", "b"] {
				store
					.set(&fwd_path!("post"), words(text.repeat(80_000)))
					.await
					.unwrap();
			}
			docs.sweep_after(default()).await.unwrap().xpect_none();
		}
		blobs.list().await.unwrap().len().xpect_eq(2);
	}

	/// A write cut short between its blob and its row leaves the version
	/// before it whole.
	#[beet_core::test]
	async fn a_write_cut_short_leaves_the_last_version() {
		let tables = FaultyTableStore::new(InMemoryTableStore::new());
		let store = DocStore::new(TableDocStore::new(
			TableStore::new(tables.clone()),
			DocBlobs::Store(BlobStore::temp()),
		));
		let path = fwd_path!("post");
		let long = |text: &str| text.repeat(80_000);
		store.create(&path, words(long("a"))).await.unwrap();
		tables.set_fault(TableOp::Apply, Some(TableFault::Unavailable));
		store.set(&path, words(long("b"))).await.unwrap_err();
		tables.set_fault(TableOp::Apply, None);
		store
			.get::<Words>(&path)
			.await
			.unwrap()
			.unwrap()
			.0
			.xref()
			.xpect_eq(long("a"));
	}

	/// What a write, a window and a start cost a thread of ten thousand and
	/// of a hundred thousand posts in SQLite, in milliseconds.
	#[cfg(all(feature = "sqlite", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "a measurement"]
	async fn times_a_large_folder() {
		let time =
			async |count: u32,
			       work: &dyn Fn(u32) -> BoxedFuture<'static, ()>| {
				let start = Instant::now();
				for index in 0..count {
					work(index).await;
				}
				start.elapsed().as_secs_f64() * 1000. / count as f64
			};
		for len in [10_000, 100_000] {
			let dir = TempDir::new_ws().unwrap();
			let open = {
				let path = dir.join("threads.db");
				move || {
					DocStore::new(
						TableDocStore::new(
							TableStore::new(SqliteStore::new(path.clone())),
							DocBlobs::Store(BlobStore::temp()),
						)
						.with_partition(DocPartition::Child)
						.with_indexes(DocMeta::indexes()),
					)
				}
			};
			let store = open();
			let post = |index: usize| {
				FwdPath::new(format!("chat/posts/{index:08}")).unwrap()
			};
			let window = || {
				DocScan::beneath(fwd_path!("chat/posts"))
					.reverse()
					.limit(50)
			};
			// the median message of an agent's session, half a kilobyte
			let text = "a word ".repeat(70);
			let filling = Instant::now();
			for batch in (0..len).collect::<Vec<_>>().chunks(1_000) {
				let writes = batch
					.iter()
					.map(|index| {
						DocWrite::set(
							post(*index),
							words(text.clone()),
							Precondition::Absent,
						)
					})
					.collect();
				store.apply(writes).await.unwrap();
			}
			let filling = filling.elapsed().as_secs_f64();
			let append = time(100, &|index| {
				let (store, text) = (store.clone(), text.clone());
				let path = post(len + index as usize);
				Box::pin(async move {
					store.create(&path, words(text)).await.unwrap();
				})
			})
			.await;
			let spilled = time(20, &|index| {
				let store = store.clone();
				let path = post(len + 100 + index as usize);
				Box::pin(async move {
					let text = "a word ".repeat(12_000);
					store.create(&path, words(text)).await.unwrap();
				})
			})
			.await;
			let edit = time(100, &|_| {
				let (store, path) = (store.clone(), post(7));
				Box::pin(async move {
					store
						.edit(&path, |record| {
							record.insert(&doc_test::Progress::new(0.5))
						})
						.await
						.unwrap();
				})
			})
			.await;
			let read = |store: DocStore, scan: DocScan| {
				Box::pin(async move {
					store
						.list::<Words>(scan)
						.await
						.unwrap()
						.rows
						.len()
						.xpect_eq(50);
				})
			};
			let before = window().before(post(len));
			let listed =
				time(20, &|_| read(store.clone(), before.clone())).await;
			let start = time(5, &|_| read(open(), before.clone())).await;
			let whole = Instant::now();
			store
				.list::<Words>(DocScan::beneath(fwd_path!("chat/posts")))
				.await
				.unwrap()
				.rows
				.len()
				.xpect_eq(len + 120);
			let whole = whole.elapsed().as_secs_f64();
			cross_log!(
				"{len} posts: filled in {filling:.1} s, append {append:.2} ms, \
				 append of 84 KB {spilled:.2} ms, edit {edit:.2} ms, newest \
				 fifty {listed:.2} ms, opened and read {start:.2} ms, read \
				 whole in {whole:.2} s"
			);
		}
	}
}
