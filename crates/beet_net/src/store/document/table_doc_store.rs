//! [`TableDocStore`]: documents as the rows of any table store.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bytes::Bytes;

/// Documents in one table of a [`TableStore`], `org.beet.document`, a row a
/// document keyed by its path: in process memory, SQLite, a Durable Object,
/// DynamoDB or a PDS's records alike.
///
/// - A document too large for its row spills its largest components to
///   [`DocBlobs`] ([`DocumentRecord::spill`]), each kept before the row that
///   names it is written, so a write cut short leaves the last version
///   readable. What an index reads never spills, and with nowhere to spill
///   to ([`DocBlobs::None`]) a document is whole in its row.
/// - Under [`DocPartition::Child`] each folder directly beneath is a
///   partition of its own, isolated and written in batches of its own. The
///   listing above them holds each one's index document, a copy brought up
///   to date after it is written, so a list of threads opens none. One a
///   crash left behind is made as the folder next opens
///   ([`settle`](Self::settle)).
#[derive(Debug, Clone)]
pub struct TableDocStore {
	tables: TableStore,
	blobs: DocBlobs,
	partition: DocPartition,
	indexes: Vec<TableIndex>,
	/// The partitions this knows [`PARTITIONS`](Self::PARTITIONS) lists.
	listed: Arc<Mutex<HashSet<PartitionId>>>,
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

	/// Documents in `tables`, what they spill in `blobs`.
	pub fn new(tables: TableStore, blobs: DocBlobs) -> Self {
		Self {
			tables,
			blobs,
			partition: default(),
			indexes: default(),
			listed: default(),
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

	/// What a document spills kept in `blobs`.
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

	/// Where what spills is kept.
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
		match folder {
			Some(name) => {
				self.tables.partition(DocKey::partition(name.as_str())?)
			}
			None => self.tables.clone().xok(),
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
			.map_err(|err| bevyhow!("the document `{path}`: {err}"))?;
		StoredDocument { path, cid, record }.xok()
	}

	/// The row `record` is at `path`, what it spills kept first.
	async fn write(
		&self,
		path: &FwdPath,
		mut record: DocumentRecord,
	) -> Result<StoredRow> {
		let spilled = match self.blobs {
			// whole in its row, the store's own limit the only one
			DocBlobs::None => Vec::new(),
			_ => record.spill(|def| self.is_indexed(def))?,
		};
		async_ext::try_join_all(
			spilled.into_iter().map(|blob| self.blobs.insert(blob)),
		)
		.await?;
		StoredRow::new(
			DocKey::of(path)?,
			Row::from_value(
				AtprotoValue::from(EntityBodyRecord::from(record)).into_wire(),
			)?,
		)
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
		// every blob, then the rows naming them
		let spec = self.spec();
		let mut cids = Vec::with_capacity(placed.len());
		let mut rows = Vec::with_capacity(placed.len());
		for write in placed {
			match write {
				DocWrite::Set {
					path,
					record,
					precondition,
				} => {
					let row = self.write(&path, record).await?;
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
		let written = match rows.len() {
			1 => match rows.remove(0) {
				TableWrite::Put {
					row, precondition, ..
				} => partition.put(&spec, row, precondition).await,
				TableWrite::Remove {
					key, precondition, ..
				} => partition.remove(&spec, key, precondition).await,
			},
			_ => partition.apply(rows).await,
		};
		for (folder, copy) in owed {
			// the write stands whether or not its copy does, so what fails
			// here is made as the folder next opens
			let copied = async {
				if written.is_ok() {
					self.copy_index(&partition, folder, &copy.path).await?;
				}
				copies.remove(copy.key()).await
			};
			if let Err(err) = copied.await {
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
			this.partition(folder.as_ref())?
				.scan(this.spec(), scan.keys()?)
				.await?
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
			let partition = this.partition(place.folder.as_ref())?;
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
		blob: &BlobRef,
	) -> SendBoxedFuture<Result<Bytes>> {
		let this = self.clone();
		let blob = blob.clone();
		Box::pin(async move { this.blobs.get(&blob).await })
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
		let row = docs
			.write(&fwd_path!("index"), words("renamed"))
			.await
			.unwrap();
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
		tables.set_fault(TableOp::Put, Some(TableFault::Unavailable));
		store.set(&path, words(long("b"))).await.unwrap_err();
		tables.set_fault(TableOp::Put, None);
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
