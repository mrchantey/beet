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
/// row of the source with its cid. A source written meanwhile, ie a visited
/// site's, is copied once more over what moved: a row still missing with the
/// cid it had then is a failed copy, and one that moved again is counted
/// ([`TableExportReport::moved`]). It removes nothing from the source:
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
	/// The rows written or removed in the source as the copy finished, which
	/// the file holds as they were a moment before, or lacks.
	pub moved: usize,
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
				rows: verify.rows().1,
				moved: verify.disagreements().count(),
				bytes: bytes.len(),
			}
			.xok()
		}
		.await;
		database.store_remove().await?;
		built
	}

	/// The source copied into `database`, and the copy verified against it,
	/// what they still disagree on being what moved since.
	async fn build(
		&self,
		database: TableStore,
	) -> Result<(TableCopyReport, TableVerifyReport)> {
		let copy = TableCopy::new(self.source.clone(), database.clone())
			.with_tables(self.tables.clone());
		let copied = copy.run().await?;
		let verify = TableVerify::new(self.source.clone(), database.clone())
			.with_tables(
				copied.tables.iter().cloned().map(TableSpec::new).collect(),
			);
		let first = verify.run().await?;
		if first.agrees() {
			return (copied, first).xok();
		}
		// a copy adds what the source gained, and never removes what it lost
		for (table, row) in first.disagreements() {
			if row.source.is_none() {
				database
					.remove(table.as_str(), row.key.clone(), Precondition::Any)
					.await?;
			}
		}
		copy.run().await?;
		let second = verify.run().await?;
		if let Some(lost) = Self::lost(&first, &second) {
			bevybail!(
				"table export of {} failed verification, `{lost}` not copied \
				 though it never moved: {}",
				self.source.describe(),
				json_ext::to_string(&second)?
			);
		}
		(copied, second).xok()
	}

	/// The first row both verifies found missing or different where the source
	/// held one version of it throughout, so the copy between them lost it.
	fn lost(
		first: &TableVerifyReport,
		second: &TableVerifyReport,
	) -> Option<String> {
		let before = first
			.disagreements()
			.map(|(table, row)| (table, &row.key, &row.source))
			.collect::<HashSet<_>>();
		second
			.disagreements()
			.find(|(table, row)| {
				before.contains(&(*table, &row.key, &row.source))
			})
			.map(|(table, row)| format!("{table}/{}", row.key))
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
		report.moved.xpect_eq(0);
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

	/// A source written to throughout is exported whole: every row it held
	/// as the export began, and a count of what moved as it ended.
	#[beet_core::test]
	async fn exports_a_source_being_written() {
		let live = FaultyTableStore::new(InMemoryTableStore::new()).yielding();
		let source = TableStore::new(live);
		let rows = source.table::<NamedRow>();
		for key in ["a", "b", "counter"] {
			rows.put(NamedRow::new(key, 0)).await.unwrap();
		}
		let bucket = BlobStore::new(InMemoryBlobStore::new());
		let path = fwd_path!("export/live.db");
		let is_done = core::cell::Cell::new(false);
		let export = async {
			let report =
				TableExport::new(source.clone()).run(&bucket, &path).await;
			is_done.set(true);
			report
		};
		// a visit: a row of its own and one more on the counter
		let visits = async {
			let mut count = 0;
			while !is_done.get() {
				count += 1;
				for key in [format!("visit-{count:04}"), "counter".into()] {
					rows.put(NamedRow::new(key, count)).await.unwrap();
				}
				async_ext::yield_now().await;
			}
		};
		let (report, ()) =
			beet_core::exports::futures_lite::future::zip(export, visits).await;
		let report = report.unwrap();
		(report.moved > 0).xpect_true();
		let exported =
			TableStore::new(TableArchive::open(&bucket, &path).await.unwrap())
				.table::<NamedRow>()
				.get_all()
				.await
				.unwrap();
		exported.len().xpect_eq(report.rows);
		for key in ["a", "b", "counter"] {
			exported.iter().any(|row| row.key == key).xpect_true();
		}
	}

	/// A row missing from both copies, never moved between them, is lost, and
	/// one that moved is not.
	#[beet_core::test]
	fn tells_a_lost_row_from_a_moved_one() {
		let report = |held: &[u8]| TableVerifyReport {
			source: "source".into(),
			dest: "dest".into(),
			tables: vec![TableAgreement {
				table: "rows".into(),
				disagreements: vec![RowDisagreement {
					key: "k".into(),
					source: Some(Cid::raw(held)),
					dest: None,
				}],
				..default()
			}],
		};
		TableExport::lost(&report(b"one"), &report(b"one"))
			.xpect_eq(Some("rows/k".to_string()));
		TableExport::lost(&report(b"one"), &report(b"two")).xpect_none();
	}
}
