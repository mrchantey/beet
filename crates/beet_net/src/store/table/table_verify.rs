//! [`TableVerify`]: two table stores compared row for row, read only.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::VecDeque;
use beet_core::prelude::*;
use core::cmp::Ordering;

/// Compares a partition of two [`TableStore`]s row for row, writing nothing:
/// every table either lists, or the named set
/// [`with_tables`](Self::with_tables) gives. Both are read in key order a
/// page at a time and merged, so a table of any size is compared in the
/// memory of two pages.
///
/// The answer is a [`TableVerifyReport`], serializable and checked with
/// [`agrees`](TableVerifyReport::agrees): per table the rows each side holds,
/// per UTC day where the keys are [`Tid`]s, and every disagreement by key, a
/// row the destination lacks, holds beyond the source or holds with another
/// cid. It is the evidence a deletion waits on, so it reports and never
/// repairs: a disagreement is fixed by [`TableCopy`], then verified again.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let source = TableStore::new(InMemoryTableStore::new());
/// let dest = TableStore::new(InMemoryTableStore::new());
/// source.table::<TableItem<u32>>().push(TableItem::new(7)).await?;
/// let verify = TableVerify::new(source.clone(), dest.clone());
/// verify.run().await?.agrees().xpect_false();
/// TableCopy::new(source, dest).run().await?;
/// verify.run().await?.agrees().xpect_true();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, SetWith)]
pub struct TableVerify {
	/// The store compared against.
	#[set_with(skip)]
	source: TableStore,
	/// The store checked.
	#[set_with(skip)]
	dest: TableStore,
	/// The tables compared, every table either side lists when empty.
	tables: Vec<TableSpec>,
	/// The most rows read in one page from each side.
	page: usize,
}

/// What a [`TableVerify`] found, one artifact a deletion gate reads.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableVerifyReport {
	/// The source described, ie `dynamo table beetmania--prod--events`.
	pub source: String,
	/// The destination described.
	pub dest: String,
	/// Each table compared, by name.
	pub tables: Vec<TableAgreement>,
}

/// How one table of a [`TableVerifyReport`] compares.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TableAgreement {
	/// The table's name.
	pub table: SmolStr,
	/// The rows each side holds, by UTC day where a key is a [`Tid`], the
	/// rest under `None`.
	pub days: Vec<DayAgreement>,
	/// Every key the two sides disagree on.
	pub disagreements: Vec<RowDisagreement>,
}

/// The rows of one UTC day, or of every key that is not a [`Tid`] when
/// `day` is `None`, on each side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DayAgreement {
	/// The day, `None` for keys that are not TIDs.
	pub day: Option<Date>,
	/// The rows the source holds.
	pub source: usize,
	/// The rows the destination holds.
	pub dest: usize,
	/// The keys of the day the two disagree on.
	pub disagreements: usize,
}

/// One key two stores disagree on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RowDisagreement {
	/// The row's key.
	pub key: TableKey,
	/// The cid the source holds, `None` when it holds no row.
	pub source: Option<Cid>,
	/// The cid the destination holds, `None` when it holds no row.
	pub dest: Option<Cid>,
}

impl TableVerify {
	/// Compare every table of `dest` with `source`.
	pub fn new(source: TableStore, dest: TableStore) -> Self {
		Self {
			source,
			dest,
			tables: Vec::new(),
			page: TableCopy::PAGE,
		}
	}

	/// Compare the stores, see [`TableVerify`].
	pub async fn run(&self) -> Result<TableVerifyReport> {
		let mut report = TableVerifyReport {
			source: self.source.describe(),
			dest: self.dest.describe(),
			tables: Vec::new(),
		};
		for table in self.tables().await? {
			report.tables.push(self.compare(&table).await?);
		}
		report.xok()
	}

	/// The tables to compare, by name.
	async fn tables(&self) -> Result<Vec<TableSpec>> {
		if !self.tables.is_empty() {
			return self.tables.clone().xok();
		}
		let mut names = self.source.tables().await?;
		names.extend(self.dest.tables().await?);
		names.sort();
		names.dedup();
		names
			.into_iter()
			.map(TableSpec::new)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Merge `table`'s rows of both sides in key order.
	async fn compare(&self, table: &TableSpec) -> Result<TableAgreement> {
		let mut source = RowStream::new(&self.source, table, self.page);
		let mut dest = RowStream::new(&self.dest, table, self.page);
		let mut agreement = TableAgreement {
			table: table.name.clone(),
			..default()
		};
		let mut days = BTreeMap::<Option<Date>, DayAgreement>::new();
		loop {
			let order = match (
				source.peek().await?.map(|row| row.key().clone()),
				dest.peek().await?.map(|row| row.key().clone()),
			) {
				(None, None) => break,
				(Some(left), Some(right)) => left.cmp(&right),
				(Some(_), None) => Ordering::Less,
				(None, Some(_)) => Ordering::Greater,
			};
			let (left, right) = match order {
				Ordering::Equal => (source.next(), dest.next()),
				Ordering::Less => (source.next(), None),
				Ordering::Greater => (None, dest.next()),
			};
			let key = left.as_ref().or(right.as_ref()).unwrap().key().clone();
			let day = Tid::parse(key.as_str())
				.ok()
				.map(|tid| Date::from(tid.timestamp()));
			let tally = days.entry(day).or_insert(DayAgreement {
				day,
				source: 0,
				dest: 0,
				disagreements: 0,
			});
			tally.source += left.is_some() as usize;
			tally.dest += right.is_some() as usize;
			let (left, right) = (
				left.map(|row| row.cid().clone()),
				right.map(|row| row.cid().clone()),
			);
			if left != right {
				tally.disagreements += 1;
				agreement.disagreements.push(RowDisagreement {
					key,
					source: left,
					dest: right,
				});
			}
		}
		agreement.days = days.into_values().collect();
		agreement.xok()
	}
}

impl TableVerifyReport {
	/// Whether every table holds the same rows on both sides.
	pub fn agrees(&self) -> bool {
		self.tables
			.iter()
			.all(|table| table.disagreements.is_empty())
	}

	/// Every disagreement, beside the table it is in.
	pub fn disagreements(
		&self,
	) -> impl Iterator<Item = (&SmolStr, &RowDisagreement)> {
		self.tables.iter().flat_map(|table| {
			table.disagreements.iter().map(|row| (&table.table, row))
		})
	}

	/// The rows each side holds across every table, source then
	/// destination.
	pub fn rows(&self) -> (usize, usize) {
		self.tables
			.iter()
			.flat_map(|table| &table.days)
			.fold((0, 0), |(source, dest), day| {
				(source + day.source, dest + day.dest)
			})
	}
}

/// One table's rows in key order, read a page at a time.
struct RowStream<'a> {
	store: &'a TableStore,
	table: &'a TableSpec,
	scan: Option<Scan>,
	rows: VecDeque<StoredRow>,
}

impl<'a> RowStream<'a> {
	fn new(store: &'a TableStore, table: &'a TableSpec, page: usize) -> Self {
		Self {
			store,
			table,
			scan: Some(Scan::default().limit(page)),
			rows: VecDeque::new(),
		}
	}

	/// The next row, reading a page when none is held.
	async fn peek(&mut self) -> Result<Option<&StoredRow>> {
		while self.rows.is_empty()
			&& let Some(scan) = self.scan.take()
		{
			let page =
				self.store.scan(self.table.clone(), scan.clone()).await?;
			self.rows.extend(page.rows);
			self.scan =
				page.cursor.map(|cursor| scan.with_cursor(Some(cursor)));
		}
		self.rows.front().xok()
	}

	/// Take the row [`peek`](Self::peek) answered.
	fn next(&mut self) -> Option<StoredRow> { self.rows.pop_front() }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use table_test::NamedRow;

	/// A missing, a changed and an extra row, each named by key and counted
	/// on its day, and two TID days apart from the keys that are not.
	#[beet_core::test]
	async fn names_every_disagreement() {
		let source = TableStore::new(InMemoryTableStore::new());
		let dest = TableStore::new(InMemoryTableStore::new());
		for store in [&source, &dest] {
			let rows = store.table::<NamedRow>();
			rows.put(NamedRow::new("same", 1)).await.unwrap();
			rows.put(NamedRow::new("changed", 1)).await.unwrap();
		}
		source
			.table::<NamedRow>()
			.put(NamedRow::new("missing", 1))
			.await
			.unwrap();
		dest.table::<NamedRow>()
			.put(NamedRow::new("changed", 2))
			.await
			.unwrap();
		dest.table::<NamedRow>()
			.put(NamedRow::new("extra", 1))
			.await
			.unwrap();
		let day = Date::parse("2026-03-04").unwrap();
		let items = source.table::<TableItem<u32>>();
		let mut item = TableItem::new(1);
		item.id = Tid::random_at(day.timestamp());
		items.put(item).await.unwrap();
		let report = TableVerify::new(source, dest)
			.with_page(1)
			.run()
			.await
			.unwrap();
		report.agrees().xpect_false();
		report.rows().xpect_eq((4, 3));
		let named = &report.tables[0];
		named.table.as_str().xpect_eq("named_rows");
		named
			.disagreements
			.iter()
			.map(|row| {
				(row.key.as_str(), row.source.is_some(), row.dest.is_some())
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("changed", true, true),
				("extra", false, true),
				("missing", true, false),
			]);
		named.days.len().xpect_eq(1);
		named.days[0].day.xpect_none();
		let tids = &report.tables[1];
		tids.days[0].day.xpect_eq(Some(day));
		tids.days[0].source.xpect_eq(1);
		tids.days[0].dest.xpect_eq(0);
		// the artifact reads back as written
		let json = json_ext::to_string(&report).unwrap();
		json_ext::from_str::<TableVerifyReport>(&json)
			.unwrap()
			.xpect_eq(report);
	}
}
