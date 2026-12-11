//! [`TableExport`]: a partition written whole to one SQLite file.
use crate::prelude::*;
use beet_core::prelude::*;

/// Writes a partition of any [`TableStore`] whole to one SQLite file in a
/// bucket: the one portable artifact a person's state is exported as, read
/// back with [`TableArchive::open`] as a read-only [`SqliteStore`] queryable
/// with [`SqlSelect`] and the same [`Table`] reads as the live store.
///
/// It is a [`TableCopy`] aimed at a database built in memory, then a
/// [`TableVerify`] of the copy against the source, then the file written
/// and read back byte for byte, so nothing lands that does not hold every
/// row of the source with its cid. It removes nothing from the source:
/// [`TableArchive`] is the tool that moves a table's cold rows out of it.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let source = TableStore::new(InMemoryTableStore::new());
/// source.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
/// let bucket = BlobStore::new(InMemoryBlobStore::new());
/// let path = fwd_path!("export/tables.db");
/// TableExport::new(source).run(&bucket, &path).await?.rows.xpect_eq(1);
/// let exported = TableStore::new(TableArchive::open(&bucket, &path).await?);
/// exported.table::<TableItem<u32>>().get_all().await?.len().xpect_eq(1);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, SetWith)]
pub struct TableExport {
	/// The store exported.
	#[set_with(skip)]
	source: TableStore,
	/// The tables exported, every table the source lists when empty.
	tables: Vec<TableSpec>,
}

/// What a [`TableExport`] wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableExportReport {
	/// Where the file was written.
	pub path: FwdPath,
	/// The tables it holds.
	pub tables: Vec<SmolStr>,
	/// The rows it holds.
	pub rows: usize,
	/// The file's size.
	pub bytes: usize,
}

impl TableExport {
	/// Export every table of `source`.
	pub fn new(source: TableStore) -> Self {
		Self {
			source,
			tables: Vec::new(),
		}
	}

	/// Copy, verify, write and read back, see [`TableExport`].
	///
	/// ## Errors
	/// Errors as the copy does, when the copy disagrees with the source, and
	/// when the file reads back otherwise than it was written.
	pub async fn run(
		&self,
		bucket: &BlobStore,
		path: &FwdPath,
	) -> Result<TableExportReport> {
		let database = SqliteStore::memory(format!(
			"table-export-{}",
			FastRandom::default().random::<u64>()
		));
		let built = async {
			let (copy, verify) =
				self.build(TableStore::new(database.clone())).await?;
			let bytes = database.to_bytes().await?;
			bucket.insert(path, bytes.clone()).await?;
			if bucket.get(path).await? != bytes {
				bevybail!(
					"table export `{path}` was written to {} but failed \
					 read-back verification",
					bucket.describe()
				);
			}
			TableExportReport {
				path: path.clone(),
				tables: copy.tables,
				rows: verify.rows().0,
				bytes: bytes.len(),
			}
			.xok()
		}
		.await;
		database.store_remove().await?;
		built
	}

	/// The source copied into `database`, and the copy verified against it.
	async fn build(
		&self,
		database: TableStore,
	) -> Result<(TableCopyReport, TableVerifyReport)> {
		let copy = TableCopy::new(self.source.clone(), database.clone())
			.with_tables(self.tables.clone())
			.run()
			.await?;
		let verify = TableVerify::new(self.source.clone(), database)
			.with_tables(
				copy.tables.iter().cloned().map(TableSpec::new).collect(),
			)
			.run()
			.await?;
		if !verify.agrees() {
			bevybail!(
				"table export of {} failed verification: {}",
				self.source.describe(),
				json_ext::to_string(&verify)?
			);
		}
		(copy, verify).xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use table_test::NamedRow;
	use table_test::OtherRow;

	/// A partition of two tables exported from json files and reopened
	/// from the bucket, each row with its cid.
	#[beet_core::test]
	async fn reopens_an_export() {
		let source =
			JsonTableStore::over(BlobStore::new(InMemoryBlobStore::new()))
				.unwrap()
				.partition("lobby")
				.unwrap();
		source
			.table::<NamedRow>()
			.put(NamedRow::new("k", 1))
			.await
			.unwrap();
		source
			.table::<OtherRow>()
			.put(OtherRow { key: "o".into() })
			.await
			.unwrap();
		let bucket = BlobStore::new(InMemoryBlobStore::new());
		let path = fwd_path!("export/lobby.db");
		let report = TableExport::new(source.clone())
			.run(&bucket, &path)
			.await
			.unwrap();
		report.rows.xpect_eq(2);
		report.tables.len().xpect_eq(2);
		let exported =
			TableStore::new(TableArchive::open(&bucket, &path).await.unwrap());
		TableVerify::new(source, exported)
			.run()
			.await
			.unwrap()
			.agrees()
			.xpect_true();
	}
}
