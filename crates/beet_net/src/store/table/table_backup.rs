//! [`TableBackup`]: a table store's partitions kept in a repo as files.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// Backs up a folder's table store to a repo: each partition's rows as SQLite
/// files, whichever store they came from, and every blob those rows name, all
/// in one tree a [`BackupRecord`] names, so the repo keeps them for as long as
/// the backup is the latest.
///
/// The same rows are the same file ([`TableArchive`]'s), named by its content,
/// so a partition nothing wrote to sends nothing. A long one is cut into
/// several by key, each beneath what the repo takes, where a write leaves the
/// rest as they were.
///
/// ## A good backup is replaced only by a good one
/// Everything a backup names is in the repo before its record is written, and
/// that one write is conditional on the version read as it began. So one that
/// fails, at any step, leaves the latest as it was, and of two runs at once
/// one is told ([`RecordConflict`]).
///
/// Nor may a store replace the backup of another: one opened empty where the
/// last was lost, or a developer's of the same package. A store remembers the
/// backup it last made or was [restored](Self::restore) from, and where the
/// repo holds any other the run is refused ([`BackupUnrelated`]) until
/// somebody restores it or gives it up ([`adopt`](Self::adopt)).
///
/// ## A store written to meanwhile
/// Each row is held as it was when it was read, and one written as the backup
/// runs may be the old or the new. A row and the row it was written beside in
/// one batch may so be apart, as they never are in the store.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let pds = Pds::temp().backup_space("todos")?;
/// pds.create_space().await?;
/// let folder = BackupOf::new(PackageName::parse("todos")?, fwd_path!("threads"));
/// let tables = TableStore::new(InMemoryTableStore::new());
/// let lobby = PartitionId::parse("lobby")?;
/// tables.partition(&lobby)?.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
/// TableBackup::new(tables, pds.clone(), folder.clone())
/// 	.with_partitions(vec![lobby.clone()])
/// 	.run()
/// 	.await?
/// 	.rows
/// 	.xpect_eq(1);
/// // the store is lost, and another takes its place
/// let tables = TableStore::new(InMemoryTableStore::new());
/// TableBackup::new(tables.clone(), pds, folder).restore().await?;
/// tables.partition(&lobby)?.table::<TableItem<u32>>().get_all().await?.len().xpect_eq(1);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, Get, SetWith)]
pub struct TableBackup {
	/// The folder's tables.
	#[set_with(skip)]
	tables: TableStore,
	/// The repo the backup is kept in.
	#[set_with(skip)]
	pds: Pds,
	/// The folder backed up.
	#[set_with(skip)]
	folder: BackupOf,
	/// Every partition of the tables beside the declaration's own, since no
	/// store lists them. One left out is not in the backup.
	partitions: Vec<PartitionId>,
	/// The table of the declaration's own partition listing the others, a
	/// row each by its id, for a folder that gains them.
	#[set_with(unwrap_option, into)]
	partition_table: Option<SmolStr>,
	/// The store holding the blobs the rows name, each at its cid in the
	/// folder of its partition ([`PartitionId::folder_name`]).
	#[set_with(unwrap_option)]
	blobs: Option<BlobStore>,
	/// The repo the folder was backed up to before, which a blob its store has
	/// lost since is copied from.
	#[set_with(unwrap_option)]
	earlier: Option<Pds>,
	/// The tables whose secondary indexes a [`restore`](Self::restore) keeps,
	/// see [`BackedUpTables::indexed`].
	indexed: Vec<TableSpec>,
	/// The documents the tables are of, whose copies of each partition's index
	/// a [`restore`](Self::restore) makes again.
	#[cfg(feature = "postcard")]
	#[set_with(skip)]
	documents: Option<TableDocStore>,
}

/// What a [`TableBackup`] did.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct TableBackupReport {
	/// The rows the backup holds.
	pub rows: usize,
	/// The files they are in.
	pub files: usize,
	/// The files sent, the rest in the repo already.
	pub sent_files: usize,
	/// The blobs of the rows sent, the rest in the repo already.
	pub sent_blobs: usize,
	/// The bytes sent, files and blobs.
	pub sent_bytes: u64,
	/// The blobs a row names that neither its store nor the repo holds whole,
	/// which the backup is without as the folder is.
	pub missing: Vec<Cid>,
	/// Whether the latest backup already held all of it, so nothing was
	/// written.
	pub is_unchanged: bool,
}

/// A backup refused since the repo's latest was made from another store, or
/// from an earlier life of this one: restore it, or give it up with
/// [`TableBackup::adopt`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error(
	"{tables} was not backed up to `{backup}` last nor restored from it, so it \
	 may be missing what that backup holds: restore it, or give it up"
)]
pub struct BackupUnrelated {
	/// The tables that were to be backed up.
	pub tables: String,
	/// The backup there.
	pub backup: AtUri,
}

/// What a store remembers of one backup, in its declaration's own partition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct BackupMark {
	/// The backup's record.
	backup: SmolStr,
	/// The roots its record may name for being this store's: the one it last
	/// named, and one being written.
	roots: Vec<Cid>,
	/// Whether the store is being restored from it, so holds a part of it
	/// where nothing is restoring it now.
	#[serde(default)]
	is_restoring: bool,
	/// The blobs its rows name that neither the store nor the repo held when
	/// it was last written or restored, which naming them does not bring back.
	#[serde(default)]
	missing: Vec<Cid>,
	/// Whether the backup was given up, so what it holds and the store does
	/// not is no reason to keep it.
	#[serde(default)]
	is_given_up: bool,
}

impl TableStoreRow for BackupMark {
	fn table_name() -> SmolStr { "backup_marks".into() }
	fn key(&self) -> TableKey { self.backup.clone().into() }
}

impl BackupMark {
	/// Know the backup by `root` too, its record about to name it, `missing`
	/// the blobs it is without.
	fn begin(&mut self, root: Option<&Cid>, missing: &[Cid]) {
		self.roots.retain(|known| Some(known) != root);
		self.roots.extend(root.cloned());
		self.add_missing(missing);
		self.is_restoring = false;
		self.is_given_up = false;
	}

	/// Know the backup by `root`, now its record names it, and by what another
	/// run began since to name next, or ended.
	fn end(&mut self, root: Option<&Cid>, missing: &[Cid]) {
		match self.roots.iter().position(|known| Some(known) == root) {
			Some(begun) => drop(self.roots.drain(..begun)),
			None => self.roots.extend(root.cloned()),
		}
		self.missing = missing.to_vec();
	}

	/// Know the backup to be without `missing` too, which its next run sends.
	fn add_missing(&mut self, missing: &[Cid]) {
		self.missing.extend_from_slice(missing);
		self.missing.sort();
		self.missing.dedup();
	}
}

/// The files and blobs of a backup being made.
#[derive(Default)]
struct BackupFiles {
	files: BTreeMap<FwdPath, PackageFile>,
	report: TableBackupReport,
}

impl TableBackup {
	/// How many partitions, or blobs, are read or written at once.
	pub(super) const IN_FLIGHT: usize = 8;

	/// The backup of `folder`, whose rows are `tables`, in the repo `pds` is
	/// scoped to: the space of its package's backups.
	pub fn new(tables: TableStore, pds: Pds, folder: BackupOf) -> Self {
		Self {
			tables,
			pds,
			folder,
			partitions: Vec::new(),
			partition_table: None,
			blobs: None,
			earlier: None,
			indexed: Vec::new(),
			#[cfg(feature = "postcard")]
			documents: None,
		}
	}

	/// The backup of `folder`, whose documents are `documents`: every
	/// partition written to by the time it runs, and all they spilled.
	#[cfg(feature = "postcard")]
	pub fn of_documents(
		documents: &TableDocStore,
		pds: Pds,
		folder: BackupOf,
	) -> Self {
		let mut backup = Self::new(documents.tables().clone(), pds, folder)
			.with_partition_table(TableDocStore::PARTITIONS)
			.with_indexed(vec![documents.spec()]);
		backup.documents = Some(documents.clone());
		match documents.blobs() {
			DocBlobs::Store(blobs) => backup.with_blobs(blobs.clone()),
			// in the repo already, which each is asked of
			DocBlobs::Pds(_) => backup,
			// nothing spills
			DocBlobs::None => backup,
		}
	}

	/// Whether `table` is a store's own note, in none of its backups: of them,
	/// or of a sweep of its blobs.
	pub(super) fn is_note(table: &str) -> bool {
		table == BackupMark::table_name() || RowBlobs::is_sweep_note(table)
	}

	/// Back the tables up, sending what the latest backup lacks.
	///
	/// ## Errors
	/// Errors with a [`BackupUnrelated`] where the latest is another store's,
	/// with a [`RecordConflict`] where another run finished first, and as the
	/// reads and the uploads do. The latest backup is then as it was.
	pub async fn run(&self) -> Result<TableBackupReport> {
		if self.tables.is_records_only() {
			bevybail!(
				"{} is kept in an account's repo already, which is its own \
				 backup",
				self.tables.describe()
			);
		}
		if self.pds.scope() == &RepoScope::Public {
			bevybail!(
				"a backup of {} is kept in a space of its package's, never in \
				 the public repo of {}",
				self.tables.describe(),
				self.pds.did()
			);
		}
		let folders = FolderStore::new(self.pds.clone());
		let found = BackedUpTables::read(&folders, &self.folder).await?;
		let latest = found
			.as_ref()
			.map(|found| found.tree.clone())
			.unwrap_or_default();
		let known = self.assert_known(latest.root.as_ref()).await?;

		// everything the backup names, sent before anything names it
		let made = self.back_up(&latest.files, &known.missing).await?;
		let mut report = made.report;
		let edit = folders
			.edit(
				latest.root.as_ref(),
				latest.files.edits_to(&FileIndex(made.files)),
			)
			.await?;
		if found.is_some() && edit.root == latest.root {
			if known.missing != report.missing {
				self.change_mark(|mark| mark.missing = report.missing.clone())
					.await?;
			}
			report.is_unchanged = true;
			return report.xok();
		}

		// a run cut short after its record lands still knows it for its own, as
		// does one another process of the runtime's was faster than
		self.change_mark(|mark| {
			mark.begin(edit.root.as_ref(), &report.missing)
		})
		.await?;
		let taken = Provenance::new([]);
		let (body, precondition) = match found {
			Some(found) => {
				let mut body = found.body;
				body.insert(&taken)?;
				(body, Precondition::Matches(found.record.cid))
			}
			None => (
				EntityBodyRecord::new(BackupRecord::COLLECTION)
					.with(&taken)?
					.with(&self.folder)?,
				Precondition::Absent,
			),
		};
		folders
			.swap::<BackupRecord>(body, &edit, precondition)
			.await?;
		self.change_mark(|mark| mark.end(edit.root.as_ref(), &report.missing))
			.await?;
		report.xok()
	}

	/// Restore the latest backup into these tables and their blob store,
	/// which go on from it, `None` where the folder was never backed up. One
	/// cut short is finished by running it again, and until it is
	/// [`is_restoring`](Self::is_restoring) says so.
	///
	/// ## Errors
	/// Errors as [`BackedUpTables::copy_into`] does, and until it has
	/// succeeded a [`run`](Self::run) is refused.
	pub async fn restore(&self) -> Result<Option<TableRestoreReport>> {
		let Some(backup) =
			BackedUpTables::open(&self.pds, &self.folder).await?
		else {
			return Ok(None);
		};
		self.restore_from(backup).await?.xsome().xok()
	}

	/// [`restore`](Self::restore), from the version of this backup whose files
	/// are the tree at `root`, ie the one a release keeps.
	pub async fn restore_at(&self, root: &Cid) -> Result<TableRestoreReport> {
		let backup = BackedUpTables::at(&self.pds, root).await?;
		self.restore_from(backup).await
	}

	async fn restore_from(
		&self,
		backup: BackedUpTables,
	) -> Result<TableRestoreReport> {
		let mark = self.marked().await?;
		#[cfg(feature = "postcard")]
		if let (true, Some(documents)) = (mark.is_restoring, &self.documents) {
			documents.remove_copies().await?;
		}
		self.write_mark(BackupMark {
			is_restoring: true,
			..mark
		})
		.await?;
		let backup = backup.with_indexed(self.indexed.clone());
		let report =
			backup.copy_into(&self.tables, self.blobs.as_ref()).await?;
		#[cfg(feature = "postcard")]
		if let Some(documents) = &self.documents {
			documents.copy_indexes().await?;
		}
		self.mark(backup.root(), &report.missing).await?;
		report.xok()
	}

	/// Whether a [`restore`](Self::restore) of these tables began and has not
	/// ended, so they hold a part of the backup alone.
	pub async fn is_restoring(&self) -> Result<bool> {
		self.marked().await?.is_restoring.xok()
	}

	/// Give up the latest backup for these tables, which the next
	/// [`run`](Self::run) replaces and a [`remove`](Self::remove) removes:
	/// what it holds and they do not is then lost.
	pub async fn adopt(&self) -> Result {
		let backup = BackedUpTables::open(&self.pds, &self.folder).await?;
		self.write_mark(BackupMark {
			backup: self.uri().to_string().into(),
			roots: backup
				.iter()
				.filter_map(BackedUpTables::root)
				.cloned()
				.collect(),
			is_restoring: false,
			missing: Vec::new(),
			is_given_up: true,
		})
		.await
	}

	/// Whether these tables have made the backup here or were restored from it,
	/// so it is theirs to go on from.
	pub async fn is_begun(&self) -> Result<bool> {
		(!self.marked().await?.roots.is_empty()).xok()
	}

	/// Refuse the latest backup where it is another store's.
	///
	/// ## Errors
	/// Errors with a [`BackupUnrelated`].
	pub async fn assert_own(&self) -> Result {
		let latest = BackedUpTables::open(&self.pds, &self.folder).await?;
		self.assert_known(latest.as_ref().and_then(BackedUpTables::root))
			.await?;
		OK
	}

	/// Read the latest backup back as a restore would, each file and blob to
	/// its end, answering only where it is these tables' own and every one of
	/// them is there whole.
	///
	/// ## Errors
	/// Errors where there is none, as [`assert_own`](Self::assert_own) does, and
	/// where the repo has lost any, which the next [`run`](Self::run) sends
	/// again.
	pub async fn read_back(&self) -> Result {
		let Some(latest) =
			BackedUpTables::open(&self.pds, &self.folder).await?
		else {
			bevybail!("there is no backup at `{}`", self.uri());
		};
		self.assert_known(latest.root()).await?;
		let gone = latest.read_back().await?;
		if gone.is_empty() {
			return OK;
		}
		self.change_mark(|mark| mark.add_missing(&gone)).await?;
		bevybail!(
			"the backup at `{}` has lost {} of its files and blobs, which the \
			 next one sends again",
			self.uri(),
			gone.len()
		)
	}

	/// Know of no restore from this backup, one cut short included: these
	/// tables have since had all of another.
	#[cfg(feature = "postcard")]
	pub(crate) async fn end_restoring(&self) -> Result {
		match self.is_restoring().await? {
			true => self.change_mark(|mark| mark.is_restoring = false).await,
			false => OK,
		}
	}

	/// Remove the latest backup once another holds all these tables do, so
	/// nothing it holds is the last of it, answering where it was.
	///
	/// ## Errors
	/// Errors with a [`BackupUnrelated`] where it is another store's, and with
	/// a [`RecordConflict`] where another run replaced it meanwhile.
	#[cfg(feature = "postcard")]
	pub(crate) async fn retire(&self) -> Result<Option<AtUri>> {
		let folders = FolderStore::new(self.pds.clone());
		let Some(found) = BackedUpTables::read(&folders, &self.folder).await?
		else {
			return Ok(None);
		};
		self.assert_known(found.tree.root.as_ref()).await?;
		self.remove_found(&folders, found).await?.xsome().xok()
	}

	/// Remove the latest backup, with every file and blob nothing else in the
	/// repo keeps, answering where it was, `None` where there is none. What a
	/// release froze of it stays, and these tables are as they were.
	///
	/// ## Errors
	/// Errors with a [`BackupUnrelated`] where it is another store's, since
	/// these tables may lack what it holds, where the blob store beside them
	/// lacks a blob it holds, each then as it was unless they
	/// [gave it up](Self::adopt), and with a [`RecordConflict`] where another
	/// run replaced it meanwhile.
	pub async fn remove(&self) -> Result<Option<AtUri>> {
		let folders = FolderStore::new(self.pds.clone());
		let Some(found) = BackedUpTables::read(&folders, &self.folder).await?
		else {
			return Ok(None);
		};
		let known = self.assert_known(found.tree.root.as_ref()).await?;
		let mut lacking = Vec::new();
		for (path, file) in
			found.tree.files.0.iter().filter(|_| !known.is_given_up)
		{
			if let Some(path) = path.strip_prefix(BackedUpTables::BLOBS)
				&& self.local_blob(&path, &file.blob).await?.is_none()
			{
				lacking.push(file.blob.cid.to_string());
			}
		}
		if !lacking.is_empty() {
			bevybail!(
				"the backup at `{}` holds {} blobs the store beside {} lacks, \
				 so it is not removed until it is given up, ie by `beet \
				 backup/adopt --folder={}`: {}",
				self.uri(),
				lacking.len(),
				self.tables.describe(),
				self.folder.path,
				lacking.join(", ")
			);
		}
		self.remove_found(&folders, found).await?.xsome().xok()
	}

	/// Remove the backup `found`, its record going last so one cut short is
	/// finished by removing it again.
	async fn remove_found(
		&self,
		folders: &FolderStore,
		mut found: TreeRecord,
	) -> Result<AtUri> {
		found.body.remove(&Provenance::DEF);
		folders.remove::<BackupRecord>(&found).await?;
		self.uri().xok()
	}

	/// Refuse a latest backup, its tree at `root`, that these tables neither
	/// made nor were restored from, answering what they remember of it.
	async fn assert_known(&self, root: Option<&Cid>) -> Result<BackupMark> {
		let known = self.marked().await?;
		if let Some(root) = root
			&& !known.roots.contains(root)
		{
			return Err(BackupUnrelated {
				tables: self.tables.describe(),
				backup: self.uri(),
			}
			.into());
		}
		known.xok()
	}

	/// The backup's record.
	fn uri(&self) -> AtUri {
		self.pds.uri(&BackupRecord::COLLECTION, &self.folder.rkey())
	}

	/// What this store remembers of the backup, nothing where it was neither
	/// backed up there nor restored from it.
	async fn marked(&self) -> Result<BackupMark> {
		let backup = SmolStr::from(self.uri().to_string());
		self.tables
			.table::<BackupMark>()
			.get(backup.as_str())
			.await?
			.unwrap_or_else(|| BackupMark {
				backup,
				roots: Vec::new(),
				is_restoring: false,
				missing: Vec::new(),
				is_given_up: false,
			})
			.xok()
	}

	/// Know the backup by `roots` alone, `missing` the blobs it is without.
	async fn mark(
		&self,
		roots: impl IntoIterator<Item = &Cid>,
		missing: &[Cid],
	) -> Result {
		self.write_mark(BackupMark {
			backup: self.uri().to_string().into(),
			roots: roots.into_iter().cloned().collect(),
			is_restoring: false,
			missing: missing.to_vec(),
			is_given_up: false,
		})
		.await
	}

	/// Change what this store remembers of the backup, from what another
	/// process of its runtime left there meanwhile.
	async fn change_mark(
		&self,
		change: impl Send + Sync + Fn(&mut BackupMark),
	) -> Result {
		let table = self.tables.table::<BackupMark>();
		let uri = self.uri().to_string();
		let (table, uri, change) = (&table, uri.as_str(), &change);
		ConflictRetry::default()
			.run(|| async move {
				let found = table.get_with_cid(uri).await?;
				let (mut mark, precondition) = match found {
					Some((mark, cid)) => (mark, Precondition::Matches(cid)),
					None => (self.marked().await?, Precondition::Absent),
				};
				change(&mut mark);
				table.put_if(mark, precondition).await
			})
			.await?;
		OK
	}

	async fn write_mark(&self, mark: BackupMark) -> Result {
		self.tables.table::<BackupMark>().put(mark).await?;
		OK
	}

	/// The partitions the folder's own table lists.
	async fn listed_partitions(&self) -> Result<Vec<PartitionId>> {
		let Some(table) = &self.partition_table else {
			return Vec::new().xok();
		};
		self.tables
			.scan_all(table.clone(), Scan::default().limit(TableCopy::PAGE))
			.await?
			.iter()
			.map(|row| PartitionId::parse(row.key()))
			.collect()
	}

	/// Every partition's files and blobs in the repo, those `latest` holds
	/// not sent again but where they were `missing` as it was made.
	async fn back_up(
		&self,
		latest: &FileIndex,
		missing: &[Cid],
	) -> Result<BackupFiles> {
		let held = latest
			.blobs()
			.filter(|(_, blob)| !missing.contains(&blob.cid))
			.map(|(_, blob)| (blob.cid.clone(), blob.clone()))
			.collect::<HashMap<_, _>>();
		let limit = self.pds.provider().blob_limit().await?;
		let mut partitions = self.partitions.clone();
		partitions.extend(self.listed_partitions().await?);
		partitions.sort();
		partitions.dedup();
		let parts = async_ext::try_join_all_bounded(
			Self::IN_FLIGHT,
			core::iter::once(None)
				.chain(partitions.iter().map(Some))
				.map(|id| self.back_up_partition(id, &held, limit)),
		)
		.await?;
		let mut whole = BackupFiles::default();
		for part in parts {
			whole.files.extend(part.files);
			let (total, part) = (&mut whole.report, part.report);
			total.rows += part.rows;
			total.files += part.files;
			total.sent_files += part.sent_files;
			total.sent_blobs += part.sent_blobs;
			total.sent_bytes += part.sent_bytes;
			total.missing.extend(part.missing);
		}
		whole.report.missing.sort();
		whole.report.missing.dedup();
		whole.xok()
	}

	/// The files and blobs of the partition `id`, the declaration's own for
	/// none, `held` those the repo is known to hold.
	async fn back_up_partition(
		&self,
		id: Option<&PartitionId>,
		held: &HashMap<Cid, BlobRef>,
		limit: Option<u64>,
	) -> Result<BackupFiles> {
		let tables = match id {
			Some(id) => self.tables.partition(id)?,
			None => self.tables.clone(),
		};
		let mut made = BackupFiles::default();
		let mut runs = RowRuns::new(limit);
		let mut named = BTreeMap::<Cid, BlobRef>::new();
		for table in tables.tables().await? {
			if Self::is_note(&table) {
				continue;
			}
			let table = TableSpec::new(table);
			let mut scan = Scan::default().limit(TableCopy::PAGE);
			loop {
				let page = tables.scan(table.clone(), scan.clone()).await?;
				made.report.rows += page.rows.len();
				for row in page.rows {
					// a copy's are kept where its document is
					let is_copy = id.is_none() && self.is_copy(&table, &row);
					for (_, value) in row.row().iter().filter(|_| !is_copy) {
						for blob in BlobRef::all_in(value) {
							named.entry(blob.cid.clone()).or_insert(blob);
						}
					}
					if let Some(run) = runs.push(&table, row) {
						self.send_run(id, &run, held, &mut made).await?;
					}
				}
				match page.cursor {
					Some(cursor) => scan.cursor = Some(cursor),
					None => break,
				}
			}
		}
		if let Some(run) = runs.finish() {
			self.send_run(id, &run, held, &mut made).await?;
		}
		for (cid, blob) in named {
			let path = PartitionId::folder_name(id)?
				.xmap(FwdPath::from)
				.join(&FwdPath::from(&cid));
			let kept = match held.get(&cid) {
				Some(kept) => Some(kept.clone()),
				None => self.send_blob(&path, &blob, &mut made.report).await?,
			};
			let path = BackedUpTables::BLOBS.join(&path);
			match kept {
				Some(kept) => {
					made.files.insert(path, PackageFile::new(kept));
				}
				None => made.report.missing.push(cid),
			}
		}
		made.xok()
	}

	/// Whether `row` of `table`, in the declaration's own partition, is the
	/// copy of a document in another.
	#[cfg_attr(not(feature = "postcard"), allow(unused_variables))]
	fn is_copy(&self, table: &TableSpec, row: &StoredRow) -> bool {
		#[cfg(feature = "postcard")]
		if let Some(documents) = &self.documents {
			return table.name == DocumentRecord::COLLECTION.as_str()
				&& documents.is_copy(row.key());
		}
		false
	}

	/// Add `run` to `made` as the next file of the partition `id`, sending it
	/// unless it is `held`.
	async fn send_run(
		&self,
		id: Option<&PartitionId>,
		run: &[(TableSpec, StoredRow)],
		held: &HashMap<Cid, BlobRef>,
		made: &mut BackupFiles,
	) -> Result {
		let bytes = TableArchive::file(run).await?;
		let path = BackedUpTables::rows_path(id, made.report.files)?;
		let blob = BlobRef::of(&bytes, BackedUpTables::media_type());
		let blob = match held.get(&blob.cid) {
			Some(held) => held.clone(),
			None => {
				made.report.sent_files += 1;
				made.report.sent_bytes += blob.size;
				self.pds.upload_file(&path, bytes, blob.mime_type).await?
			}
		};
		made.report.files += 1;
		made.files.insert(path, PackageFile::new(blob));
		OK
	}

	/// `blob` at its `path` in the store beside the rows, `None` where it is
	/// not there whole.
	async fn local_blob(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
	) -> Result<Option<BlobSource>> {
		let Some(store) = &self.blobs else {
			return Ok(None);
		};
		match BlobSource::open_sized(store, path).await {
			Ok(source) if source.blob_ref().await?.cid == blob.cid => {
				source.xsome().xok()
			}
			// damaged, so no more there than one gone
			Ok(_) => Ok(None),
			Err(err) if BlobStore::is_not_found(&err) => Ok(None),
			Err(err) => Err(err),
		}
	}

	/// Send `blob` from its `path` in the store beside the rows, or leave it
	/// where the repo holds it already, or copy it from the
	/// [`earlier`](Self::with_earlier) one, `None` where none has it whole.
	async fn send_blob(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
		report: &mut TableBackupReport,
	) -> Result<Option<BlobRef>> {
		if let Some(source) = self.local_blob(path, blob).await? {
			let sent = self.pds.upload_blob_from(source, blob).await?;
			report.sent_blobs += 1;
			report.sent_bytes += blob.size;
			return sent.xsome().xok();
		}
		if self.pds.has_blob(blob).await? {
			return blob.clone().xsome().xok();
		}
		let Some(earlier) = &self.earlier else {
			return Ok(None);
		};
		if !earlier.has_blob(blob).await? {
			return Ok(None);
		}
		self.pds.copy_blob(earlier, blob).await?;
		report.sent_blobs += 1;
		report.sent_bytes += blob.size;
		blob.clone().xsome().xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::exports::futures_lite::future;
	use beet_core::prelude::*;
	use table_test::NamedRow;

	fn folder() -> BackupOf {
		BackupOf::new(
			PackageName::parse("todos").unwrap(),
			fwd_path!("threads"),
		)
	}

	/// The space of the package's backups in `pds`.
	async fn space(pds: impl PdsProvider) -> Pds {
		let space = Pds::new(pds).backup_space("todos").unwrap();
		space.create_space().await.unwrap();
		space
	}

	/// The space of the package's backups in a repo of its own.
	async fn temp() -> Pds { space(EmulatorPds::temp()).await }

	fn id(id: &str) -> PartitionId { PartitionId::parse(id).unwrap() }

	/// The partitions [`threads`] writes.
	fn ids() -> Vec<PartitionId> {
		["did:plc:alice", "lobby", "lobby/aside"].map(id).to_vec()
	}

	/// Write a post of `text`, naming `blob`, in the partition of `tables`.
	async fn post(
		tables: &TableStore,
		partition: &str,
		key: &str,
		text: &str,
		blob: Option<&BlobRef>,
	) {
		let mut row = value!({ "text": text, "scale": 0.5 });
		if let Some(blob) = blob {
			row.as_map_mut().unwrap().insert(
				"spilled",
				value!([{ "body": (Value::from_serde(blob).unwrap()) }]),
			);
		}
		tables
			.partition(partition)
			.unwrap()
			.put(
				"posts",
				StoredRow::new(key, Row::from_value(row).unwrap()).unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
	}

	/// Where the blobs of the lobby keep `blob`.
	fn in_lobby(blob: &BlobRef) -> FwdPath {
		fwd_path!("lobby").join(&FwdPath::from(&blob.cid))
	}

	/// Keep `text` among the lobby's of `blobs`.
	async fn spill(blobs: &BlobStore, text: &str) -> BlobRef {
		let blob = BlobRef::of(text.as_bytes(), MediaType::Text);
		blobs
			.insert(&in_lobby(&blob), text.as_bytes().to_vec())
			.await
			.unwrap();
		blob
	}

	/// `tables` holding three threads and a row of its own, a long text in
	/// the blob store answered.
	async fn threads(tables: &TableStore) -> BlobStore {
		let blobs = BlobStore::temp();
		let long = spill(&blobs, "a long text").await;
		tables
			.table::<NamedRow>()
			.put(NamedRow::new("count", 3))
			.await
			.unwrap();
		post(tables, "did:plc:alice", "1", "hello", None).await;
		post(tables, "lobby", "1", "one", None).await;
		post(tables, "lobby", "2", "two", Some(&long)).await;
		post(tables, "lobby/aside", "1", "beside", None).await;
		blobs
	}

	fn memory() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn sqlite() -> TableStore {
		TableStore::new(SqliteStore::memory(format!(
			"table-backup-test-{}",
			FastRandom::default().random::<u64>()
		)))
	}

	fn json() -> TableStore { JsonTableStore::over(BlobStore::temp()).unwrap() }

	/// The backup of `tables` and `blobs` in `pds`.
	fn backup(
		tables: &TableStore,
		blobs: &BlobStore,
		pds: &Pds,
	) -> TableBackup {
		TableBackup::new(tables.clone(), pds.clone(), folder())
			.with_partitions(ids())
			.with_blobs(blobs.clone())
	}

	/// Whether every partition of both holds the same rows.
	async fn agrees(left: &TableStore, right: &TableStore) -> bool {
		for id in core::iter::once(None).chain(ids().into_iter().map(Some)) {
			let scope = |tables: &TableStore| match &id {
				Some(id) => tables.partition(id).unwrap(),
				None => tables.clone(),
			};
			let report = TableVerify::new(scope(left), scope(right))
				.with_tables(vec!["posts".into(), "named_rows".into()])
				.run()
				.await
				.unwrap();
			if !report.agrees() {
				return false;
			}
		}
		true
	}

	/// List enough folders as dropped by the latest backup in `pds` that its
	/// next run retires, beside those its runs did drop.
	async fn list_dropped(pds: &Pds) {
		let mut found =
			BackedUpTables::read(&FolderStore::new(pds.clone()), &folder())
				.await
				.unwrap()
				.unwrap();
		let mut dropped =
			found.body.try_get::<DroppedFolders>().unwrap().unwrap();
		dropped.folders.extend(
			(0..FolderStore::RETIRE_AFTER)
				.map(|index| Cid::raw(index.to_string().as_bytes())),
		);
		found.body.insert(&dropped).unwrap();
		pds.put(&BackupRecord::accept(found.body).unwrap().rkeyed())
			.await
			.unwrap();
	}

	/// What the latest backup in `pds` restores to.
	async fn restored(pds: &Pds) -> (TableStore, BlobStore) {
		let (tables, blobs) = (memory(), BlobStore::temp());
		backup(&tables, &blobs, pds)
			.restore()
			.await
			.unwrap()
			.unwrap()
			.missing
			.xpect_empty();
		(tables, blobs)
	}

	/// A store lost and restored from its backup holds every row and blob it
	/// did, whichever backend either is, and goes on from it.
	#[beet_core::test]
	async fn a_restored_store_is_the_one_lost() {
		let mut roots = HashSet::<Cid>::default();
		for (tables, other) in
			[(memory(), sqlite()), (sqlite(), json()), (json(), memory())]
		{
			let pds = temp().await;
			let blobs = threads(&tables).await;
			let report = backup(&tables, &blobs, &pds).run().await.unwrap();
			report.rows.xpect_eq(5);
			report.sent_files.xpect_eq(4);
			report.sent_blobs.xpect_eq(1);

			let kept = BlobStore::temp();
			let report = backup(&other, &kept, &pds)
				.restore()
				.await
				.unwrap()
				.unwrap();
			report.rows.xpect_eq(5);
			report.blobs.xpect_eq(1);
			agrees(&tables, &other).await.xpect_true();
			BlobVerify::new(blobs, kept.clone())
				.run()
				.await
				.unwrap()
				.agrees()
				.xpect_true();

			// it knows the backup for its own, and has nothing to add
			backup(&other, &kept, &pds)
				.run()
				.await
				.unwrap()
				.is_unchanged
				.xpect_true();
			roots.extend(
				BackedUpTables::open(&pds, &folder())
					.await
					.unwrap()
					.unwrap()
					.root()
					.cloned(),
			);
		}
		// the same rows are the same backup, whatever held them
		roots.len().xpect_eq(1);
	}

	/// A write sends its partition alone, and a removed one leaves.
	#[beet_core::test]
	async fn sends_only_what_changed() {
		let (tables, pds) = (sqlite(), temp().await);
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();
		let report = backup(&tables, &blobs, &pds).run().await.unwrap();
		report.is_unchanged.xpect_true();
		(report.sent_files, report.sent_blobs).xpect_eq((0, 0));

		post(&tables, "lobby", "3", "three", None).await;
		let report = backup(&tables, &blobs, &pds).run().await.unwrap();
		report.is_unchanged.xpect_false();
		report.files.xpect_eq(4);
		(report.sent_files, report.sent_blobs).xpect_eq((1, 0));
		let (held, _) = restored(&pds).await;
		agrees(&tables, &held).await.xpect_true();

		tables
			.partition("lobby/aside")
			.unwrap()
			.remove("posts", "1", Precondition::Any)
			.await
			.unwrap();
		let report = backup(&tables, &blobs, &pds).run().await.unwrap();
		(report.files, report.sent_files).xpect_eq((3, 0));
		BackedUpTables::open(&pds, &folder())
			.await
			.unwrap()
			.unwrap()
			.partitions()
			.unwrap()
			.xpect_eq(vec![id("did:plc:alice"), id("lobby")]);
	}

	/// A thread longer than the repo takes in one blob is several, read back
	/// as one, and a post added to it sends its last file alone.
	#[beet_core::test]
	async fn a_long_partition_is_cut_to_the_repo_limit() {
		const LIMIT: u64 = 128 * 1024;
		let pds = space(EmulatorPds::temp().with_blob_limit(LIMIT)).await;
		let (tables, blobs) = (memory(), BlobStore::temp());
		for index in 0..400 {
			let text = "a line of a post ".repeat(index % 120);
			post(&tables, "lobby", &format!("{index:04}"), &text, None).await;
		}
		let report = backup(&tables, &blobs, &pds).run().await.unwrap();
		(report.files > 3).xpect_true();
		report.sent_files.xpect_eq(report.files);

		post(&tables, "lobby", "0400", "the last", None).await;
		let report = backup(&tables, &blobs, &pds).run().await.unwrap();
		report.sent_files.xpect_eq(1);

		let (held, _) = restored(&pds).await;
		agrees(&tables, &held).await.xpect_true();
		let read = BackedUpTables::open(&pds, &folder())
			.await
			.unwrap()
			.unwrap()
			.partition(Some(&id("lobby")))
			.await
			.unwrap();
		let read = TableStore::new(read);
		read.scan_all("posts", Scan::default())
			.await
			.unwrap()
			.len()
			.xpect_eq(401);
		read.remove("posts", "0400", Precondition::Any)
			.await
			.unwrap_err();
	}

	/// A run stopped at any step leaves the latest backup whole, and the next
	/// goes on.
	#[beet_core::test]
	async fn a_failed_run_leaves_the_last_backup() {
		let emulator = EmulatorPds::temp();
		let pds = space(emulator.clone()).await;
		let faulty = FaultyTableStore::new(InMemoryTableStore::new());
		let tables = TableStore::new(faulty.clone());
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();
		let (first, _) = restored(&pds).await;
		let is_first = async || {
			let (held, _) = restored(&pds).await;
			agrees(&held, &first).await
		};
		post(&tables, "lobby", "3", "three", None).await;

		// the rows cannot be read
		faulty.set_fault(TableOp::Scan, Some(TableFault::Unavailable));
		backup(&tables, &blobs, &pds).run().await.unwrap_err();
		faulty.set_fault(TableOp::Scan, None);
		is_first().await.xpect_true();

		// the repo refuses a file
		let small = space(emulator.with_blob_limit(1024)).await;
		backup(&tables, &blobs, &small)
			.run()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("takes a blob of up to 1024 bytes");
		is_first().await.xpect_true();

		// the process stops as it writes the folders, then the record
		for collection in [FolderRecord::COLLECTION, BackupRecord::COLLECTION] {
			let (gated, gate) = pds.gated(collection);
			future::or(
				async {
					backup(&tables, &blobs, &gated).run().await.unwrap();
					unreachable!("the gate never opens");
				},
				gate.arrived(),
			)
			.await;
			is_first().await.xpect_true();
		}

		backup(&tables, &blobs, &pds).run().await.unwrap();
		let (held, _) = restored(&pds).await;
		agrees(&tables, &held).await.xpect_true();
	}

	/// A run whose record landed as its process stopped is still this store's.
	#[beet_core::test]
	async fn a_run_cut_short_after_it_landed_is_known() {
		let pds = temp().await;
		let faulty = FaultyTableStore::new(InMemoryTableStore::new());
		let tables = TableStore::new(faulty.clone());
		let blobs = threads(&tables).await;
		// the note made before the record is written, and not the one after
		let _ = faulty.clone().with_fault_after(
			TableOp::Put,
			faulty.calls(TableOp::Put) + 1,
			TableFault::Unavailable,
		);
		backup(&tables, &blobs, &pds).run().await.unwrap_err();
		BackedUpTables::open(&pds, &folder())
			.await
			.unwrap()
			.xpect_some();
		faulty.set_fault(TableOp::Put, None);
		backup(&tables, &blobs, &pds)
			.run()
			.await
			.unwrap()
			.is_unchanged
			.xpect_true();
		post(&tables, "lobby", "3", "three", None).await;
		backup(&tables, &blobs, &pds)
			.run()
			.await
			.unwrap()
			.sent_files
			.xpect_eq(1);
	}

	/// A store the latest backup is not of, ie the empty one opened where the
	/// last was lost, never replaces it until told to.
	#[beet_core::test]
	async fn another_store_replaces_nothing() {
		let pds = temp().await;
		let tables = memory();
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();

		let (empty, kept) = (memory(), BlobStore::temp());
		let refused = async |tables: &TableStore| {
			backup(tables, &kept, &pds)
				.run()
				.await
				.unwrap_err()
				.downcast_ref::<BackupUnrelated>()
				.is_some()
		};
		refused(&empty).await.xpect_true();
		// written to since, it is refused the restore too
		post(&empty, "lobby", "9", "a new life", None).await;
		refused(&empty).await.xpect_true();
		backup(&empty, &kept, &pds)
			.restore()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`posts/9`");
		let (held, _) = restored(&pds).await;
		agrees(&tables, &held).await.xpect_true();

		backup(&empty, &kept, &pds).adopt().await.unwrap();
		backup(&empty, &kept, &pds).run().await.unwrap();
		refused(&tables).await.xpect_true();
	}

	/// A restore cut short is finished by another, and until then the store
	/// is backed up nowhere.
	#[beet_core::test]
	async fn a_restore_cut_short_goes_on() {
		let pds = temp().await;
		let tables = memory();
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();

		let part = memory();
		let kept = BlobStore::temp();
		post(&part, "lobby", "1", "one", None).await;
		backup(&part, &kept, &pds).run().await.unwrap_err();
		backup(&part, &kept, &pds)
			.restore()
			.await
			.unwrap()
			.unwrap()
			.rows
			.xpect_eq(4);
		agrees(&tables, &part).await.xpect_true();
	}

	/// A fork opens its original's backup from the original's repo, goes its
	/// own way, and backs up to its own.
	#[beet_core::test]
	async fn a_fork_starts_from_a_backup() {
		let pds = temp().await;
		let tables = memory();
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();

		let own = space(EmulatorPds::new(
			Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap(),
			BlobStore::temp(),
		))
		.await;
		let (forked, kept) = (sqlite(), BlobStore::temp());
		BackedUpTables::open(&pds, &folder())
			.await
			.unwrap()
			.unwrap()
			.copy_into(&forked, Some(&kept))
			.await
			.unwrap()
			.rows
			.xpect_eq(5);
		post(&forked, "lobby", "3", "the fork's", None).await;
		backup(&forked, &kept, &own).run().await.unwrap();

		let (original, _) = restored(&pds).await;
		agrees(&tables, &original).await.xpect_true();
		let (fork, _) = restored(&own).await;
		agrees(&forked, &fork).await.xpect_true();
		agrees(&fork, &original).await.xpect_false();
	}

	/// A blob its store lost is kept from the last backup where that has it,
	/// and named where nothing does, the rest backed up all the same.
	#[beet_core::test]
	async fn a_lost_blob_is_kept_or_named() {
		let pds = temp().await;
		let tables = memory();
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();
		let gone = BlobRef::of(b"never kept", MediaType::Text);
		let damaged = spill(&blobs, "damaged").await;
		blobs
			.insert(&in_lobby(&damaged), b"else".to_vec())
			.await
			.unwrap();
		post(&tables, "lobby", "3", "three", Some(&gone)).await;
		post(&tables, "lobby", "4", "four", Some(&damaged)).await;

		let mut missing = vec![gone.cid, damaged.cid];
		missing.sort();
		for store in [blobs, BlobStore::temp()] {
			backup(&tables, &store, &pds)
				.run()
				.await
				.unwrap()
				.missing
				.xpect_eq(missing.clone());
			let (held, kept) = restored(&pds).await;
			agrees(&tables, &held).await.xpect_true();
			kept.list().await.unwrap().len().xpect_eq(1);
		}

		// one the repo holds for another record, though no store here does
		let elsewhere = BlobRef::of(b"elsewhere", MediaType::Text);
		pds.upload_blob(b"elsewhere".to_vec(), MediaType::Text)
			.await
			.unwrap();
		post(&tables, "lobby", "5", "five", Some(&elsewhere)).await;
		backup(&tables, &BlobStore::temp(), &pds)
			.run()
			.await
			.unwrap()
			.missing
			.xpect_eq(missing);
		let (_, kept) = restored(&pds).await;
		kept.list().await.unwrap().len().xpect_eq(2);
	}

	/// Two processes over one store each know what the other backed up, whichever
	/// was first.
	#[beet_core::test]
	async fn a_run_beaten_by_another_goes_on() {
		let (pds, tables) = (temp().await, memory());
		let blobs = threads(&tables).await;
		let back = backup(&tables, &blobs, &pds);
		let root = |text: &str| {
			Some(BlobRef::of(text.as_bytes(), MediaType::Text).cid)
		};
		let begin = |root: Option<Cid>| {
			let back = &back;
			async move {
				back.change_mark(|mark| mark.begin(root.as_ref(), &[]))
					.await
					.unwrap()
			}
		};
		// beaten to the first backup, and to the one after
		begin(root("beaten")).await;
		back.run().await.unwrap();
		back.marked().await.unwrap().roots.len().xpect_eq(1);
		begin(root("beaten")).await;
		post(&tables, "lobby", "9", "more", None).await;
		back.run().await.unwrap();
		back.marked().await.unwrap().roots.len().xpect_eq(1);

		// another begun before this one ends is known still
		let first = root("first");
		begin(first.clone()).await;
		begin(root("second")).await;
		back.change_mark(|mark| mark.end(first.as_ref(), &[]))
			.await
			.unwrap();
		back.marked()
			.await
			.unwrap()
			.roots
			.xpect_eq(vec![first.clone().unwrap(), root("second").unwrap()]);

		// nor is one that ended before this one forgotten
		let second = root("second");
		for ended in [&second, &first] {
			back.change_mark(|mark| mark.end(ended.as_ref(), &[]))
				.await
				.unwrap();
		}
		back.marked()
			.await
			.unwrap()
			.roots
			.xpect_eq(vec![second.unwrap(), first.unwrap()]);
	}

	/// A blob the repo lost is named by the restore and by every backup of
	/// the store after it, until it is had again.
	#[beet_core::test]
	async fn a_blob_the_repo_lost_stays_named() {
		let repo = BlobStore::temp();
		let did = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
		let pds = space(EmulatorPds::new(did, repo.clone())).await;
		let tables = memory();
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();
		for path in repo.list().await.unwrap() {
			if repo.get(&path).await.unwrap() == b"a long text".as_slice() {
				repo.remove(&path).await.unwrap();
			}
		}

		let gone = vec![BlobRef::of(b"a long text", MediaType::Text).cid];
		let (tables, blobs) = (memory(), BlobStore::temp());
		let back = backup(&tables, &blobs, &pds);
		back.restore()
			.await
			.unwrap()
			.unwrap()
			.missing
			.xpect_eq(gone.clone());
		for key in ["2", "3"] {
			post(&tables, "did:plc:alice", key, "more", None).await;
			back.run().await.unwrap().missing.xpect_eq(gone.clone());
		}
		spill(&blobs, "a long text").await;
		post(&tables, "did:plc:alice", "4", "more", None).await;
		back.run().await.unwrap().missing.xpect_empty();
		restored(&pds).await;
	}

	/// A folder of documents comes back whole, the large ones and the
	/// partitions gained since the last run with them.
	#[cfg(feature = "postcard")]
	#[beet_core::test]
	async fn restores_documents() {
		use crate::store::document::doc_test::Words;
		let documents =
			|| TableDocStore::temp().with_partition(DocPartition::Child);
		let (first, pds) = (documents(), temp().await);
		let store = DocStore::new(first.clone());
		let run = || async {
			TableBackup::of_documents(&first, pds.clone(), folder())
				.run()
				.await
				.unwrap()
		};
		let write = async |path: FwdPath, words: String| {
			let record = DocumentRecord::default().with(&Words(words)).unwrap();
			store.set(&path, record).await.unwrap();
		};
		// its copy in the listing above names a blob the lobby alone keeps
		write(fwd_path!("lobby/index"), "the lobby ".repeat(20_000)).await;
		write(fwd_path!("lobby/posts/1"), "word ".repeat(40_000)).await;
		run().await.xmap(|report| {
			(report.sent_blobs, report.missing.len()).xpect_eq((2, 0));
		});
		// what a sweep notes is of this store alone
		first.sweep_after(default()).await.unwrap();
		run().await.is_unchanged.xpect_true();
		write(fwd_path!("attic/index"), "the attic".into()).await;
		// its own partition, and the listing above it
		run().await.xmap(|report| {
			(report.sent_files, report.sent_blobs, report.missing.len())
				.xpect_eq((2, 0, 0));
		});

		let second = documents();
		TableBackup::of_documents(&second, pds.clone(), folder())
			.restore()
			.await
			.unwrap()
			.unwrap()
			.blobs
			.xpect_eq(2);
		let read = async |documents: TableDocStore| {
			let store = DocStore::new(documents);
			let mut read = Vec::new();
			// the listing, then each partition
			for folder in ["", "attic", "lobby"] {
				let folder = FwdPath::new(folder).unwrap();
				let found = store
					.list_all::<Words>(DocScan::beneath(folder))
					.await
					.unwrap();
				read.extend(found.into_iter().map(|document| {
					(
						document.path().clone(),
						document.cid().clone(),
						document.value().clone(),
					)
				}));
			}
			read
		};
		let restored = read(second).await;
		restored.len().xpect_eq(5);
		restored.xpect_eq(read(first.clone()).await);
	}

	/// A backup removed leaves nothing of it in the repo but what a release
	/// froze, and its store goes on as it was.
	#[beet_core::test]
	async fn a_removed_backup_leaves_what_a_release_froze() {
		let pds = temp().await;
		let tables = memory();
		let blobs = threads(&tables).await;
		let backup = backup(&tables, &blobs, &pds);
		backup.run().await.unwrap();
		backup.remove().await.unwrap().xpect_some();
		pds.list_refs().await.unwrap().xpect_empty();
		pds.list_blobs().await.unwrap().xpect_empty();

		backup.run().await.unwrap();
		let frozen = BackedUpTables::open(&pds, &folder())
			.await
			.unwrap()
			.unwrap()
			.root()
			.unwrap()
			.clone();
		pds.put_record(
			&ReleaseRecord::COLLECTION,
			Rkeyed::new(
				Rkey::parse("todos:1.0.0").unwrap(),
				EntityBodyRecord::new(ReleaseRecord::COLLECTION)
					.with(&FrozenFolders(
						[(fwd_path!("threads"), frozen.clone())].into(),
					))
					.unwrap()
					.into(),
			),
		)
		.await
		.unwrap();
		post(&tables, "lobby", "3", "since", None).await;
		backup.run().await.unwrap();

		backup.remove().await.unwrap().xpect_some();
		backup.remove().await.unwrap().xpect_none();
		BackedUpTables::open(&pds, &folder())
			.await
			.unwrap()
			.xpect_none();
		let (kept, spilled) = (memory(), BlobStore::temp());
		self::backup(&kept, &spilled, &pds)
			.restore_at(&frozen)
			.await
			.unwrap()
			.missing
			.xpect_empty();

		// the next is a first one
		backup.run().await.unwrap();
		let (held, _) = restored(&pds).await;
		agrees(&tables, &held).await.xpect_true();
	}

	/// A backup holding a blob its store lost is the last of it, so stays.
	#[beet_core::test]
	async fn a_backup_holding_the_last_of_a_blob_stays() {
		let pds = temp().await;
		let tables = memory();
		let blobs = threads(&tables).await;
		backup(&tables, &blobs, &pds).run().await.unwrap();
		for path in blobs.list().await.unwrap() {
			blobs.remove(&path).await.unwrap();
		}
		backup(&tables, &blobs, &pds)
			.remove()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is not removed until it is given up");
		let (held, _) = restored(&pds).await;
		agrees(&tables, &held).await.xpect_true();
		let backup = backup(&tables, &blobs, &pds);
		backup.adopt().await.unwrap();
		backup.remove().await.unwrap().xpect_some();
		pds.list_blobs().await.unwrap().xpect_empty();
	}

	/// A removal cut short is finished by another.
	#[beet_core::test]
	async fn a_removal_cut_short_is_finished() {
		let pds = temp().await;
		let tables = memory();
		let blobs = threads(&tables).await;
		let whole = backup(&tables, &blobs, &pds);
		whole.run().await.unwrap();
		let (gated, gate) = pds.gated(FolderRecord::COLLECTION);
		// stopped before its folders go
		future::or(
			async {
				backup(&tables, &blobs, &gated).remove().await.unwrap();
				unreachable!("the gate never opens");
			},
			gate.arrived(),
		)
		.await;
		pds.list_blobs().await.unwrap().is_empty().xpect_false();
		// what is left of it is no backup
		BackedUpTables::open(&pds, &folder())
			.await
			.unwrap()
			.xpect_none();
		whole.remove().await.unwrap().xpect_some();
		pds.list_refs().await.unwrap().xpect_empty();
		pds.list_blobs().await.unwrap().xpect_empty();
	}

	/// A folder's rows never reach the public repo.
	#[beet_core::test]
	async fn refuses_the_public_repo() {
		backup(&memory(), &BlobStore::temp(), &Pds::temp())
			.run()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("never in the public repo");
	}

	/// Backups replaced leave the repo in time, and the latest never does.
	#[beet_core::test]
	async fn replaced_backups_leave_the_repo() {
		let pds = temp().await;
		let (tables, blobs) = (memory(), BlobStore::temp());
		let run = async |text: &str| {
			post(&tables, "lobby", "1", text, None).await;
			backup(&tables, &blobs, &pds).run().await.unwrap();
			pds.list_blobs().await.unwrap().len()
		};
		for index in 1..=4 {
			run(&format!("text {index}")).await.xpect_eq(index);
		}
		// the folders of the first three go in the next run, and their blobs in
		// the one that retires after it, which still names the fourth's
		list_dropped(&pds).await;
		run("retires").await.xpect_eq(5);
		list_dropped(&pds).await;
		run("lets go").await.xpect_eq(3);
		let (last, _) = restored(&pds).await;
		agrees(&tables, &last).await.xpect_true();
	}
}
