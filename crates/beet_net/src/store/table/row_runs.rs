//! [`RowRuns`]: rows in key order cut into runs, each a file of a backup.
use crate::prelude::*;
use beet_core::prelude::*;

/// Rows gathered in the order they are scanned into runs small enough to be a
/// file each, the whole never held.
///
/// Where a run ends is decided by the row after it, its key's hash against its
/// size, and not by how many came before. So the same rows make the same runs,
/// and a row added, changed or removed moves only the cuts nearest it: the
/// runs before are as they were, and those after are again from the next cut
/// both agree on.
pub(crate) struct RowRuns {
	/// The most bytes a run takes, but for a single row larger.
	most: u64,
	rows: Vec<(TableSpec, StoredRow)>,
	/// The bytes `rows` take in a file, about.
	size: u64,
}

impl RowRuns {
	/// The most bytes a run takes where a repo states no lower limit: beneath
	/// the 5 MB a PDS takes unless its operator says otherwise.
	const MOST: u64 = 4 * 1024 * 1024;

	/// Runs each beneath `limit`, the largest file wherever they are going
	/// takes.
	pub fn new(limit: Option<u64>) -> Self {
		Self {
			// a file is a little larger than its rows
			most: limit
				.map_or(Self::MOST, |limit| Self::MOST.min(limit / 4 * 3)),
			rows: Vec::new(),
			size: 0,
		}
	}

	/// Take the next row, answering the run it is not part of where one ends
	/// before it.
	pub fn push(
		&mut self,
		table: &TableSpec,
		row: StoredRow,
	) -> Option<Vec<(TableSpec, StoredRow)>> {
		let size = Self::row_size(&row);
		let ended = self.is_cut_before(table, row.key(), size).then(|| {
			self.size = 0;
			core::mem::take(&mut self.rows)
		});
		self.size += size;
		self.rows.push((table.clone(), row));
		ended
	}

	/// The last run, `None` where there were no rows.
	pub fn finish(self) -> Option<Vec<(TableSpec, StoredRow)>> {
		(!self.rows.is_empty()).then_some(self.rows)
	}

	fn is_cut_before(
		&self,
		table: &TableSpec,
		key: &TableKey,
		size: u64,
	) -> bool {
		if self.rows.is_empty() {
			return false;
		}
		// never a run of a few rows, then a cut about once in as many bytes,
		// so nearly none comes to the most, a cut the rows before it decide
		let least = (self.most / 8).max(1);
		let hash =
			digest_ext::stable_u64(format!("{}/{key}", table.name).as_bytes());
		self.size + size > self.most
			|| self.size >= least && hash % least < size
	}

	/// The bytes `row` takes in a file, about: its key twice, the index being
	/// one, and a long row in pages of its own.
	fn row_size(row: &StoredRow) -> u64 {
		let key = row.key().as_str().len() as u64;
		let text = row.row().to_json_string().len() as u64;
		let content = match text > TableArchive::PAGE {
			true => text.next_multiple_of(TableArchive::PAGE),
			false => text,
		};
		key * 2 + content + row.cid().as_str().len() as u64 + 32
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The rows `count` keys make, the ones at `edited` holding other text.
	fn rows(count: usize, edited: &[usize]) -> Vec<StoredRow> {
		(0..count)
			.map(|index| {
				let text = match edited.contains(&index) {
					true => "changed ".repeat(700),
					false => "text ".repeat(20 + index % 400),
				};
				StoredRow::new(
					format!("post-{index:06}"),
					Row::from_value(value!({ "text": text })).unwrap(),
				)
				.unwrap()
			})
			.collect()
	}

	/// The runs `rows` are cut into, beneath `limit`.
	fn cut(
		rows: Vec<StoredRow>,
		limit: u64,
	) -> Vec<Vec<(TableSpec, StoredRow)>> {
		let table = TableSpec::new("posts");
		let mut runs = RowRuns::new(Some(limit));
		let mut cut = Vec::new();
		for row in rows {
			cut.extend(runs.push(&table, row));
		}
		cut.extend(runs.finish());
		cut
	}

	/// Every file is beneath the limit, and an edit, wherever it is made,
	/// leaves nearly all of them as they were.
	#[beet_core::test]
	async fn an_edit_moves_the_nearest_cuts_alone() {
		const LIMIT: u64 = 256 * 1024;
		let fits = async |run: &[(TableSpec, StoredRow)]| {
			let file = TableArchive::file(run).await.unwrap();
			(file.len() as u64 <= LIMIT).xpect_true();
			file
		};
		let before = cut(rows(600, &[]), LIMIT);
		(before.len() > 12).xpect_true();
		for run in &before {
			fits(run).await;
		}
		// the same run is the same file, so a run is compared by its rows
		fits(&before[0]).await.xpect_eq(fits(&before[0]).await);
		let mut removed = rows(600, &[]);
		removed.remove(140);
		for after in
			[rows(601, &[]), rows(600, &[0]), rows(600, &[300]), removed]
		{
			let after = cut(after, LIMIT);
			let changed = after
				.iter()
				.filter(|run| !before.contains(run))
				.collect::<Vec<_>>();
			for run in &changed {
				fits(run).await;
			}
			changed
				.len()
				.xpect_greater_or_equal_to(1)
				.xpect_less_or_equal_to(3);
		}
	}

	/// A row larger than a run is a run of its own.
	#[beet_core::test]
	fn a_large_row_stands_alone() {
		let row = |key: &str, len: usize| {
			StoredRow::new(
				key,
				Row::from_value(value!({ "text": ("x".repeat(len)) })).unwrap(),
			)
			.unwrap()
		};
		let table = TableSpec::new("posts");
		let mut runs = RowRuns::new(Some(16 * 1024));
		runs.push(&table, row("a", 10)).xpect_none();
		runs.push(&table, row("b", 90_000))
			.unwrap()
			.len()
			.xpect_eq(1);
		runs.push(&table, row("c", 10)).unwrap().len().xpect_eq(1);
		runs.finish().unwrap().len().xpect_eq(1);
	}
}
