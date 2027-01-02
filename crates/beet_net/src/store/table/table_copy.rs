//! [`TableCopy`]: the rows of one table store's partition copied into
//! another's.
use crate::prelude::*;
use beet_core::prelude::*;

/// Copies a partition's rows from one [`TableStore`] to another, whatever
/// either backend is: every table the source lists, or the named set
/// [`with_tables`](Self::with_tables) gives.
///
/// Each table is read a page at a time in key order. A row the destination
/// already holds with the same cid is skipped, every other is written under
/// its key, and the page is read back from the destination, each row's
/// carried cid and its content hashed again compared with the source's, so a
/// backend that would store a row differently fails the copy rather than
/// passing it on. So a rerun rewrites nothing, a copy interrupted part way
/// ([`TableCopyInterrupted`]) resumes from its cursor
/// ([`with_resume`](Self::with_resume)), and a second pass bounded by
/// [`with_since`](Self::with_since) copies only what arrived after the first.
///
/// A copy never removes a row: one the destination holds and the source does
/// not stays, and [`TableVerify`] names it.
///
/// A table named only by its name carries no secondary index. Every backend
/// derives its indexes from the row type when that type is next used.
/// `DynamoStore` keeps an index entry on each row, which it gives the rows
/// that lack one at an index's first scan alone, so copy into a table already
/// scanned by one with the row type's [`TableSpec::of`].
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let source = TableStore::new(InMemoryTableStore::new());
/// let dest = TableStore::new(InMemoryTableStore::new());
/// source.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
/// let copy = TableCopy::new(source, dest.clone());
/// copy.run().await?.written.xpect_eq(1);
/// // a rerun finds every row already there
/// copy.run().await?.written.xpect_eq(0);
/// dest.table::<TableItem<u32>>().get_all().await?.len().xpect_eq(1);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, SetWith)]
pub struct TableCopy {
	/// The store read from.
	#[set_with(skip)]
	source: TableStore,
	/// The store written to.
	#[set_with(skip)]
	dest: TableStore,
	/// The tables copied, every table the source lists when empty.
	tables: Vec<TableSpec>,
	/// Copy only the rows keyed from the start of this UTC day, in a table
	/// whose keys are [`Tid`]s; a table keyed otherwise is copied whole, its
	/// unchanged rows skipped.
	#[set_with(unwrap_option)]
	since: Option<Date>,
	/// Where an interrupted copy stopped: its table's rows after the key, and
	/// every table after it.
	#[set_with(unwrap_option)]
	resume: Option<TableCursor>,
	/// The most rows read in one page.
	page: usize,
	/// Write only the rows the destination has none of, leaving each it holds
	/// otherwise, one written there as this copies among them.
	keep_held: bool,
}

/// A place in a [`TableCopy`]: a key of a table, written `<table>/<key>`, a
/// table name holding no `/`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCursor {
	/// The table.
	pub table: SmolStr,
	/// The last key landed.
	pub key: TableKey,
}

/// What a [`TableCopy`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableCopyReport {
	/// The tables copied, in the order they were.
	pub tables: Vec<SmolStr>,
	/// The rows read from the source.
	pub read: usize,
	/// The rows written, the rest already in the destination.
	pub written: usize,
	/// The rows the destination holds otherwise, or none of since they landed:
	/// another's writes, [`with_keep_held`](TableCopy::with_keep_held) leaves.
	#[serde(default)]
	pub kept: usize,
	/// The last row landed, `None` when there were none.
	pub cursor: Option<TableCursor>,
}

/// A [`TableCopy`] stopped by `cause`, every row up to `resume` landed and
/// verified: run it again [`with_resume`](TableCopy::with_resume) to go on.
#[derive(Debug, thiserror::Error)]
#[error(
	"table copy interrupted, {}: {cause}",
	resume.as_ref().map_or_else(
		|| "nothing landed yet".to_string(),
		|resume| format!("resume after `{resume}`")
	)
)]
pub struct TableCopyInterrupted {
	/// The last row landed, `None` when none had.
	pub resume: Option<TableCursor>,
	/// Why it stopped.
	pub cause: BevyError,
}

impl TableCopy {
	/// The default rows a page.
	pub const PAGE: usize = 500;

	/// The most rows written in one atomic batch: a DynamoDB transaction's
	/// limit, the smallest any backend sets.
	pub const BATCH: usize = 100;

	/// Copy every table of `source` into `dest`.
	pub fn new(source: TableStore, dest: TableStore) -> Self {
		Self {
			source,
			dest,
			tables: Vec::new(),
			since: None,
			resume: None,
			page: Self::PAGE,
			keep_held: false,
		}
	}

	/// Copy the rows, see [`TableCopy`].
	///
	/// ## Errors
	/// Errors with [`TableCopyInterrupted`] when a read, a write or the
	/// verification of what arrived fails.
	pub async fn run(&self) -> Result<TableCopyReport> {
		let mut report = TableCopyReport::default();
		for table in self.tables().await? {
			report.tables.push(table.name.clone());
			if let Err(cause) = self.copy_table(&table, &mut report).await {
				return Err(TableCopyInterrupted {
					resume: report.cursor.or_else(|| self.resume.clone()),
					cause,
				}
				.into());
			}
		}
		report.xok()
	}

	/// The tables to copy, by name, from the resumed one on.
	async fn tables(&self) -> Result<Vec<TableSpec>> {
		let mut tables = match self.tables.is_empty() {
			true => self
				.source
				.tables()
				.await?
				.into_iter()
				.map(TableSpec::new)
				.collect(),
			false => self.tables.clone(),
		};
		tables.sort_by(|left, right| left.name.cmp(&right.name));
		if let Some(resume) = &self.resume {
			tables.retain(|table| table.name >= resume.table);
		}
		tables.xok()
	}

	/// Copy `table` page by page, recording each landed page in `report`.
	async fn copy_table(
		&self,
		table: &TableSpec,
		report: &mut TableCopyReport,
	) -> Result {
		let mut scan = self.start(table).await?.limit(self.page);
		loop {
			let page = self.source.scan(table.clone(), scan.clone()).await?;
			report.read += page.rows.len();
			self.copy_page(table, &page.rows, report).await?;
			if let Some(last) = page.rows.last() {
				report.cursor = Some(TableCursor {
					table: table.name.clone(),
					key: last.key().clone(),
				});
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return Ok(()),
			}
		}
	}

	/// Where `table`'s copy starts: after the resumed key, else from the
	/// first key of the `since` day where its keys are TIDs, else its start.
	async fn start(&self, table: &TableSpec) -> Result<Scan> {
		if let Some(resume) = self
			.resume
			.as_ref()
			.filter(|resume| resume.table == table.name)
		{
			return Scan::default().after(resume.key.clone()).xok();
		}
		let Some(since) = self.since else {
			return Scan::default().xok();
		};
		let first = self
			.source
			.scan(table.clone(), Scan::default().limit(1))
			.await?
			.rows
			.into_iter()
			.next();
		match first.is_some_and(|row| Tid::parse(row.key().as_str()).is_ok()) {
			true => Scan::default().from(TableCursor::tid_floor(since)),
			false => Scan::default(),
		}
		.xok()
	}

	/// Write the rows of `rows` the destination lacks, or holds otherwise
	/// unless those are kept, then check every one of them arrived as sent,
	/// counting those written and those kept in `report`.
	async fn copy_page(
		&self,
		table: &TableSpec,
		rows: &[StoredRow],
		report: &mut TableCopyReport,
	) -> Result {
		let (Some(first), Some(last)) = (rows.first(), rows.last()) else {
			return OK;
		};
		let range = Scan::default().from(first.key()).through(last.key());
		let held = self
			.dest
			.scan_all(table.clone(), range.clone())
			.await?
			.into_iter()
			.map(|row| (row.key().clone(), row.cid().clone()))
			.collect::<HashMap<_, _>>();
		let writes = rows
			.iter()
			.filter(|row| match held.get(row.key()) {
				Some(held) => !self.keep_held && held != row.cid(),
				None => true,
			})
			.collect::<Vec<_>>();
		report.written += self.write(table, &writes).await?;
		let arrived = self
			.dest
			.scan_all(table.clone(), range)
			.await?
			.into_iter()
			.map(|row| (row.key().clone(), row))
			.collect::<HashMap<_, _>>();
		for row in rows {
			let landed = arrived.get(row.key());
			let is_whole = match landed {
				Some(landed) => landed.row().cid()? == *landed.cid(),
				None => self.keep_held,
			};
			let agrees = landed.is_some_and(|landed| landed.cid() == row.cid());
			if self.keep_held && is_whole {
				report.kept += usize::from(!agrees);
			} else if !is_whole || !agrees {
				bevybail!(
					"`{}` row `{}` did not arrive in {} as it left {}: sent \
					 cid {}, found {}",
					table.name,
					row.key(),
					self.dest.describe(),
					self.source.describe(),
					row.cid(),
					landed.map_or_else(
						|| "no row".to_string(),
						|landed| landed.cid().to_string()
					)
				);
			}
		}
		OK
	}

	/// Write `rows` into the destination, answering how many: in atomic
	/// batches of [`Self::BATCH`] where it takes one, so a copy through a
	/// mount is a request a batch rather than a row, else row by row.
	async fn write(
		&self,
		table: &TableSpec,
		rows: &[&StoredRow],
	) -> Result<usize> {
		if !self.dest.supports(Capability::AtomicApply) {
			return self.write_each(table, rows).await;
		}
		let mut written = 0;
		for batch in rows.chunks(Self::BATCH) {
			let writes = batch
				.iter()
				.map(|row| TableWrite::Put {
					table: table.clone(),
					row: (*row).clone(),
					precondition: self.precondition(),
				})
				.collect();
			written += match self.dest.apply(writes).await {
				Ok(_) => batch.len(),
				// one of them was written there since, so each is its own
				Err(err) if self.keep_held && TableError::is_conflict(&err) => {
					self.write_each(table, batch).await?
				}
				Err(err) => return Err(err),
			};
		}
		written.xok()
	}

	/// Write `rows` into the destination one by one, answering how many.
	async fn write_each(
		&self,
		table: &TableSpec,
		rows: &[&StoredRow],
	) -> Result<usize> {
		async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			rows.iter().map(async |row| {
				let put = self
					.dest
					.put(table.clone(), (*row).clone(), self.precondition())
					.await;
				match put {
					Ok(_) => 1,
					Err(err)
						if self.keep_held && TableError::is_conflict(&err) =>
					{
						0
					}
					Err(err) => return Err(err),
				}
				.xok()
			}),
		)
		.await?
		.into_iter()
		.sum::<usize>()
		.xok()
	}

	/// What each write requires of the destination.
	fn precondition(&self) -> Precondition {
		match self.keep_held {
			true => Precondition::Absent,
			false => Precondition::Any,
		}
	}
}

impl TableCursor {
	/// The least [`Tid`] key of `day`, so a scan from it holds every TID
	/// minted on or after that day.
	pub fn tid_floor(day: Date) -> TableKey {
		Tid::from_parts(day.timestamp().millis() as u64 * 1_000, 0).into()
	}

	/// The cursor written `<table>/<key>`.
	///
	/// ## Errors
	/// Errors when `text` holds no `/`.
	pub fn parse(text: &str) -> Result<Self> {
		let (table, key) = text.split_once('/').ok_or_else(|| {
			bevyhow!("table cursor `{text}` is not written `<table>/<key>`")
		})?;
		Self {
			table: table.into(),
			key: key.into(),
		}
		.xok()
	}
}

impl core::fmt::Display for TableCursor {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}/{}", self.table, self.key)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use table_test::NamedRow;
	use table_test::OtherRow;

	fn memory() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	/// `count` named rows keyed `k00`, `k01`, ..
	async fn seed(store: &TableStore, count: u32) {
		let rows = store.table::<NamedRow>();
		for i in 0..count {
			rows.put(NamedRow::new(format!("k{i:02}"), i as i64))
				.await
				.unwrap();
		}
	}

	/// Every table, every row, and a rerun writing nothing.
	#[beet_core::test]
	async fn copies_every_table() {
		let (source, dest) = (memory(), memory());
		seed(&source, 7).await;
		source
			.table::<OtherRow>()
			.put(OtherRow { key: "o".into() })
			.await
			.unwrap();
		let copy = TableCopy::new(source.clone(), dest.clone()).with_page(3);
		let report = copy.run().await.unwrap();
		report.read.xpect_eq(8);
		report.written.xpect_eq(8);
		report.tables.len().xpect_eq(2);
		copy.run().await.unwrap().written.xpect_eq(0);
		TableVerify::new(source, dest)
			.run()
			.await
			.unwrap()
			.agrees()
			.xpect_true();
	}

	/// A copy stopped part way names where it stopped, and resuming there
	/// reads nothing before it.
	#[beet_core::test]
	async fn resumes_where_it_stopped() {
		let source = memory();
		seed(&source, 6).await;
		let faulty = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault_after(TableOp::Apply, 1, TableFault::Unavailable);
		let dest = TableStore::new(faulty.clone());
		let copy = TableCopy::new(source.clone(), dest.clone())
			.with_tables(vec![TableSpec::of::<NamedRow>()])
			.with_page(2);
		let err = copy.run().await.unwrap_err();
		let resume = err
			.downcast_ref::<TableCopyInterrupted>()
			.unwrap()
			.resume
			.clone()
			.unwrap();
		resume.to_string().xpect_ends_with("/k01");
		faulty.set_fault(TableOp::Apply, None);
		let report = copy.with_resume(resume).run().await.unwrap();
		report.read.xpect_eq(4);
		report.written.xpect_eq(4);
		TableVerify::new(source, dest)
			.run()
			.await
			.unwrap()
			.agrees()
			.xpect_true();
	}

	/// A page is written in atomic batches where the destination takes
	/// them, a request a batch through a mount rather than one a row.
	#[beet_core::test]
	async fn writes_a_page_in_batches() {
		let source = memory();
		seed(&source, 250).await;
		let faulty = FaultyTableStore::new(InMemoryTableStore::new());
		TableCopy::new(source, TableStore::new(faulty.clone()))
			.run()
			.await
			.unwrap()
			.written
			.xpect_eq(250);
		faulty.calls(TableOp::Apply).xpect_eq(3);
		faulty.calls(TableOp::Put).xpect_eq(0);
	}

	/// A second pass from a day reads only the TIDs minted since, and a
	/// table keyed otherwise whole.
	#[beet_core::test]
	async fn copies_the_delta() {
		let (source, dest) = (memory(), memory());
		let items = source.table::<TableItem<u32>>();
		let old = Date::parse("2026-01-01").unwrap();
		let new = Date::parse("2026-02-01").unwrap();
		for (day, value) in [(old, 1), (old, 2), (new, 3)] {
			let mut item = TableItem::new(value);
			item.id = Tid::random_at(day.timestamp());
			items.put(item).await.unwrap();
		}
		seed(&source, 2).await;
		let report = TableCopy::new(source, dest)
			.with_since(new)
			.run()
			.await
			.unwrap();
		report.read.xpect_eq(3);
	}

	#[beet_core::test]
	fn parses_a_cursor() {
		let cursor = TableCursor::parse("org.beet.net.kvEntry/a/b").unwrap();
		cursor.table.as_str().xpect_eq("org.beet.net.kvEntry");
		cursor.key.as_str().xpect_eq("a/b");
		cursor.to_string().xpect_eq("org.beet.net.kvEntry/a/b");
		TableCursor::parse("nokey").unwrap_err();
	}

	/// A SQLite file copied into a partition of a native partition host,
	/// whose rows land as each object's would.
	#[cfg(all(feature = "sqlite", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn sqlite_into_a_partition_host() {
		let dir = TempDir::new_ws().unwrap();
		let source = TableStore::new(SqliteStore::new(dir.join("source.db")));
		seed(&source, 12).await;
		let host = PartitionHost::new(dir.join("host"));
		let dest = TableStore::new(host.client().await.unwrap())
			.partition("lobby")
			.unwrap();
		TableCopy::new(source.clone(), dest.clone())
			.with_page(5)
			.run()
			.await
			.unwrap()
			.written
			.xpect_eq(12);
		TableVerify::new(source, dest.clone())
			.run()
			.await
			.unwrap()
			.agrees()
			.xpect_true();
		host.database(Some(&PartitionId::parse("lobby").unwrap()))
			.xmap(TableStore::new)
			.tables()
			.await
			.unwrap()
			.xpect_eq(vec![SmolStr::from("named_rows")]);
	}

	/// DynamoDB Local copied into Durable Objects under `wrangler dev`, the
	/// two verified agreeing, then a pass from today copying only the new
	/// row.
	#[cfg(all(feature = "aws", feature = "ureq", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "needs DynamoDB Local on 127.0.0.1:8000 and a Worker under wrangler dev on 127.0.0.1:8787"]
	async fn dynamo_local_into_an_object() {
		let partition = format!("copy-{}", Tid::now());
		let dynamo = TableStore::new(
			DynamoStore::new("beet-local-copy", "us-west-2")
				.with_endpoint("http://127.0.0.1:8000"),
		);
		dynamo.store_try_create().await.unwrap();
		let source = dynamo.partition(&partition).unwrap();
		seed(&source, 30).await;
		let items = source.table::<TableItem<u32>>();
		for value in 0..5 {
			items.push(TableItem::new(value)).await.unwrap();
		}
		let dest = TableStore::new(table_test::wrangler_dev("tables").await)
			.partition(&partition)
			.unwrap();
		let copy = TableCopy::new(source.clone(), dest.clone()).with_page(7);
		copy.run().await.unwrap().written.xpect_eq(35);
		let verify = TableVerify::new(source.clone(), dest.clone());
		verify.run().await.unwrap().agrees().xpect_true();
		items.push(TableItem::new(5)).await.unwrap();
		verify.run().await.unwrap().agrees().xpect_false();
		copy.with_since(Date::today())
			.run()
			.await
			.unwrap()
			.written
			.xpect_eq(1);
		verify.run().await.unwrap().agrees().xpect_true();
		dest.store_remove().await.unwrap();
		dynamo.store_remove().await.unwrap();
	}
}
