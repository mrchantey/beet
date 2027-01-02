//! [`BackedUpTables`]: a [`TableBackup`] opened.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// The tables of a backup, opened from the repo holding it by anyone allowed
/// to read that repo: the latest of a folder ([`open`](Self::open)), or one a
/// release froze ([`at`](Self::at)).
///
/// A partition is read alone ([`partition`](Self::partition)), and the whole
/// is copied into any table store ([`copy_into`](Self::copy_into)), whichever
/// backend it was made from. So a fork of a package starts from its
/// original's backup and goes its own way, its own backups in its own repo.
///
/// Its tree holds `rows/<partition>.<number>.db`, each a SQLite file of a run
/// of the partition's rows, and `blobs/<partition>/<cid>`, what those rows
/// name, a partition as [`PartitionId::folder_name`] names it.
#[derive(Debug, Clone, SetWith)]
pub struct BackedUpTables {
	#[set_with(skip)]
	pds: Pds,
	#[set_with(skip)]
	tree: FolderTree,
	#[set_with(skip)]
	taken: Option<Timestamp>,
	/// The tables whose secondary indexes a copy is to keep, for a store
	/// writing an index entry with each row (`DynamoStore`): any other makes
	/// its own when the table is next used.
	indexed: Vec<TableSpec>,
}

/// What [`BackedUpTables::copy_into`] did.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableRestoreReport {
	/// The rows written, any others there already.
	pub rows: usize,
	/// The rows left as another process wrote or removed them meanwhile.
	#[serde(default)]
	pub kept: usize,
	/// The blobs written, any others there already.
	pub blobs: usize,
	/// The blobs the backup names that its repo no longer holds.
	pub missing: Vec<Cid>,
}

/// What became of one blob of a restore.
enum BlobCopy {
	Held,
	Written,
	Missing(Cid),
}

impl BackedUpTables {
	const ROWS: &'static FwdPath = &fwd_path!("rows");
	pub(super) const BLOBS: &'static FwdPath = &fwd_path!("blobs");
	/// The extension of a file of rows.
	const EXTENSION: &'static str = ".db";

	/// The media type a file of rows is uploaded as, the one a PDS finds it
	/// to be from its first bytes.
	pub fn media_type() -> MediaType {
		MediaType::Other("application/x-sqlite3".into())
	}

	/// The latest backup of `folder` in the repo `pds` is scoped to, `None`
	/// where it was never backed up there.
	pub async fn open(pds: &Pds, folder: &BackupOf) -> Result<Option<Self>> {
		let folders = FolderStore::new(pds.clone());
		match Self::read(&folders, folder).await? {
			Some(found) => Self::of_record(pds, found),
			None => Ok(None),
		}
	}

	/// The backup `found` is the record of in `pds`, `None` for one
	/// [`is_going`](BackupOf::is_going).
	pub(super) fn of_record(
		pds: &Pds,
		found: TreeRecord,
	) -> Result<Option<Self>> {
		if BackupOf::is_going(&found.body) {
			return Ok(None);
		}
		Self {
			pds: pds.clone(),
			taken: found.body.get::<Provenance>()?.created.xsome(),
			tree: found.tree,
			indexed: Vec::new(),
		}
		.xsome()
		.xok()
	}

	/// The backup whose files are the tree at `root`.
	pub async fn at(pds: &Pds, root: &Cid) -> Result<Self> {
		Self {
			pds: pds.clone(),
			taken: None,
			tree: FolderStore::new(pds.clone()).tree(Some(root)).await?,
			indexed: Vec::new(),
		}
		.xok()
	}

	/// The record of `folder`'s backup and its tree, one
	/// [`is_going`](BackupOf::is_going) included.
	pub(super) async fn read(
		folders: &FolderStore,
		folder: &BackupOf,
	) -> Result<Option<TreeRecord>> {
		let found = folders
			.read(&BackupRecord::COLLECTION, &folder.rkey())
			.await?;
		if let Some(found) = &found {
			let held = found.body.get::<BackupOf>()?;
			if &held != folder {
				bevybail!(
					"`{}` is the backup of `{}` of {}, and not of `{}` of {}",
					found.record.uri,
					held.path,
					held.package,
					folder.path,
					folder.package
				);
			}
		}
		found.xok()
	}

	/// The tree its files are, `None` for a backup of no rows.
	pub fn root(&self) -> Option<&Cid> { self.tree.root.as_ref() }

	/// When it was taken, `None` for one opened by its root alone.
	pub fn taken(&self) -> Option<Timestamp> { self.taken }

	/// Read every file and blob of it to its end, each held to its cid,
	/// answering those the repo no longer holds.
	///
	/// ## Errors
	/// Errors where one is not what it was.
	pub(super) async fn read_back(&self) -> Result<Vec<Cid>> {
		async_ext::try_join_all_bounded(
			TableBackup::IN_FLIGHT,
			self.tree.files.blobs().map(|(_, blob)| async move {
				match self.pds.open_blob(&blob.cid).await? {
					Some(content) => {
						content.read_through().await?;
						Ok(None)
					}
					None => Ok::<_, BevyError>(Some(blob.cid.clone())),
				}
			}),
		)
		.await?
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.xok()
	}

	/// Every partition holding a row beside the declaration's own, sorted.
	pub fn partitions(&self) -> Result<Vec<PartitionId>> {
		self.files()?
			.into_keys()
			.flatten()
			.collect::<Vec<_>>()
			.xok()
	}

	/// The rows of the partition `id`, the declaration's own for none, read
	/// only and in memory: [`store_remove`](StoreBackend::store_remove) frees
	/// them. Empty where the backup has no such partition.
	pub async fn partition(
		&self,
		id: Option<&PartitionId>,
	) -> Result<SqliteStore> {
		let files = self.files()?.remove(&id.cloned()).unwrap_or_default();
		if let [blob] = files.as_slice() {
			return self.open_file(blob).await;
		}
		let whole = SqliteStore::memory(Self::memory_name());
		for blob in files {
			self.copy_file(blob, &TableStore::new(whole.clone()))
				.await?;
		}
		whole.execute("PRAGMA query_only = true").await?;
		whole.xok()
	}

	/// Copy every partition's rows into `tables` and the blobs they name into
	/// `blobs`, each at its cid in the folder of its partition
	/// ([`PartitionId::folder_name`]), checked as they land. What is there already
	/// is left, so a copy cut short goes on where it is run again, and a row
	/// another process writes meanwhile stays as written, and is counted.
	///
	/// ## Errors
	/// Errors before anything is written where a partition of `tables` holds
	/// a row the backup does not, which it would be lost among, or the backup
	/// holds blobs and `blobs` is none.
	pub async fn copy_into(
		&self,
		tables: &TableStore,
		blobs: Option<&BlobStore>,
	) -> Result<TableRestoreReport> {
		let named = self
			.tree
			.files
			.beneath(Self::BLOBS)
			.map(|(_, path, file)| (path, &file.blob))
			.collect::<Vec<_>>();
		if !named.is_empty() && blobs.is_none() {
			bevybail!(
				"the backup holds {} blobs and {} has no blob store beside it",
				named.len(),
				tables.describe()
			);
		}
		// the declaration's own is looked in though the backup has none of it
		let mut files = self.files()?;
		files.entry(None).or_default();
		let partitions = files
			.into_iter()
			.map(|(id, files)| {
				let dest = match &id {
					Some(id) => tables.partition(id)?,
					None => tables.clone(),
				};
				(dest, files).xok()
			})
			.collect::<Result<Vec<_>>>()?;
		async_ext::try_join_all_bounded(
			TableBackup::IN_FLIGHT,
			partitions
				.iter()
				.map(|(dest, files)| self.assert_within(files, dest)),
		)
		.await?;

		// the blobs first, so no row names one that is not there yet
		let mut report = TableRestoreReport::default();
		if let Some(blobs) = blobs {
			let copied = async_ext::try_join_all_bounded(
				TableBackup::IN_FLIGHT,
				named
					.iter()
					.map(|(path, blob)| self.copy_blob(path, blob, blobs)),
			)
			.await?;
			for copied in copied {
				match copied {
					BlobCopy::Written => report.blobs += 1,
					BlobCopy::Held => {}
					BlobCopy::Missing(cid) => report.missing.push(cid),
				}
			}
			report.missing.sort();
			report.missing.dedup();
		}
		let copied = async_ext::try_join_all_bounded(
			TableBackup::IN_FLIGHT,
			partitions.iter().map(|(dest, files)| async move {
				let (mut rows, mut kept) = (0, 0);
				for blob in files {
					let copied = self.copy_file(blob, dest).await?;
					rows += copied.written;
					kept += copied.kept;
				}
				(rows, kept).xok::<BevyError>()
			}),
		)
		.await?;
		for (rows, kept) in copied {
			report.rows += rows;
			report.kept += kept;
		}
		report.xok()
	}

	/// Write `blob` at `path` in `blobs`, unless it is there.
	async fn copy_blob(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
		blobs: &BlobStore,
	) -> Result<BlobCopy> {
		if blobs.holds_blob(path, blob).await? {
			return BlobCopy::Held.xok();
		}
		match self.pds.fetch_blob(&blob.cid, blobs, path).await? {
			true => BlobCopy::Written,
			false => BlobCopy::Missing(blob.cid.clone()),
		}
		.xok()
	}

	/// Refuse `dest`, the partition of a store whose rows are backed up as
	/// `files`, where it holds a row they do not.
	async fn assert_within(
		&self,
		files: &[&BlobRef],
		dest: &TableStore,
	) -> Result {
		let mut held = HashMap::<(SmolStr, TableKey), Cid>::default();
		for table in dest.tables().await? {
			if TableBackup::is_note(&table) {
				continue;
			}
			for row in dest.scan_all(table.clone(), Scan::default()).await? {
				held.insert(
					(table.clone(), row.key().clone()),
					row.cid().clone(),
				);
			}
		}
		if held.is_empty() {
			return OK;
		}
		for blob in files {
			let file = self.open_file(blob).await?;
			let tables = TableStore::new(file.clone());
			for table in tables.tables().await? {
				for row in
					tables.scan_all(table.clone(), Scan::default()).await?
				{
					let place = (table.clone(), row.key().clone());
					if held.get(&place) == Some(row.cid()) {
						held.remove(&place);
					}
				}
			}
			file.store_remove().await?;
		}
		if let Some((table, key)) = held.keys().min() {
			bevybail!(
				"{} holds {} rows its backup does not, the first \
				 `{table}/{key}`: restore into an empty store",
				dest.describe(),
				held.len()
			);
		}
		OK
	}

	/// The files of rows of each partition, the declaration's own under none.
	fn files(&self) -> Result<BTreeMap<Option<PartitionId>, Vec<&BlobRef>>> {
		let mut found = BTreeMap::<_, Vec<_>>::new();
		for (_, path, file) in self.tree.files.beneath(Self::ROWS) {
			found
				.entry(Self::partition_of(&path)?)
				.or_default()
				.push(&file.blob);
		}
		found.xok()
	}

	/// Copy the rows of the file `blob` that `dest` has none of into it.
	async fn copy_file(
		&self,
		blob: &BlobRef,
		dest: &TableStore,
	) -> Result<TableCopyReport> {
		let file = self.open_file(blob).await?;
		let source = TableStore::new(file.clone());
		let copied = async {
			// a store's note of its own backups is in none that beet wrote, and
			// is not taken from one it did not
			let tables = source
				.tables()
				.await?
				.into_iter()
				.filter(|name| !TableBackup::is_note(name))
				.map(|name| {
					self.indexed
						.iter()
						.find(|table| table.name == name)
						.cloned()
						.unwrap_or_else(|| TableSpec::new(name))
				})
				.collect::<Vec<_>>();
			if tables.is_empty() {
				return TableCopyReport::default().xok();
			}
			TableCopy::new(source.clone(), dest.clone())
				.with_tables(tables)
				.with_keep_held(true)
				.run()
				.await
		}
		.await;
		file.store_remove().await?;
		copied
	}

	/// The file `blob`, checked, opened in memory.
	async fn open_file(&self, blob: &BlobRef) -> Result<SqliteStore> {
		let bytes =
			self.pds
				.get_blob(&blob.cid)
				.await?
				.ok_or_else(|| BlobMissing {
					repo: self.pds.describe(),
					cid: blob.cid.clone(),
				})?;
		SqliteStore::from_bytes(Self::memory_name(), bytes.to_vec()).await
	}

	fn memory_name() -> String {
		format!("table-backup-{}", FastRandom::default().random::<u64>())
	}

	/// Where the file numbered `index` of the partition `id` is.
	pub(super) fn rows_path(
		id: Option<&PartitionId>,
		index: usize,
	) -> Result<FwdPath> {
		let folder = PartitionId::folder_name(id)?;
		let name = format!("{folder}.{index:04}{}", Self::EXTENSION);
		Self::ROWS.join_segment(&PathSegment::parse(&name)?).xok()
	}

	/// The partition the file at `path` beneath [`ROWS`](Self::ROWS) is of,
	/// `None` for the declaration's own.
	fn partition_of(path: &FwdPath) -> Result<Option<PartitionId>> {
		let (name, _) = path
			.as_str()
			.strip_suffix(Self::EXTENSION)
			.and_then(|stem| stem.rsplit_once('.'))
			.ok_or_else(|| {
				bevyhow!("a backup holds no file of rows named `{path}`")
			})?;
		PartitionId::of_folder(name)
	}
}
