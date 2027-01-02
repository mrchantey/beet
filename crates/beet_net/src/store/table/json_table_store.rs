//! Tables as json files in a [`BlobStore`], the naive one: see
//! [`JsonTableStore`].
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bytes::Bytes;

/// Tables over the nearest [`BlobStore`] at or above this entity, one json
/// file per partition: for trying things in a small binary and in a browser
/// tab, where a database is more than the job needs. Opted into by name,
/// since a blob store alone is never a table store:
///
/// ```html
/// <FsStore path="target/chat" {JsonTableStore}/>
/// <LocalStorageStore store_name="chat" {JsonTableStore{path:"tables"}}/>
/// ```
///
/// The [`TableStore`] over it lands beside it once the blob store does, and
/// follows it as stores are inserted and removed above. In rust, any blob
/// store value is one through [`JsonTableStore::over`].
///
/// - **The file**: `@root.json` for the declaration's own partition and
///   `<partition>.json` for any other, pretty json with sorted keys, every
///   table of the partition as `{table: {key: row}}`. Rows are as a person
///   would write them, a byte string `{"$bytes": "<base64>"}`, so a file may
///   be read, diffed and edited by hand; a row's cid is computed as it is
///   read.
/// - **A write costs the size of its partition**: every operation reads the
///   whole file and a write replaces it, so a table that grows belongs in a
///   [`SqliteStore`](crate::prelude::SqliteStore) or a deployed database. The
///   rows of the few partitions last touched are kept in memory, so a file is
///   parsed again only once it holds something else.
/// - **Two copies of it do not merge**: a file holds every row, so rows a
///   version control is to merge belong in a [`RowFileTableStore`].
/// - **A write is atomic**: the file is replaced only while it is the one
///   that was read ([`BlobCondition::Matches`]), and read again when it is
///   not, so only a row's own [`Precondition`] fails a write. Batches are
///   atomic and an index is a sort, both within the partition.
/// - **Its files are not content**: a watched package store it sits in reloads
///   nothing on a write to one.
/// - **It needs conditional writes**, so a blob store without them (a
///   package's files on a PDS, a read-only projection) is refused.
/// - **As safe as those writes are**: across processes on a filesystem (see
///   [`FsStore`]'s docs) and in a bucket, and across tabs in a browser's
///   storage, each write the one transaction it was checked in.
/// - **Its lifecycle is the blob store's**: it is created with it, and
///   [`store_remove`](StoreBackend::store_remove) removes the partition files
///   alone, refused where the blob store holds anything else below `path`,
///   and a partition's removes its own file and those beneath it.
#[derive(
	Debug, Default, Clone, PartialEq, Eq, Get, SetWith, Component, Reflect,
)]
#[reflect(Component, Default)]
pub struct JsonTableStore {
	/// The folder of the blob store the files are in, its root by default.
	#[set_with(unwrap_option, into)]
	path: Option<FwdPath>,
}

impl JsonTableStore {
	/// The tables in `blobs`, landing nothing anywhere.
	///
	/// # Errors
	/// Errors where `blobs` has no conditional writes.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let tables = JsonTableStore::over(BlobStore::temp())?;
	/// tables.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	pub fn over(blobs: BlobStore) -> Result<TableStore> {
		JsonTableProvider::new(blobs)?.xmap(TableStore::new).xok()
	}

	/// The name of the declaration's own partition, whose `@` no partition id
	/// holds.
	const ROOT: &'static str = "@root";
	/// The extension of every partition's file, its id before it.
	const EXTENSION: &'static str = ".json";

	/// The file holding the rows of `partition`
	/// ([`file_path`](PartitionId::file_path)), the declaration's own for
	/// `None`.
	///
	/// ```
	/// # use beet_net::prelude::*;
	/// assert_eq!(JsonTableStore::file_name(None), "@root.json");
	/// ```
	pub fn file_name(partition: Option<&PartitionId>) -> String {
		let name = partition.map_or(Self::ROOT.into(), PartitionId::file_path);
		format!("{name}{}", Self::EXTENSION)
	}

	/// How a page's script names a [`file_name`](Self::file_name): `fileOf` of
	/// a partition's [`file_path`](PartitionId::file_path), the declaration's
	/// own for the empty text.
	pub fn script() -> String {
		format!(
			"const fileOf=partition=>`${{partition||{:?}}}{}`;",
			Self::ROOT,
			Self::EXTENSION
		)
	}

	/// The partition whose file is `path`, `None` for the declaration's own.
	///
	/// ## Errors
	/// Errors where it is no partition's.
	fn partition_of(path: &FwdPath) -> Result<Option<PartitionId>> {
		match path.as_str().strip_suffix(Self::EXTENSION) {
			Some(Self::ROOT) => None.xok(),
			Some(name) => {
				PartitionId::of_file_names(name.split('/'))?.xsome().xok()
			}
			None => bevybail!("`{path}` is no partition's file"),
		}
	}

	/// The tables this declares in `blobs`.
	pub fn tables(&self, blobs: &BlobStore) -> Result<TableStore> {
		match &self.path {
			Some(path) => blobs.with_subfolder(path.clone()),
			None => blobs.clone(),
		}
		.xmap(Self::over)
	}
}

impl BlobTables for JsonTableStore {
	fn tables(&self, blobs: &BlobStore) -> Result<TableStore> {
		self.tables(blobs)
	}
}

/// The [`TableProvider`] a [`JsonTableStore`] declares.
#[derive(Debug, Clone)]
pub struct JsonTableProvider {
	blobs: BlobStore,
	partition: Option<PartitionId>,
	/// The files read or written through any partition of this declaration,
	/// so a watcher tells them from the blobs beside them.
	opened: Arc<Mutex<HashSet<FwdPath>>>,
	/// One writer at a time per file in this process, so its writers take
	/// turns rather than churning on a whole file's conflicts; the
	/// conditional write still settles a writer in another process.
	writing: KeyedLocks,
	/// The partitions last read or written through any handle on this
	/// declaration.
	held: Arc<Mutex<HeldPartitions>>,
}

/// The few partitions last touched, each with the bytes its file held then, so
/// a file read again is parsed only where something changed it. Opening a
/// thread reads one partition many times over.
#[derive(Debug, Default)]
struct HeldPartitions(Vec<(FwdPath, Bytes, Arc<PartitionRows>)>);

impl HeldPartitions {
	/// How many partitions are held, a root and the ones in use beside it: a
	/// server may touch any number, and each is held whole.
	const MAX: usize = 4;

	/// The rows of `file` taken out, `None` where it holds other than `bytes`
	/// by now.
	fn take(
		&mut self,
		file: &FwdPath,
		bytes: &Bytes,
	) -> Option<Arc<PartitionRows>> {
		let index = self.0.iter().position(|(held, ..)| held == file)?;
		let (_, held, rows) = self.0.remove(index);
		(held == *bytes).then_some(rows)
	}

	/// Hold `rows` as what `bytes` in `file` say, the one touched longest ago
	/// let go.
	fn hold(&mut self, file: FwdPath, bytes: Bytes, rows: Arc<PartitionRows>) {
		self.0.retain(|(held, ..)| held != &file);
		self.0.truncate(Self::MAX - 1);
		self.0.insert(0, (file, bytes, rows));
	}
}

impl JsonTableProvider {
	/// The provider of the tables in `blobs`.
	///
	/// # Errors
	/// Errors where `blobs` has no conditional writes.
	pub fn new(blobs: BlobStore) -> Result<Self> {
		if !blobs.conditional_writes() {
			bevybail!(
				"a `JsonTableStore` needs a blob store with conditional \
				 writes, which `{}` has none of: declare it over another \
				 one, ie `<FsStore path=\"..\" {{JsonTableStore}}/>`, or a \
				 table store of its own, ie `<SqliteStore path=\"..\"/>`",
				blobs.describe()
			);
		}
		Self {
			blobs,
			partition: None,
			opened: default(),
			writing: default(),
			held: default(),
		}
		.xok()
	}

	/// The file name this partition is.
	fn file_name(&self) -> String {
		JsonTableStore::file_name(self.partition.as_ref())
	}

	/// The file this partition is.
	fn file(&self) -> Result<FwdPath> { FwdPath::new(self.file_name()) }

	/// Whether `path` is named as a partition's file.
	fn is_partition(path: &FwdPath) -> bool {
		JsonTableStore::partition_of(path).is_ok()
	}

	/// The partition as it is now, empty where it was never written.
	async fn read(&self) -> Result<Arc<PartitionRows>> {
		let file = self.opened_file()?;
		let Some((bytes, _)) = self.blobs.get_versioned(&file).await? else {
			return Arc::<PartitionRows>::default().xok();
		};
		let rows = self.parse(&file, &bytes)?;
		self.held().hold(file, bytes, rows.clone());
		rows.xok()
	}

	fn held(&self) -> bevy::platform::sync::MutexGuard<'_, HeldPartitions> {
		self.held.lock().unwrap_or_else(|err| err.into_inner())
	}

	/// The file this partition is, noted as one of this declaration's.
	fn opened_file(&self) -> Result<FwdPath> {
		let file = self.file()?;
		self.opened
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.insert(file.clone());
		file.xok()
	}

	/// The partition whose `file` holds `bytes`, taken from those held where
	/// it is there.
	fn parse(
		&self,
		file: &FwdPath,
		bytes: &Bytes,
	) -> Result<Arc<PartitionRows>> {
		if let Some(rows) = self.held().take(file, bytes) {
			return rows.xok();
		}
		PartitionRows::parse_json(bytes)
			.map(Arc::new)
			.map_err(|err| {
				bevyhow!(
					"`{file}` in `{}` is not a table partition: {err}",
					self.blobs.describe()
				)
			})
	}

	/// Change the partition with `func`, which answers whether it did, run
	/// again on what another writer left where one came between.
	async fn update(
		&self,
		func: impl Fn(&mut PartitionRows) -> Result<bool>,
	) -> Result {
		let file = self.opened_file()?;
		self.blobs
			.rewrite(&file, &self.writing, |bytes| {
				let mut partition = match &bytes {
					Some(bytes) => self.parse(&file, bytes)?,
					None => default(),
				};
				// held by nobody else unless a reader still has it, and by
				// nothing at all once a batch is refused halfway
				let changed = func(Arc::make_mut(&mut partition))?;
				match (changed, partition.is_empty()) {
					(false, _) => {
						if let Some(bytes) = bytes {
							self.held().hold(file.clone(), bytes, partition);
						}
						BlobRewrite::Keep
					}
					(true, true) => BlobRewrite::Remove,
					// what loses to another writer is not what the file holds,
					// so it is parsed again
					(true, false) => {
						let bytes = partition.to_json_bytes();
						self.held().hold(
							file.clone(),
							bytes.clone(),
							partition,
						);
						BlobRewrite::Write(bytes)
					}
				}
				.xok()
			})
			.await
	}
}

impl StoreBackend for JsonTableProvider {
	fn id(&self) -> &'static str { "json" }

	fn describe(&self) -> String {
		format!("json:{}/{}", self.blobs.describe_folder(), self.file_name())
	}

	fn region(&self) -> Option<String> { self.blobs.region() }

	fn is_local(&self) -> bool { self.blobs.is_local() }

	fn browser_database(&self) -> Option<SmolStr> {
		self.blobs.browser_database()
	}

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.blobs.store_exists()
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.blobs.store_create()
	}

	/// Every partition file, refused where the blob store holds anything
	/// else, or a partition's own file and those beneath it.
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let blobs = self.blobs.clone();
		let removed = self.partition.clone();
		Box::pin(async move {
			let files = blobs.list().await?;
			if let Some(removed) = removed {
				for file in files.iter().filter(|file| {
					JsonTableStore::partition_of(file).is_ok_and(|id| {
						id.is_some_and(|id| id.is_within(&removed))
					})
				}) {
					blobs.remove(file).await?;
				}
				return Ok(());
			}
			for file in &files {
				let partition = match Self::is_partition(file) {
					true => PartitionRows::parse_json(&blobs.get(file).await?)
						.is_ok(),
					false => false,
				};
				if !partition {
					bevybail!(
						"refusing to remove the json tables in `{}`: it holds \
						 `{file}`, which is not one of them. Give the \
						 `JsonTableStore` a `path` of its own, or remove the \
						 blob store itself",
						blobs.describe()
					);
				}
			}
			for file in &files {
				blobs.remove(file).await?;
			}
			Ok(())
		})
	}
}

impl TableProvider for JsonTableProvider {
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
			opened: self.opened.clone(),
			writing: self.writing.clone(),
			held: self.held.clone(),
			partition: Some(match &self.partition {
				Some(parent) => parent.join(id),
				None => id.clone(),
			}),
		}))
	}

	fn supports(&self, capability: Capability) -> bool {
		matches!(capability, Capability::AtomicApply | Capability::Indexes)
	}

	fn holds_blob(&self, event: &BlobEvent) -> bool {
		self.opened
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.iter()
			.any(|file| self.blobs.matches_object(event, file))
	}

	fn watch_paths(&self) -> Vec<AbsPath> {
		// its own file, since the directory may be a whole package's
		self.blobs
			.watch_dir()
			.map(|dir| dir.join(self.file_name()))
			.into_iter()
			.collect()
	}

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let this = self.clone();
		let table = table.clone();
		let key = key.clone();
		Box::pin(async move { this.read().await?.get(&table, &key) })
	}

	fn put_row(
		&self,
		table: &TableSpec,
		row: StoredRow,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.apply(vec![TableWrite::Put {
			table: table.clone(),
			row,
			precondition,
		}])
	}

	fn remove_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		self.apply(vec![TableWrite::Remove {
			table: table.clone(),
			key: key.clone(),
			precondition,
		}])
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let this = self.clone();
		Box::pin(async move { this.read().await?.tables().xok() })
	}

	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let this = self.clone();
		let table = table.clone();
		Box::pin(async move { this.read().await?.scan(&table, &scan) })
	}

	fn apply(&self, writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.update(|partition| {
				let mut changed = false;
				for write in &writes {
					changed |= partition.apply(write)?;
				}
				changed.xok()
			})
			.await
		})
	}

	fn scan_index(
		&self,
		table: &TableSpec,
		index: &TableIndex,
		scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let this = self.clone();
		let table = table.clone();
		let index = index.clone();
		Box::pin(
			async move { this.read().await?.scan_index(&table, &index, &scan) },
		)
	}
}

/// A partition as its json file.
impl PartitionRows {
	/// The partition a file holds.
	fn parse_json(bytes: &[u8]) -> Result<Self> {
		let Value::Map(tables) =
			Value::parse_json(core::str::from_utf8(bytes)?)?
		else {
			bevybail!("expected a map of tables");
		};
		let tables = tables
			.into_iter()
			.map(|(name, rows)| {
				let Value::Map(rows) = rows else {
					bevybail!("table `{name}` is not a map of rows");
				};
				let rows = rows
					.into_iter()
					.map(|(key, row)| {
						let row = Row::from_json_form(row).map_err(|err| {
							bevyhow!("row `{name}/{key}`: {err}")
						})?;
						let key = TableKey::from(key);
						key.validate()?;
						(key, row).xok()
					})
					.collect::<Result<BTreeMap<_, _>>>()?;
				(name, rows).xok()
			})
			.collect::<Result<BTreeMap<_, _>>>()?;
		Self(tables).xok()
	}

	/// The file this partition is written as.
	fn to_json_bytes(&self) -> Bytes {
		let mut text = self
			.0
			.iter()
			.map(|(name, rows)| {
				let rows = rows
					.iter()
					.map(|(key, row)| {
						(
							SmolStr::from(key.as_str()),
							row.clone().into_json_form(),
						)
					})
					.collect::<Map>();
				(name.clone(), Value::Map(rows))
			})
			.collect::<Map>()
			.xmap(Value::Map)
			.to_json_pretty();
		text.push('\n');
		Bytes::from(text)
	}
}

#[cfg(test)]
mod test {
	use super::HeldPartitions;
	use crate::prelude::*;
	use alloc::sync::Arc;
	use beet_core::prelude::*;

	#[beet_core::test]
	async fn memory_store() {
		table_test::run(JsonTableStore::over(BlobStore::temp()).unwrap()).await;
	}

	#[beet_core::test]
	async fn removes_a_partition_alone() {
		table_test::removes_a_partition_alone(
			&JsonTableStore::over(BlobStore::temp()).unwrap(),
		)
		.await;
	}

	/// A store under a path is created with the blob store holding it, and
	/// leaves what else it holds.
	#[beet_core::test]
	async fn under_a_path() {
		let blobs = BlobStore::temp();
		blobs.insert(&fwd_path!("other.txt"), "x").await.unwrap();
		let tables = JsonTableStore::default()
			.with_path(fwd_path!("tables"))
			.tables(&blobs)
			.unwrap();
		table_test::run_rows(&tables).await;
		let rows = tables.table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("a", 1)).await.unwrap();
		tables.store_remove().await.unwrap();
		blobs
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("other.txt")]);
	}

	/// A partition is parsed once while its file stays as it is, through any
	/// handle and after a write of its own, and again once another program
	/// writes it.
	#[beet_core::test]
	async fn parses_a_file_once() {
		let blobs = BlobStore::temp();
		let provider = JsonTableProvider::new(blobs.clone()).unwrap();
		let tables = TableStore::new(provider.clone());
		let rows = tables.table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("a", 1)).await.unwrap();

		let written = provider.read().await.unwrap();
		Arc::ptr_eq(&written, &provider.clone().read().await.unwrap())
			.xpect_true();
		// a write of its own is held as written
		rows.put(table_test::NamedRow::new("b", 2)).await.unwrap();
		let both = provider.read().await.unwrap();
		Arc::ptr_eq(&both, &provider.read().await.unwrap()).xpect_true();
		rows.get("b").await.unwrap().unwrap().value.xpect_eq(2);

		// another program's is read
		let file = provider.file().unwrap();
		let text = blobs.get(&file).await.unwrap();
		let text = core::str::from_utf8(&text).unwrap().replace('2', "3");
		blobs.insert(&file, text).await.unwrap();
		rows.get("b").await.unwrap().unwrap().value.xpect_eq(3);
	}

	/// What is held is bounded however many partitions are read.
	#[beet_core::test]
	async fn holds_a_few_partitions() {
		let provider = JsonTableProvider::new(BlobStore::temp()).unwrap();
		let tables = TableStore::new(provider.clone());
		for index in 0..HeldPartitions::MAX * 2 {
			tables
				.partition(format!("p{index}").as_str())
				.unwrap()
				.table::<table_test::NamedRow>()
				.put(table_test::NamedRow::new("a", 1))
				.await
				.unwrap();
		}
		provider.held().0.len().xpect_eq(HeldPartitions::MAX);
	}

	/// The record-only cases a PDS answers hold of any backend holding
	/// record tables, so they are checked before a PDS runs them.
	#[beet_core::test]
	async fn record_cases() {
		table_test::run_records(TableStore::new(InMemoryTableStore::new()))
			.await
	}

	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn fs_store() {
		let dir = TempDir::new_ws().unwrap();
		table_test::run(
			JsonTableStore::over(BlobStore::new(FsStore::new(
				dir.path().clone(),
			)))
			.unwrap(),
		)
		.await;
	}

	#[cfg(feature = "sqlite")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn sqlite_blob_store() {
		table_test::run(
			JsonTableStore::over(BlobStore::new(SqliteBlobStore::from(
				SqliteStore::memory("json-tables"),
			)))
			.unwrap(),
		)
		.await;
	}

	/// A partition is one pretty file with sorted keys, each row as it would
	/// be written by hand, and an emptied one is gone.
	#[beet_core::test]
	async fn layout() {
		let blobs = BlobStore::temp();
		let tables = JsonTableStore::over(blobs.clone()).unwrap();
		let rows = tables.table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("two", 2)).await.unwrap();
		rows.put(table_test::NamedRow::new("one", 1)).await.unwrap();
		tables
			.put(
				"bytes",
				StoredRow::new(
					"k",
					Row::from_value(value!({
						"body": (Value::Bytes(b"hi".to_vec())),
						"score": 0.1
					}))
					.unwrap(),
				)
				.unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
		let partition = tables
			.partition("did:plc:abc")
			.unwrap()
			.partition("child")
			.unwrap()
			.table::<table_test::NamedRow>();
		partition
			.put(table_test::NamedRow::new("x", 1))
			.await
			.unwrap();
		let mut paths = blobs.list().await.unwrap();
		paths.sort();
		paths.xpect_eq(vec![
			FwdPath::new(JsonTableStore::file_name(None)).unwrap(),
			fwd_path!("did:plc:abc/child.json"),
		]);
		blobs
			.get(&fwd_path!("@root.json"))
			.await
			.unwrap()
			.xmap(|bytes| String::from_utf8(bytes.to_vec()).unwrap())
			.xpect_eq(
				r#"{
  "bytes": {
    "k": {
      "body": {
        "$bytes": "aGk"
      },
      "score": 0.1
    }
  },
  "named_rows": {
    "one": {
      "key": "one",
      "value": 1
    },
    "two": {
      "key": "two",
      "value": 2
    }
  }
}
"#,
			);
		partition.remove("x").await.unwrap();
		blobs.list().await.unwrap().len().xpect_eq(1);
	}

	/// A file edited by hand is the table, and one that is not a partition is
	/// an error naming it, never read as empty or written over.
	#[beet_core::test]
	async fn reads_a_hand_written_file() {
		let blobs = BlobStore::temp();
		let tables = JsonTableStore::over(blobs.clone()).unwrap();
		let rows = tables.table::<table_test::NamedRow>();
		let file = fwd_path!("@root.json");
		blobs
			.insert(
				&file,
				r#"{"named_rows":{"b":{"value":2,"key":"b"},"a":{"key":"a","value":1}}}"#,
			)
			.await
			.unwrap();
		rows.list()
			.await
			.unwrap()
			.xpect_eq(vec!["a".into(), "b".into()]);
		// its cid is the content's, however it was written
		let (row, cid) = rows.get_with_cid("b").await.unwrap().unwrap();
		cid.clone()
			.xpect_eq(Row::from_serde(&row).unwrap().cid().unwrap());
		rows.put_if(row, Precondition::Matches(cid)).await.unwrap();
		for text in ["{\"a\":", "[]", r#"{"t":1}"#, r#"{"t":{"k":1}}"#] {
			blobs.insert(&file, text).await.unwrap();
			rows.get("a")
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("`@root.json`")
				.xpect_contains("is not a table partition");
			rows.put(table_test::NamedRow::new("c", 3))
				.await
				.unwrap_err();
			blobs
				.get(&file)
				.await
				.unwrap()
				.xpect_eq(bytes::Bytes::from(text));
		}
	}

	/// A row's cid read from json equals the one it was written with, for
	/// every value a row holds (`Row`'s own suite is the exhaustive one).
	#[beet_core::test]
	async fn cids_survive_the_file() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let mut bits = 0x2545_f491_4f6c_dd1d_u64;
		for idx in 0..200 {
			bits ^= bits << 13;
			bits ^= bits >> 7;
			bits ^= bits << 17;
			let float = f64::from_bits(bits);
			let row = value!({
				"float": (match float.is_finite() { true => float, false => 1e16 }),
				"unit": ((bits >> 11) as f64 / (1u64 << 53) as f64),
				"uint": (bits),
				"int": (bits as i64),
				"bytes": (Value::Bytes(bits.to_be_bytes().to_vec()))
			});
			let row = StoredRow::new(
				format!("k{idx}"),
				Row::from_value(row).unwrap(),
			)
			.unwrap();
			tables
				.put("rows", row.clone(), Precondition::Any)
				.await
				.unwrap();
			tables
				.get("rows", row.key())
				.await
				.unwrap()
				.unwrap()
				.xpect_eq(row);
		}
	}

	/// Writers of unrelated rows race on one file and every row lands: a
	/// replaced file is retried, never a row's conflict.
	#[beet_core::test]
	async fn writers_of_unrelated_rows_never_conflict() {
		let blobs = BlobStore::temp();
		(0..16)
			.map(|idx| {
				// each its own handle, as another process's is
				let rows = JsonTableStore::over(blobs.clone())
					.unwrap()
					.table::<table_test::NamedRow>();
				async move {
					rows.push(table_test::NamedRow::new(format!("{idx}"), idx))
						.await
				}
			})
			.xmap(async_ext::try_join_all)
			.await
			.unwrap();
		JsonTableStore::over(blobs)
			.unwrap()
			.table::<table_test::NamedRow>()
			.list()
			.await
			.unwrap()
			.len()
			.xpect_eq(16);
	}

	/// REGRESSION: beet.org's local tables churned under a burst of page
	/// loads, every request's analytics event and every visit rewriting one
	/// file until it won, so visits took a minute and ran out of retries.
	/// Writers through one handle take turns: each replaces the file once.
	#[beet_core::test]
	async fn writers_in_one_process_take_turns() {
		let counting = CountingBlobStore::new(InMemoryBlobStore::new())
			.with_yielding_writes();
		let rows = JsonTableStore::over(BlobStore::new(counting.clone()))
			.unwrap()
			.table::<table_test::NamedRow>();
		(0..16)
			.map(|idx| {
				let rows = rows.clone();
				async move {
					rows.push(table_test::NamedRow::new(format!("{idx}"), idx))
						.await
				}
			})
			.xmap(async_ext::try_join_all)
			.await
			.unwrap();
		rows.list().await.unwrap().len().xpect_eq(16);
		counting.calls(BlobOp::InsertIf).xpect_eq(16);
	}

	/// Removing the tables beside anything else is refused, naming it.
	#[beet_core::test]
	async fn remove_refuses_what_is_not_a_table() {
		for (path, text) in [
			("media/cat.png", "png"),
			("notes.json", "[]"),
			("bad name.json", "{}"),
		] {
			let blobs = BlobStore::temp();
			let tables = JsonTableStore::over(blobs.clone()).unwrap();
			tables
				.table::<table_test::NamedRow>()
				.put(table_test::NamedRow::new("a", 1))
				.await
				.unwrap();
			blobs
				.insert(&FwdPath::new(path).unwrap(), text)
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

	/// A blob store with no conditional writes is refused, naming the fix.
	#[beet_core::test]
	fn refuses_a_store_without_conditional_writes() {
		JsonTableStore::over(BlobStore::new(PdsStore::new(
			Pds::temp(),
			PackageName::parse("todos").unwrap(),
			PackageVariant::Branch(BranchName::MAIN),
		)))
		.unwrap_err()
		.to_string()
		.xpect_contains("conditional writes")
		.xpect_contains("JsonTableStore")
		.xpect_contains("SqliteStore");
	}

	fn world() -> World { (AsyncPlugin, StorePlugin).into_world() }

	/// The backend an entity's own tables are kept in.
	fn tables(world: &World, entity: Entity) -> Option<String> {
		world.get::<TableStore>(entity).map(TableStore::describe)
	}

	/// A declaration is over the nearest blob store at or above it, and
	/// follows it as stores come, go and are parented.
	#[beet_core::test]
	fn follows_the_nearest_blob_store() {
		let mut world = world();
		let beside = world
			.spawn((
				InMemoryBlobStore::named("beside"),
				JsonTableStore::default(),
			))
			.flush();
		tables(&world, beside)
			.unwrap()
			.xpect_eq("json:memory:beside/@root.json");
		world.entity_mut(beside).remove::<JsonTableStore>();
		world.flush();
		tables(&world, beside).xpect_none();

		// parented after it spawned
		let child = world
			.spawn(JsonTableStore::default().with_path(fwd_path!("t")))
			.flush();
		tables(&world, child).xpect_none();
		let parent = world.spawn(InMemoryBlobStore::named("parent")).flush();
		world.entity_mut(child).insert(ChildOf(parent));
		world.flush();
		tables(&world, child)
			.unwrap()
			.xpect_contains("json:memory:parent");
		// a nearer store
		world
			.entity_mut(child)
			.insert(InMemoryBlobStore::named("near"));
		world.flush();
		tables(&world, child)
			.unwrap()
			.xpect_contains("json:memory:near");
		// the store going away
		world.entity_mut(child).remove::<BlobStore>();
		world.flush();
		tables(&world, child).xpect_none();
	}

	/// An entity has one table store: a second backend beside the first is
	/// an error, whichever came first.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	fn two_table_stores_are_refused() {
		static RAISED: std::sync::Mutex<Vec<String>> =
			std::sync::Mutex::new(Vec::new());
		let mut world = world();
		world.insert_resource(bevy::ecs::error::FallbackErrorHandler(
			|err, _| RAISED.lock().unwrap().push(err.to_string()),
		));
		let entity = world
			.spawn((InMemoryBlobStore::new(), JsonTableStore::default()))
			.flush();
		let before = tables(&world, entity);
		world
			.entity_mut(entity)
			.insert(SqliteStore::memory("two-table-stores"));
		world.flush();
		tables(&world, entity).xpect_eq(before);
		RAISED.lock().unwrap()[0]
			.as_str()
			.xpect_contains("two table stores")
			.xpect_contains("sqlite:");
	}

	/// Neither kind of store lands the other, whichever backend it is.
	#[beet_core::test]
	fn neither_kind_implies_the_other() {
		let mut world = world();
		let memory = world.spawn(InMemoryBlobStore::new()).flush();
		world.entity(memory).contains::<BlobStore>().xpect_true();
		world.entity(memory).contains::<TableStore>().xpect_false();
		let fs = world
			.spawn(FsStore::new(WsPath::from(fwd_path!("target"))))
			.flush();
		world.entity(fs).contains::<BlobStore>().xpect_true();
		world.entity(fs).contains::<TableStore>().xpect_false();
		let http = world
			.spawn(HttpStore::new(
				&Url::parse("http://localhost/package").unwrap(),
			))
			.flush();
		world.entity(http).contains::<BlobStore>().xpect_true();
		world.entity(http).contains::<TableStore>().xpect_false();
		#[cfg(feature = "aws")]
		{
			let s3 = world.spawn(S3Store::new("b", "us-west-2")).flush();
			world.entity(s3).contains::<BlobStore>().xpect_true();
			world.entity(s3).contains::<TableStore>().xpect_false();
			let dynamo =
				world.spawn(DynamoStore::new("t", "us-west-2")).flush();
			world.entity(dynamo).contains::<TableStore>().xpect_true();
			world.entity(dynamo).contains::<BlobStore>().xpect_false();
		}
		// a browser's store is a declaration alone anywhere else
		#[cfg(not(target_arch = "wasm32"))]
		for entity in [
			world.spawn(LocalStorageStore::new("one-kind")).flush(),
			world.spawn(IndexedDbStore::new("one-kind")).flush(),
		] {
			world.entity(entity).contains::<BlobStore>().xpect_false();
		}
		// no plugin, whose watchers need a window
		#[cfg(target_arch = "wasm32")]
		{
			let mut world = World::new();
			for entity in [
				world.spawn(LocalStorageStore::new("one-kind")).flush(),
				world.spawn(IndexedDbStore::new("one-kind")).flush(),
			] {
				world.entity(entity).contains::<BlobStore>().xpect_true();
				world.entity(entity).contains::<TableStore>().xpect_false();
			}
		}
	}

	/// A table lookup passes a blob store on its way to the database above.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn a_lookup_passes_a_nested_blob_store() {
		let mut world = world();
		let database =
			world.spawn(SqliteStore::memory("nested-lookup")).flush();
		let blob_store = world
			.spawn((
				FsStore::new(WsPath::from(fwd_path!("target"))),
				ChildOf(database),
			))
			.flush();
		let leaf = world.spawn(ChildOf(blob_store)).flush();
		let found = world
			.run_async_then(move |world| async move {
				TableStore::nearest(&world.entity(leaf), "a test").await
			})
			.await
			.unwrap();
		found.describe().xpect_contains("nested-lookup");
		found.supports(Capability::Sql).xpect_true();
	}

	/// A lookup finding none names what asked and how to declare one.
	#[beet_core::test]
	async fn a_missing_table_store_names_its_fix() {
		let mut world = world();
		let entity = world.spawn(InMemoryBlobStore::new()).flush();
		for err in [
			world
				.run_async_then(move |world| async move {
					TableStore::nearest(&world.entity(entity), "`Asker`").await
				})
				.await
				.unwrap_err(),
			world
				.run_async_then(move |world| async move {
					TableStore::declared(&world, entity, "`Asker`").await
				})
				.await
				.unwrap_err(),
		] {
			err.to_string()
				.xpect_contains("`Asker` needs a table store")
				.xpect_contains("<SqliteStore")
				.xpect_contains("{JsonTableStore}");
		}
	}
}
