//! [`FormulaTable`], a table as formulas read it: its cells by slot and by
//! name, each with its value.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// A table read off its document, its cells' values typed.
///
/// Its columns are named by the last row of its header, its `thead`, else a
/// first row holding only `th`s, and its rows by their first cell. A cell
/// spanning rows is each of those rows', one spanning columns its first
/// column's alone.
#[derive(Debug)]
pub(super) struct FormulaTable {
	pub entity: Entity,
	/// What a formula in another table calls it.
	pub name: Option<SmolStr>,
	/// Whether it is a worksheet, whose slots go on past its last cell.
	pub is_worksheet: bool,
	pub size: UVec2,
	/// How many rows its header has.
	pub header_rows: u32,
	/// The first row of its footer, which no aggregate reads.
	pub footer_row: u32,
	/// Whether its footer is a `tfoot`, rather than found by its totals.
	pub has_tfoot: bool,
	/// Each column's name as written, by the column.
	pub headers: Vec<SmolStr>,
	/// Each column's own formula, the `col` holding it and its source.
	pub column_formulas: Vec<Option<(Entity, SmolStr)>>,
	pub cells: Vec<FormulaCell>,
	/// Each row's cells, those spanning into it from above too, by column.
	rows: Vec<Vec<usize>>,
	/// The columns each name in the header names.
	names: HashMap<String, Named>,
	/// The rows each first cell names.
	keys: HashMap<String, Named>,
}

/// One cell as formulas read it.
#[derive(Debug)]
pub(super) struct FormulaCell {
	pub place: GridCell,
	/// What it holds, or for a formula its last answer.
	pub value: FormulaResult,
	/// Its own formula.
	pub source: Option<SmolStr>,
	/// Which of the document's formulas it holds.
	pub formula: Option<usize>,
}

/// The column or row a name names, and how many share it.
#[derive(Debug)]
struct Named {
	index: u32,
	count: usize,
}

impl FormulaTable {
	/// `text` as names compare: in any case and by its words alone.
	pub(crate) fn normalize(text: &str) -> String {
		text.split_whitespace()
			.collect::<Vec<_>>()
			.join(" ")
			.to_lowercase()
	}

	/// Forms the table of `cells`, its names not yet read.
	pub fn new(
		entity: Entity,
		size: UVec2,
		sections: TableSections,
		cells: Vec<FormulaCell>,
	) -> Self {
		let mut rows = vec![Vec::new(); size.y as usize];
		for (index, cell) in cells.iter().enumerate() {
			for row in cell.place.start.y..=cell.place.last().y {
				if let Some(row) = rows.get_mut(row as usize) {
					row.push(index);
				}
			}
		}
		for row in &mut rows {
			row.sort_by_key(|index| cells[*index].place.start.x);
		}
		Self {
			entity,
			name: None,
			is_worksheet: false,
			size,
			header_rows: sections.header,
			footer_row: size.y - sections.footer,
			has_tfoot: sections.footer > 0,
			headers: Vec::new(),
			column_formulas: Vec::new(),
			cells,
			rows,
			names: default(),
			keys: default(),
		}
	}

	/// Reads the names of its columns, `headers`, and of its rows.
	pub fn read_names(&mut self, headers: Vec<SmolStr>) {
		let count = |names: Vec<(String, u32)>| {
			let mut counted = HashMap::<String, Named>::default();
			for (name, index) in names {
				counted
					.entry(name)
					.or_insert(Named { index, count: 0 })
					.count += 1;
			}
			counted
		};
		self.names = headers
			.iter()
			.enumerate()
			.filter(|(_, name)| !name.trim().is_empty())
			.map(|(column, name)| (Self::normalize(name), column as u32))
			.collect::<Vec<_>>()
			.xmap(count);
		self.headers = headers;
		self.keys = (self.header_rows..self.size.y)
			.filter_map(|row| {
				let key =
					Self::name_of(&self.value(UVec2::new(0, row), false))?;
				Some((key, row))
			})
			.collect::<Vec<_>>()
			.xmap(count);
	}

	/// The formula every body cell of `slot`'s column with none of its own
	/// computes, and the `col` holding it.
	pub fn column_formula(&self, slot: UVec2) -> Option<&(Entity, SmolStr)> {
		self.body()
			.contains(&slot.y)
			.then(|| self.column_formulas.get(slot.x as usize)?.as_ref())?
	}

	/// The name a cell holding `value` gives its row, and what a key asks for:
	/// text by what it reads as, so `1,200` and `1200` are one name however each
	/// came to be there, and `007` is a code of its own.
	pub fn name_of(value: &FormulaResult) -> Option<String> {
		let value = match value.as_ref().ok()? {
			FormulaValue::Text(text) => FormulaValue::read(text).ok()?,
			value => value.clone(),
		};
		(!value.is_blank()).then(|| Self::normalize(&value.to_string()))
	}

	/// The rows an aggregate reads, from the first to past the last.
	pub fn body(&self) -> core::ops::Range<u32> {
		self.header_rows..self.footer_row.max(self.header_rows)
	}

	/// The cell holding `slot`, by starting there or spanning over it.
	pub fn cell_at(&self, slot: UVec2) -> Option<usize> {
		let row = self.rows.get(slot.y as usize)?;
		let after = row.partition_point(|index| {
			self.cells[*index].place.start.x <= slot.x
		});
		row.get(after.checked_sub(1)?)
			.copied()
			.filter(|index| self.cells[*index].place.contains(slot))
	}

	/// What `slot` holds, a cell spanning down into it included where
	/// `spanned`, and nothing for one spanning in from the left.
	pub fn value(&self, slot: UVec2, spanned: bool) -> FormulaResult {
		self.cell_at(slot)
			.map(|index| &self.cells[index])
			.filter(|cell| {
				cell.place.start.x == slot.x
					&& (spanned || cell.place.start.y == slot.y)
			})
			.map(|cell| cell.value.clone())
			.unwrap_or(Ok(FormulaValue::Blank))
			.map_err(|error| error.from_cell(|| self.describe(slot)))
	}

	/// The first row of the cell `slot` reads, above it where one spans down.
	pub fn read_row(&self, slot: UVec2) -> u32 {
		self.cell_at(slot)
			.map(|index| self.cells[index].place.start.y)
			.unwrap_or(slot.y)
	}

	/// The column called `name`, refusing a name none or two have.
	pub fn column(&self, name: &str) -> Result<u32, FormulaError> {
		let error = |reason: String| {
			Err(FormulaError::new(FormulaErrorCode::Name, reason))
		};
		match self.names.get(&Self::normalize(name)) {
			Some(Named { index, count: 1 }) => (*index).xok(),
			Some(Named { count, .. }) => {
				error(format!("{count} columns are called `{name}`"))
			}
			None if self.names.is_empty() => error(format!(
				"no column is called `{name}`, the table having no header, so its cells are named by slot, ie `B3`"
			)),
			None => error(format!(
				"no column is called `{name}`, the columns being {}",
				self.headers
					.iter()
					.filter(|name| !name.trim().is_empty())
					.map(|name| format!("`{name}`"))
					.collect::<Vec<_>>()
					.join(", ")
			)),
		}
	}

	/// The row whose first cell is `key`, refusing a key none or two have.
	pub fn row(&self, key: &FormulaValue) -> Result<u32, FormulaError> {
		let error = |reason: String| {
			Err(FormulaError::new(FormulaErrorCode::NotAvailable, reason))
		};
		let name = Self::name_of(&Ok(key.clone())).unwrap_or_default();
		match self.keys.get(&name) {
			Some(Named { index, count: 1 }) => (*index).xok(),
			Some(Named { count, .. }) => {
				error(format!("{count} rows are called \"{key}\""))
			}
			None => error(format!("no row is called \"{key}\"")),
		}
	}

	/// Whether `slot` names a column or a row, so a change there may change
	/// what a formula reads.
	pub fn is_name(&self, slot: UVec2) -> bool {
		slot.y < self.header_rows || slot.x == 0
	}

	/// The cell at `slot` as a person knows it, ie `Cost of "Beets"`, else by
	/// its slot, ie `B3`.
	pub fn describe(&self, slot: UVec2) -> String {
		let header = self
			.headers
			.get(slot.x as usize)
			.filter(|name| !name.trim().is_empty());
		let key = self
			.cell_at(UVec2::new(0, slot.y))
			.and_then(|index| self.cells[index].value.as_ref().ok())
			.filter(|value| !value.is_blank() && slot.x > 0);
		match (header, key) {
			_ if slot.y < self.header_rows => A1Reference(slot).to_string(),
			(Some(header), Some(key)) => format!("{header} of \"{key}\""),
			(Some(header), None) => {
				format!("{header} in row {}", slot.y as u64 + 1)
			}
			_ => A1Reference(slot).to_string(),
		}
	}
}
