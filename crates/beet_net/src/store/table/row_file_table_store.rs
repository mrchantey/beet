//! Tables as a json file for each row in a [`BlobStore`]: see
//! [`RowFileTableStore`].
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Bound;

/// Tables over the nearest [`BlobStore`] at or above this entity, one json
/// file for each row, for rows kept where people read and version them: two
/// git branches changing two rows change two files, so they merge. Opted into
/// by name, since a blob store alone is never a table store:
///
/// ```html
/// <FsStore path="threads" {RowFileTableStore}/>
/// <FsStore path="." {RowFileTableStore{path:"threads"}}/>
/// ```
///
/// The [`TableStore`] over it lands beside it once the blob store does, and
/// follows it as stores are inserted and removed above. In rust, any blob
/// store value is one through [`RowFileTableStore::over`].
///
/// - **The file**: `<partition>/@<table>/<key>.json`, the declaration's own
///   partition at the top, and a `:` in a key a folder, so a document kept by
///   a [`TableDocStore`] is in the folder it is in, ie `notes/plan.md` in
///   `@org.beet.document/notes/plan.md.json`. The row is pretty json with sorted
///   keys, a byte string `{"$bytes": "<base64>"}`, so a file may be read,
///   diffed and edited by hand, its cid computed as it is read. The key is the
///   file's path alone, so moving a file rekeys its row.
/// - **What a file name cannot hold** is written as its `%XX` bytes, ie
///   a partition `did:plc:abc` as `did%3Aplc%3Aabc`. What a key cannot hold
///   its writer has escaped already, a document's `My plan.md` as
///   `My~20plan.md`. A capital is escaped with them, since a filesystem that
///   ignores case would keep `Plan` and `plan` as one: `%50lan.json`.
/// - **A write costs its own row**, whatever its table holds, and one leaving
///   the row as it is writes nothing.
/// - **A write is atomic**: the file is replaced only while it is the one that
///   was read ([`BlobCondition::Matches`]), and whole or not at all, so a
///   process killed as it writes leaves the row it had. On a filesystem that
///   process leaves an unfinished file no store reads, so have git ignore
///   `*.beet-replacing`.
/// - **It has no atomic batches and no indexes**
///   ([`Capability::AtomicApply`], [`Capability::Indexes`]): nothing replaces
///   two files at once, and finding by a field is a scan. A scan lists the
///   names in its table's folder, or in the one folder its bounds lie in
///   (`posts:` to `posts;`), then reads the rows of its page.
/// - **A file that does not read is an error naming it**, ie one git left
///   conflict markers in, never read as absent nor written over. The other
///   rows still answer, but for a scan reaching it. A file beside them that is
///   no json, ie a `README.md`, is no row and is left alone.
/// - **Its files are not content**: a watched package store it sits in reloads
///   nothing on a write to one.
/// - **It needs conditional writes**, so a blob store without them (a
///   package's files on a PDS, a read-only projection) is refused.
/// - **Its lifecycle is the blob store's**: it is created with it, and
///   [`store_remove`](StoreBackend::store_remove) removes the rows alone,
///   refused where the blob store holds anything else below `path`, and a
///   partition's removes its own and those beneath it.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Get, SetWith, Component, Reflect,
)]
#[reflect(Component, Default)]
pub struct RowFileTableStore {
	/// The folder of the blob store the files are in, its root by default.
	#[set_with(unwrap_option, into)]
	path: Option<FwdPath>,
}

impl RowFileTableStore {
	/// The tables in `blobs`, landing nothing anywhere.
	///
	/// # Errors
	/// Errors where `blobs` has no conditional writes.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let tables = RowFileTableStore::over(BlobStore::temp())?;
	/// tables.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	pub fn over(blobs: BlobStore) -> Result<TableStore> {
		RowFileTableProvider::new(blobs)?
			.xmap(TableStore::new)
			.xok()
	}

	/// The file of the row at `key` in `table` of `partition`, the
	/// declaration's own for `None`.
	///
	/// # Errors
	/// Errors where `table` is no table's name or `key` no key.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let chat = PartitionId::parse("chat").unwrap();
	/// RowFileTableStore::file(Some(&chat), "documents", "posts:3lf2kq7")
	/// 	.unwrap()
	/// 	.xpect_eq(fwd_path!("chat/@documents/posts/3lf2kq7.json"));
	/// ```
	pub fn file(
		partition: Option<&PartitionId>,
		table: impl Into<TableSpec>,
		key: impl Into<TableKey>,
	) -> Result<FwdPath> {
		let key = key.into();
		key.validate()?;
		RowFilePath::table_folder(partition, &table.into())?
			.join(&RowFilePath::of_key(&key)?)
			.xok()
	}
}

impl BlobTables for RowFileTableStore {
	fn tables(&self, blobs: &BlobStore) -> Result<TableStore> {
		match &self.path {
			Some(path) => blobs.with_subfolder(path.clone()),
			None => blobs.clone(),
		}
		.xmap(Self::over)
	}
}

/// The [`TableProvider`] a [`RowFileTableStore`] declares.
#[derive(Debug, Clone)]
pub struct RowFileTableProvider {
	/// The declaration's blob store, whichever the partition.
	blobs: BlobStore,
	partition: Option<PartitionId>,
	/// One writer at a time per file in this process.
	writing: KeyedLocks,
}

impl RowFileTableProvider {
	/// The provider of the tables in `blobs`.
	///
	/// # Errors
	/// Errors where `blobs` has no conditional writes.
	pub fn new(blobs: BlobStore) -> Result<Self> {
		if !blobs.conditional_writes() {
			bevybail!(
				"a `RowFileTableStore` needs a blob store with conditional \
				 writes, which `{}` has none of: declare it over another \
				 one, ie `<FsStore path=\"..\" {{RowFileTableStore}}/>`, or a \
				 table store of its own, ie `<SqliteStore path=\"..\"/>`",
				blobs.describe()
			);
		}
		Self {
			blobs,
			partition: None,
			writing: default(),
		}
		.xok()
	}

	/// The folder this partition's tables are in.
	fn folder(&self) -> Result<FwdPath> {
		RowFilePath::partition_folder(self.partition.as_ref())
	}

	/// The folder of `table` in this partition.
	fn table_folder(&self, table: &TableSpec) -> Result<FwdPath> {
		RowFilePath::table_folder(self.partition.as_ref(), table)
	}

	/// The row in `file` as it is now, `None` where there is no file.
	async fn read(
		&self,
		file: &FwdPath,
		key: &TableKey,
	) -> Result<Option<StoredRow>> {
		self.blobs
			.get_versioned(file)
			.await?
			.map(|(bytes, _)| self.parse(file, key, &bytes))
			.transpose()
	}

	/// The row at `key` whose `file` holds `bytes`.
	fn parse(
		&self,
		file: &FwdPath,
		key: &TableKey,
		bytes: &[u8],
	) -> Result<StoredRow> {
		core::str::from_utf8(bytes)
			.map_err(BevyError::from)
			.and_then(Row::parse_json)
			.and_then(|row| StoredRow::new(key, row))
			.map_err(|err| {
				UnreadRow {
					key: key.clone(),
					file: file.clone(),
					store: self.blobs.describe(),
					error: BevyhowError::unlocated(&err.to_string()),
				}
				.into()
			})
	}

	/// Leave `row` at `key` in `table`, or nothing for `None`, where
	/// `precondition` holds, checked again of what another writer left where
	/// one came between.
	async fn write(
		&self,
		table: &TableSpec,
		key: &TableKey,
		row: Option<StoredRow>,
		precondition: Precondition,
	) -> Result {
		let file = self.table_folder(table)?.join(&RowFilePath::of_key(key)?);
		self.blobs
			.rewrite(&file, &self.writing, |bytes| {
				let found = bytes
					.map(|bytes| self.parse(&file, key, &bytes))
					.transpose()?;
				let found = found.as_ref().map(StoredRow::cid);
				TableError::check(&precondition, &table.name, key, found)?;
				match &row {
					row if row.as_ref().map(StoredRow::cid) == found => {
						BlobRewrite::Keep
					}
					Some(row) => BlobRewrite::Write(Self::to_json_bytes(row)),
					None => BlobRewrite::Remove,
				}
				.xok()
			})
			.await
	}

	/// The file `row` is written as.
	fn to_json_bytes(row: &StoredRow) -> Bytes {
		let mut text = row.row().clone().into_json_form().to_json_pretty();
		text.push('\n');
		Bytes::from(text)
	}

	/// The keys of `table` within `scan`'s bounds, in order, no row read.
	async fn keys(
		&self,
		table: &TableSpec,
		scan: &Scan,
	) -> Result<Vec<TableKey>> {
		let table_folder = self.table_folder(table)?;
		let folder = RowFilePath::scanned_folder(scan)?;
		let mut keys = self
			.blobs
			.with_subfolder(table_folder.join(&folder))
			.list()
			.await?
			.into_iter()
			.map(|file| folder.join(&file))
			.filter(RowFilePath::is_json)
			.map(|file| {
				RowFilePath::key(&file).map_err(|err| {
					bevyhow!(
						"`{}` in `{}`: {err}",
						table_folder.join(&file),
						self.blobs.describe()
					)
				})
			})
			.collect::<Result<Vec<_>>>()?;
		keys.retain(|key| scan.contains(key));
		keys.sort();
		keys.xok()
	}

	/// The row files of this partition and those beneath it, refused where
	/// anything else is among them.
	async fn row_files(&self) -> Result<Vec<FwdPath>> {
		let folder = self.folder()?;
		let files = match folder.is_empty() {
			true => self.blobs.list().await?,
			false => self
				.blobs
				.with_subfolder(folder.clone())
				.list()
				.await?
				.into_iter()
				.map(|file| folder.join(&file))
				.collect(),
		};
		if let Some(other) =
			files.iter().find(|file| !RowFilePath::is_row(file))
		{
			bevybail!(
				"refusing to remove the rows in `{}`: it holds `{other}`, \
				 which is not one of them. Give the `RowFileTableStore` a \
				 `path` of its own, or remove the blob store itself",
				self.describe()
			);
		}
		files.xok()
	}
}

impl StoreBackend for RowFileTableProvider {
	fn id(&self) -> &'static str { "row-files" }

	fn describe(&self) -> String {
		match &self.partition {
			Some(partition) => {
				format!(
					"row-files:{}/{partition}",
					self.blobs.describe_folder()
				)
			}
			None => format!("row-files:{}", self.blobs.describe_folder()),
		}
	}

	fn region(&self) -> Option<String> { self.blobs.region() }

	fn browser_database(&self) -> Option<SmolStr> {
		self.blobs.browser_database()
	}

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.blobs.store_exists()
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.blobs.store_create()
	}

	/// Every row, refused where the blob store holds anything else, or a
	/// partition's own and those beneath it.
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			for file in this.row_files().await? {
				this.blobs.remove(&file).await?;
			}
			OK
		})
	}
}

impl TableProvider for RowFileTableProvider {
	/// Beside the files of its rows.
	#[cfg(all(feature = "json", feature = "postcard"))]
	fn document_blobs(&self) -> Option<DocBlobs> {
		DocBlobs::beside(&self.blobs).xsome()
	}

	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		Ok(Box::new(Self {
			blobs: self.blobs.clone(),
			writing: self.writing.clone(),
			partition: Some(match &self.partition {
				Some(parent) => parent.join(id),
				None => id.clone(),
			}),
		}))
	}

	/// None of them: nothing replaces two files at once, and nothing is kept
	/// beside the rows to find one by.
	fn supports(&self, _capability: Capability) -> bool { false }

	fn holds_blob(&self, event: &BlobEvent) -> bool {
		// a row's path says it is one, wherever these tables are in the store
		// the event is of
		let path = event.root_relative_path();
		let mut rest = Some(path.as_str());
		core::iter::from_fn(|| {
			let path = rest?;
			rest = path.split_once('/').map(|(_, rest)| rest);
			Some(path)
		})
		.filter_map(|path| FwdPath::new(path).ok())
		.any(|path| {
			RowFilePath::is_row(&path)
				&& self.blobs.matches_object(event, &path)
		})
	}

	fn watch_paths(&self) -> Vec<AbsPath> {
		self.blobs.watch_dir().into_iter().collect()
	}

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let this = self.clone();
		let table = table.clone();
		let key = key.clone();
		Box::pin(async move {
			let file =
				this.table_folder(&table)?.join(&RowFilePath::of_key(&key)?);
			this.read(&file, &key).await
		})
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let table = table.clone();
		Box::pin(async move {
			let key = row.key().clone();
			this.write(&table, &key, Some(row), precondition).await
		})
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let table = table.clone();
		let key = key.clone();
		Box::pin(
			async move { this.write(&table, &key, None, precondition).await },
		)
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let this = self.clone();
		Box::pin(async move {
			let folder = this.folder()?;
			let mut tables = Vec::new();
			for name in this.blobs.list_folder(&folder).await?.folders {
				let Some(table) = RowFilePath::table(&name) else {
					continue;
				};
				// a folder outlives its last row on a filesystem
				if !this.keys(&table, &Scan::default()).await?.is_empty() {
					tables.push(table.name);
				}
			}
			tables.sort();
			tables.xok()
		})
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let this = self.clone();
		let table = table.clone();
		Box::pin(async move {
			let scan = scan.after_key_cursor();
			let keys = this.keys(&table, &scan).await?;
			// its cursor the last key asked for, whether or not its row is
			// still there
			let page = TablePage::from_sorted(keys, &scan, |key| key);
			let folder = this.table_folder(&table)?;
			let rows = async_ext::try_join_all_bounded(
				BlobStore::GET_ALL_CONCURRENCY,
				page.rows.iter().map(|key| async {
					let file = folder.join(&RowFilePath::of_key(key)?);
					this.read(&file, key).await
				}),
			)
			.await?
			.into_iter()
			.flatten()
			.collect();
			ScanPage {
				rows,
				cursor: page.cursor,
			}
			.xok()
		})
	}
}

/// A row whose file holds something else, ie one git left conflict markers in.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{file}` in `{store}` is not a row: {error}")]
pub(crate) struct UnreadRow {
	/// The row's key.
	pub key: TableKey,
	/// Its file, from the root of the blob store.
	pub file: FwdPath,
	/// The blob store ([`BlobStore::describe`]), which may name a disk's path.
	pub store: String,
	/// What is wrong in the file.
	pub error: String,
}

impl UnreadRow {
	/// What is wrong and in which file, and nothing of where the store is.
	pub fn reason(&self) -> String {
		format!("`{}` is not a row: {}", self.file, self.error)
	}
}

/// Where a [`RowFileTableStore`] keeps a row, `<partition>/@<table>/<key>.json`,
/// one path for each key and one key for each path.
struct RowFilePath;

impl RowFilePath {
	/// The extension of every row's file, the last segment of its key before
	/// it.
	const EXTENSION: &'static str = ".json";
	/// What begins a table's folder, which no partition's segment holds
	/// ([`PartitionId`]), so a partition is never taken for a table.
	const TABLE: char = '@';
	const SEPARATOR: char = TableKey::FOLDER;
	const PAST_SEPARATOR: char = TableKey::PAST_FOLDER;
	/// The segment of a key naming nothing, ie the last of `posts:`, which is
	/// no escape and so is written for nothing else.
	const EMPTY: &'static str = "%";
	/// What a file name may not hold on every filesystem git checks out to.
	const RESERVED: &'static str = "/\\:*?\"<>|";

	/// The folder of `partition`, the declaration's own for `None`.
	fn partition_folder(partition: Option<&PartitionId>) -> Result<FwdPath> {
		partition
			.into_iter()
			.flat_map(PartitionId::segments)
			.xmap(Self::folder_of)
	}

	/// The folder of `table` in `partition`.
	fn table_folder(
		partition: Option<&PartitionId>,
		table: &TableSpec,
	) -> Result<FwdPath> {
		table.check_name()?;
		Self::partition_folder(partition)?
			.join(&FwdPath::new(format!("{}{}", Self::TABLE, table.name))?)
			.xok()
	}

	/// The table whose folder is named `folder`, if one's is.
	fn table(folder: &str) -> Option<TableSpec> {
		folder
			.strip_prefix(Self::TABLE)
			.map(TableSpec::new)
			.filter(|table| table.check_name().is_ok())
	}

	/// The file of `key` in its table's folder.
	fn of_key(key: &TableKey) -> Result<FwdPath> {
		let (folder, name) = match key.rsplit_once(Self::SEPARATOR) {
			Some((folder, name)) => (Some(folder), name),
			None => (None, key.as_str()),
		};
		let file = FwdPath::new(format!(
			"{}{}",
			Self::encode(name, false),
			Self::EXTENSION
		))?;
		match folder {
			Some(folder) => {
				Self::folder_of(folder.split(Self::SEPARATOR))?.join(&file)
			}
			None => file,
		}
		.xok()
	}

	/// Each of `segments` as a folder in the one before.
	fn folder_of<'a>(
		segments: impl IntoIterator<Item = &'a str>,
	) -> Result<FwdPath> {
		segments
			.into_iter()
			.map(|segment| Self::encode(segment, true))
			.collect::<Vec<_>>()
			.join("/")
			.xmap(FwdPath::new)
	}

	/// The key whose file in its table's folder is `file`.
	///
	/// # Errors
	/// Errors where no key's is, naming the file its row would be in.
	fn key(file: &FwdPath) -> Result<TableKey> {
		let name = file
			.as_str()
			.strip_suffix(Self::EXTENSION)
			.unwrap_or(file.as_str());
		let key = name
			.split('/')
			.map(|segment| match segment {
				Self::EMPTY => SmolStr::default(),
				segment => percent_ext::decode(segment, false),
			})
			.collect::<Vec<_>>()
			.join(&Self::SEPARATOR.to_string())
			.xmap(TableKey::from);
		key.validate()?;
		let expected = Self::of_key(&key)?;
		if expected != *file {
			bevybail!("no row is kept there, `{key}` being in `{expected}`");
		}
		key.xok()
	}

	/// Whether `file` is a json file, and so a row's or a mistake.
	fn is_json(file: &FwdPath) -> bool {
		file.as_str().ends_with(Self::EXTENSION)
	}

	/// Whether `file` is a row's, in any table of any partition.
	fn is_row(file: &FwdPath) -> bool {
		let segments = file.segments();
		segments
			.iter()
			.position(|segment| segment.starts_with(Self::TABLE))
			.is_some_and(|table_index| {
				let (partition, rest) = segments.split_at(table_index);
				partition.iter().all(|segment| {
					PartitionId::parse(&percent_ext::decode(segment, false))
						.is_ok_and(|id| {
							Self::encode(id.as_str(), true) == *segment
						})
				}) && Self::table(rest[0]).is_some()
					&& FwdPath::new(rest[1..].join("/")).is_ok_and(|file| {
						Self::is_json(&file) && Self::key(&file).is_ok()
					})
			})
	}

	/// `segment` as a file or folder name on any filesystem: what a name may
	/// not hold escaped, and the dots and spaces that would hide it, climb out
	/// of its folder or be dropped from its end. A folder named as a file is
	/// has its extension escaped too, so `a.json/b` is never beneath the file
	/// of `a`.
	fn encode(segment: &str, is_folder: bool) -> String {
		if segment.is_empty() {
			return Self::EMPTY.into();
		}
		let encode = |part| percent_ext::encode_name(part, Self::RESERVED);
		match segment.strip_suffix(Self::EXTENSION).filter(|_| is_folder) {
			// its dot escaped, being the first of what is encoded
			Some(stem) => {
				format!("{}{}", encode(stem), encode(Self::EXTENSION))
			}
			None => encode(segment),
		}
	}

	/// The deepest folder every key within `scan`'s bounds is beneath, ie
	/// `posts` for `posts:` to `posts;`, the table's own where none is.
	fn scanned_folder(scan: &Scan) -> Result<FwdPath> {
		let (Bound::Included(start) | Bound::Excluded(start)) = &scan.start
		else {
			return FwdPath::default().xok();
		};
		start
			.rmatch_indices(Self::SEPARATOR)
			.map(|(end, _)| &start.as_str()[..end])
			.find(|folder| {
				// the first key past the folder
				let past =
					TableKey::from(format!("{folder}{}", Self::PAST_SEPARATOR));
				match &scan.end {
					Bound::Included(end) => *end < past,
					Bound::Excluded(end) => *end <= past,
					Bound::Unbounded => false,
				}
			})
			.map(|folder| Self::folder_of(folder.split(Self::SEPARATOR)))
			.unwrap_or_else(|| FwdPath::default().xok())
	}
}

#[cfg(test)]
mod test {
	use super::RowFilePath;
	use crate::prelude::*;
	#[cfg(feature = "postcard")]
	use crate::store::document::doc_test;
	use beet_core::prelude::*;

	/// A row holding `text`, as a document's would.
	fn text_row(key: &str, text: &str) -> StoredRow {
		StoredRow::new(key, Row::from_value(value!({ "text": text })).unwrap())
			.unwrap()
	}

	async fn put_text(tables: &TableStore, key: &str, text: &str) {
		tables
			.put("documents", text_row(key, text), Precondition::Any)
			.await
			.unwrap();
	}

	async fn text(tables: &TableStore, key: &str) -> Option<String> {
		tables
			.get("documents", key)
			.await
			.unwrap()
			.map(|row| row.row().field("text").unwrap().to_string())
	}

	#[beet_core::test]
	async fn memory_store() {
		table_test::run(RowFileTableStore::over(BlobStore::temp()).unwrap())
			.await;
	}

	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn fs_store() {
		let dir = TempDir::new_ws().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		table_test::run(RowFileTableStore::over(store).unwrap()).await;
	}

	#[beet_core::test]
	async fn removes_a_partition_alone() {
		table_test::removes_a_partition_alone(
			&RowFileTableStore::over(BlobStore::temp()).unwrap(),
		)
		.await;
	}

	/// Every key has a file of its own that names it back, whatever it holds.
	#[beet_core::test]
	fn a_file_names_its_key() {
		for (key, expected) in [
			("a", "a.json"),
			("posts:3lf2kq7", "posts/3lf2kq7.json"),
			("notes on 日本.md", "notes on 日本.md.json"),
			("a/b", "a%2Fb.json"),
			// a row beside the folder of others, whatever it is called
			("a.json", "a.json.json"),
			("a.json:b", "a%2Ejson/b.json"),
			("a.JSON:b", "a.%4A%53%4F%4E/b.json"),
			// two that a disk ignoring case would keep as one
			("Notes:a", "%4Eotes/a.json"),
			("notes:A", "notes/%41.json"),
			("É", "%C3%89.json"),
			// a device of Windows'
			("aux", "%61ux.json"),
			// nothing climbs out, hides or goes missing
			("..:a", "%2E%2E/a.json"),
			(".", "%2E.json"),
			(".git:config", "%2Egit/config.json"),
			("a. :b ", "a.%20/b%20.json"),
			(":", "%/%.json"),
			("::a:", "%/%/a/%.json"),
			// an escape is no escape of another key
			("%2e", "%252e.json"),
			("%", "%25.json"),
			("a\\b", "a%5Cb.json"),
		] {
			let key = TableKey::from(key);
			let file = RowFilePath::of_key(&key).unwrap();
			file.as_str().xpect_eq(expected);
			RowFilePath::key(&file).unwrap().xpect_eq(key);
			RowFilePath::is_row(&fwd_path!("@documents").join(&file))
				.xpect_true();
		}
		for file in ["a%3Ab.json", ".a.json", "%61.json", "a:b.json"] {
			RowFilePath::key(&FwdPath::new(file).unwrap()).unwrap_err();
		}
	}

	/// A row is one pretty file with sorted keys, at a path a person reads.
	#[beet_core::test]
	async fn layout() {
		let blobs = BlobStore::temp();
		let tables = RowFileTableStore::over(blobs.clone()).unwrap();
		let row = value!({
			"score": 0.1,
			"body": (Value::Bytes(b"hi".to_vec()))
		});
		tables
			.put(
				"documents",
				StoredRow::new("a:b", Row::from_value(row).unwrap()).unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
		let child = tables
			.partition("did:plc:abc")
			.unwrap()
			.partition("child")
			.unwrap();
		put_text(&child, "x", "hi").await;
		let mut files = blobs.list().await.unwrap();
		files.sort();
		files.xpect_eq(vec![
			fwd_path!("@documents/a/b.json"),
			fwd_path!("did%3Aplc%3Aabc/child/@documents/x.json"),
		]);
		blobs
			.get(&files[0])
			.await
			.unwrap()
			.xmap(|bytes| String::from_utf8(bytes.to_vec()).unwrap())
			.xpect_eq(
				r#"{
  "body": {
    "$bytes": "aGk"
  },
  "score": 0.1
}
"#,
			);
		tables.tables().await.unwrap().xpect_eq(vec!["documents"]);
		// a removed row takes its file
		child
			.remove("documents", "x", Precondition::Any)
			.await
			.unwrap();
		blobs.list().await.unwrap().len().xpect_eq(1);
	}

	/// Rows in folders scan as one table in key order, and a scan of one
	/// folder answers its own alone.
	#[beet_core::test]
	async fn scans_a_folder() {
		let tables = RowFileTableStore::over(BlobStore::temp()).unwrap();
		let keys = ["a", "posts", "posts:1", "posts:2", "posts:2:x", "posts;"];
		for key in keys.iter().rev() {
			put_text(&tables, key, key).await;
		}
		let scan = async |scan: Scan| {
			tables
				.scan_all("documents", scan)
				.await
				.unwrap()
				.iter()
				.map(|row| row.key().to_string())
				.collect::<Vec<_>>()
		};
		scan(Scan::default()).await.xpect_eq(keys.to_vec());
		let posts = || Scan::default().from("posts:").before("posts;");
		RowFilePath::scanned_folder(&posts())
			.unwrap()
			.xpect_eq(fwd_path!("posts"));
		scan(posts()).await.xpect_eq(keys[2..5].to_vec());
		// a page at a time, from wherever the last stopped
		scan(posts().limit(1)).await.xpect_eq(keys[2..5].to_vec());
		scan(posts().limit(1).reverse()).await.xpect_eq(vec![
			"posts:2:x",
			"posts:2",
			"posts:1",
		]);
		// bounds in no one folder list the table
		let across = Scan::default().from("posts:1").through("posts;");
		RowFilePath::scanned_folder(&across)
			.unwrap()
			.xpect_eq(default());
		scan(across).await.xpect_eq(keys[2..].to_vec());
	}

	/// A file edited by hand is its row, one that is not a row is an error
	/// naming it and never written over, and one that is no json is ignored.
	#[beet_core::test]
	async fn reads_a_hand_written_file() {
		let blobs = BlobStore::temp();
		let tables = RowFileTableStore::over(blobs.clone()).unwrap();
		let file = fwd_path!("@documents/a.json");
		put_text(&tables, "b", "fine").await;
		blobs
			.insert(&fwd_path!("@documents/README.md"), "# Notes")
			.await
			.unwrap();
		blobs.insert(&file, r#"{"text":"by hand"}"#).await.unwrap();
		text(&tables, "a").await.unwrap().xpect_eq("by hand");
		// written as it already is, its author's formatting stands
		put_text(&tables, "a", "by hand").await;
		let conflicted = "<<<<<<< HEAD\n{\n=======\n>>>>>>> other\n";
		blobs
			.get(&file)
			.await
			.unwrap()
			.xpect_eq(r#"{"text":"by hand"}"#.to_string());
		for body in [conflicted, "[]"] {
			blobs.insert(&file, body).await.unwrap();
			for err in [
				tables.get("documents", "a").await.unwrap_err(),
				tables
					.put("documents", text_row("a", "new"), Precondition::Any)
					.await
					.unwrap_err(),
				tables
					.scan_all("documents", Scan::default())
					.await
					.unwrap_err(),
			] {
				err.to_string()
					.xpect_contains("`@documents/a.json`")
					.xpect_contains("is not a row");
			}
			blobs.get(&file).await.unwrap().xpect_eq(body.to_string());
			// the others still answer
			text(&tables, "b").await.unwrap().xpect_eq("fine");
		}
		// one named for no key is refused too, naming where its row would be
		blobs.remove(&file).await.unwrap();
		blobs
			.insert(&fwd_path!("@documents/a%2fb.json"), "{}")
			.await
			.unwrap();
		tables
			.scan_all("documents", Scan::default())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`@documents/a%2fb.json`")
			.xpect_contains("`a%2Fb.json`");
	}

	/// What it lacks is refused by name, and a blob store that cannot check a
	/// write is refused naming the fix.
	#[beet_core::test]
	async fn refuses_what_it_lacks() {
		let tables = RowFileTableStore::over(BlobStore::temp()).unwrap();
		for capability in Capability::ALL {
			tables.supports(capability).xpect_false();
		}
		tables
			.table::<table_test::IndexedRow>()
			.scan_index("by_rank", IndexScan::default())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("row-files:")
			.xpect_contains("does not support secondary indexes");
		RowFileTableStore::over(BlobStore::new(PdsStore::new(
			Pds::temp(),
			PackageName::parse("todos").unwrap(),
			PackageVariant::Branch(BranchName::MAIN),
		)))
		.unwrap_err()
		.to_string()
		.xpect_contains("conditional writes")
		.xpect_contains("RowFileTableStore")
		.xpect_contains("SqliteStore");
	}

	/// Removing the tables beside anything else is refused, naming it.
	#[beet_core::test]
	async fn remove_refuses_what_is_no_row() {
		for path in ["notes.json", "chat/@documents/README.md"] {
			let blobs = BlobStore::temp();
			let tables = RowFileTableStore::over(blobs.clone()).unwrap();
			put_text(&tables, "a", "one").await;
			blobs
				.insert(&FwdPath::new(path).unwrap(), "{}")
				.await
				.unwrap();
			tables
				.store_remove()
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(path)
				.xpect_contains("`path` of its own");
			blobs.list().await.unwrap().len().xpect_eq(2);
		}
	}

	/// A declaration lands over its blob store, and tells the rows in it, in
	/// whichever partition, from the content beside them.
	#[beet_core::test]
	fn is_declared_over_a_blob_store() {
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let entity = world
			.spawn((
				InMemoryBlobStore::named("site"),
				RowFileTableStore::default().with_path(fwd_path!("threads")),
			))
			.flush();
		let tables = world.get::<TableStore>(entity).unwrap();
		tables.describe().xpect_starts_with("row-files:memory:site");
		let blobs = world.get::<BlobStore>(entity).unwrap();
		let holds = |path: &str| {
			tables.holds_blob(&BlobEvent::new(
				blobs.clone(),
				FwdPath::new(path).unwrap(),
				BlobEventKind::Changed,
			))
		};
		holds("threads/@documents/a.json").xpect_true();
		holds("threads/chat/@documents/posts/a.json").xpect_true();
		holds("threads/chat/index.md").xpect_false();
		holds("routes/@documents/a.json").xpect_false();
	}

	/// Documents over it answer as over any store with no batches, each a file
	/// at its path.
	#[cfg(feature = "postcard")]
	#[beet_core::test]
	async fn documents() {
		for partition in [DocPartition::Whole, DocPartition::Child] {
			let blobs = BlobStore::temp();
			let docs = DocStore::new(
				TableDocStore::new(
					RowFileTableStore::over(blobs.clone()).unwrap(),
					DocBlobs::Store(BlobStore::temp()),
				)
				.with_partition(partition),
			);
			doc_test::run(docs.clone()).await;
			let path = fwd_path!("chat/posts/3lf2kq7");
			docs.create(&path, doc_test::words("hi")).await.unwrap();
			blobs
				.exists(&match partition {
					DocPartition::Whole => {
						fwd_path!("@org.beet.document/chat/posts/3lf2kq7.json")
					}
					DocPartition::Child => {
						fwd_path!("chat/@org.beet.document/posts/3lf2kq7.json")
					}
				})
				.await
				.unwrap()
				.xpect_true();
			// a batch of two is refused by name
			let set = |name: &str| {
				DocWrite::set(
					FwdPath::new(format!("chat/posts/{name}")).unwrap(),
					doc_test::words(name),
					Precondition::Any,
				)
			};
			docs.apply(vec![set("a"), set("b")])
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("does not support atomic batches");
		}
	}

	/// An entry gives a folder of its package's documents a folder of files, a
	/// long document's text beside them.
	#[cfg(feature = "postcard")]
	#[beet_core::test]
	async fn backs_a_folder_of_documents() {
		for (partition, short, long) in [
			(
				DocPartition::Whole,
				"@org.beet.document/one.json",
				"@org.beet.document/%4Dy~20plan/a.json",
			),
			(
				DocPartition::Child,
				"@org.beet.document/one.json",
				"%4Dy~20plan/@org.beet.document/a.json",
			),
		] {
			let mut world = (AsyncPlugin, StorePlugin).into_world();
			let root = world
				.spawn((
					PackageStore::root(BlobStore::temp()),
					DocStore::new(TableDocStore::temp()),
				))
				.id();
			let store = world
				.spawn((
					ChildOf(root),
					InMemoryBlobStore::named("issues"),
					RowFileTableStore::default(),
				))
				.flush();
			world.spawn((ChildOf(root), DocFolder {
				path: fwd_path!("issues"),
				store: Some(store),
				partition,
				..default()
			}));
			world
				.run_async_local_then(
					async move |world: AsyncWorld| -> Result {
						let docs =
							DocStoreQuery::resolve(&world.entity(root)).await?;
						for (path, len) in
							[("issues/one", 5), ("issues/My plan/a", 90_000)]
						{
							let path = FwdPath::new(path)?;
							let words = doc_test::words("w".repeat(len));
							docs.create(&path, words).await?;
						}
						OK
					},
				)
				.await
				.unwrap();
			let files = world
				.get::<BlobStore>(store)
				.unwrap()
				.list()
				.await
				.unwrap()
				.into_iter()
				.map(|file| file.to_string())
				.collect::<Vec<_>>();
			for file in [short, long] {
				files.iter().any(|found| found == file).xpect_true();
			}
			files
				.iter()
				.filter(|file| file.starts_with("blobs/"))
				.count()
				.xpect_eq(1);
		}
	}

	/// Two git branches each changing and adding documents of their own merge
	/// cleanly, a long one's blob among them, and two changing one document
	/// conflict in its file alone.
	#[cfg(all(
		feature = "fs",
		feature = "postcard",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn git_merges_two_documents() {
		use crate::store::git_ext::test::git;
		let dir = TempDir::new().unwrap();
		let blobs = BlobStore::new(FsStore::new(dir.path().clone()));
		let docs = DocStore::new(TableDocStore::new(
			RowFileTableStore::over(blobs.with_subfolder(fwd_path!("docs")))
				.unwrap(),
			DocBlobs::Store(blobs.with_subfolder(fwd_path!("blobs"))),
		));
		let path = |name: &str| FwdPath::new(format!("issues/{name}")).unwrap();
		let set = async |name: &str, words: &str| {
			docs.set(&path(name), doc_test::words(words)).await.unwrap();
		};
		let words = async |name: &str| {
			docs.get::<doc_test::Words>(&path(name))
				.await
				.unwrap()
				.unwrap()
				.0
				.clone()
		};
		let commit = |message: &str| {
			git(&dir, &["add", "."]);
			git(&dir, &["commit", "-q", "--no-verify", "-m", message]);
		};
		// longer than its row holds
		let long = |branch: &str| branch.repeat(20_000);
		git(&dir, &["init", "-q", "-b", "main"]);
		set("one", "first").await;
		set("two", "second").await;
		commit("initial");
		for (branch, changed, added) in
			[("left", "one", "three"), ("right", "two", "four")]
		{
			git(&dir, &["checkout", "-q", "-b", branch, "main"]);
			set(changed, branch).await;
			set(added, &long(branch)).await;
			commit(branch);
		}
		git(&dir, &["merge", "-q", "--no-edit", "left"]);
		git(&dir, &["status", "--porcelain"]).xpect_eq("");
		words("one").await.xpect_eq("left");
		words("two").await.xpect_eq("right");
		words("three").await.xpect_eq(long("left"));
		words("four").await.xpect_eq(long("right"));

		// one document changed by both is a person's to settle, and says so
		for branch in ["first", "second"] {
			git(&dir, &["checkout", "-q", "-b", branch, "right"]);
			set("one", branch).await;
			commit(branch);
		}
		ChildProcess::new("git")
			.with_args(["merge", "-q", "first"])
			.with_cwd(dir.path().clone())
			.run_stdout()
			.unwrap_err();
		git(&dir, &["diff", "--name-only", "--diff-filter=U"])
			.xpect_eq("docs/@org.beet.document/issues/one.json");
		docs.get::<()>(&path("one"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`@org.beet.document/issues/one.json`")
			.xpect_contains("is not a row");
		words("two").await.xpect_eq("right");
	}

	/// A process killed as it writes leaves the row it had or the one it was
	/// writing, whole: the other is this binary again, running
	/// [`second_process`], killed until one leaves its file unfinished.
	#[cfg(all(unix, feature = "fs"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_killed_write_leaves_the_row_whole() {
		let dir = TempDir::new_ws().unwrap();
		let tables = RowFileTableStore::over(BlobStore::new(FsStore::new(
			dir.path().clone(),
		)))
		.unwrap();
		let folder = dir.join("@documents");
		let unfinished = || {
			fs_ext::exists(&folder).unwrap()
				&& ReadDir::files(&folder).unwrap().iter().any(|path| {
					path.to_string_lossy().ends_with(fs_ext::REPLACING_SUFFIX)
				})
		};
		let half = WRITTEN.repeat(LENGTH / 2);
		put_text(&tables, "a", &half).await;
		while !unfinished() {
			let mut child = process_ext::this_test([
				"a_process_that_only_writes",
				"--ignored",
			])
			.unwrap()
			.env(SECOND_PROCESS, dir.path().as_str())
			.stdout(std::process::Stdio::null())
			.spawn()
			.unwrap();
			// one that ended by itself is tried again
			while !unfinished() && child.try_wait().unwrap().is_none() {
				std::hint::spin_loop();
			}
			child.kill().unwrap();
			child.wait().unwrap();
			let text = text(&tables, "a").await.unwrap();
			[half.len(), half.len() * 2]
				.contains(&text.len())
				.xpect_true();
			text.replace(WRITTEN, "").xpect_eq("");
		}
		// what it left is no row, and holds nobody up
		tables
			.scan_all("documents", Scan::default())
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		put_text(&tables, "a", "after").await;
		text(&tables, "a").await.unwrap().xpect_eq("after");
	}

	#[cfg(all(unix, feature = "fs"))]
	const WRITTEN: &str = "written ";
	/// Long enough that a kill lands within a write.
	#[cfg(all(unix, feature = "fs"))]
	const LENGTH: usize = 1 << 20;
	/// Where [`a_process_that_only_writes`] is told its directory.
	#[cfg(all(unix, feature = "fs"))]
	const SECOND_PROCESS: &str = "BEET_TEST_ROW_FILES_SECOND_PROCESS";

	/// The other process of the test above, run by it alone.
	#[cfg(all(unix, feature = "fs"))]
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "the second process of `a_killed_write_leaves_the_row_whole`"]
	async fn a_process_that_only_writes() {
		let Ok(dir) = env_ext::var(SECOND_PROCESS) else {
			return;
		};
		let tables = RowFileTableStore::over(BlobStore::new(FsStore::new(
			AbsPath::new(dir.as_str()).unwrap(),
		)))
		.unwrap();
		// bounded, so it outlives the test by little where nobody kills it
		for count in [LENGTH, LENGTH / 2].iter().cycle().take(100) {
			put_text(&tables, "a", &WRITTEN.repeat(*count)).await;
		}
	}
}
