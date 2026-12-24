//! [`LinkedFormula`], a formula with every name found in its document, so it
//! can say what it reads before it runs, and run.
use super::formula_function::FormulaFold;
use super::formula_table::FormulaTable;
use super::*;
use beet_core::prelude::*;

/// A formula whose names are found, shared by every cell of its table
/// holding the same text, since what it says is of its row.
#[derive(Debug)]
pub(super) struct LinkedFormula {
	pub expr: LinkedExpr,
	/// What it reads.
	reads: Vec<LinkedRead>,
	/// The columns of its own table its aggregates fold, each run by its
	/// first and last.
	aggregated: Vec<(u32, u32)>,
	/// Whether a workbook's formula says the same with the same text.
	pub is_portable: bool,
}

/// An expression whose names are found.
#[derive(Debug, Clone)]
pub(super) enum LinkedExpr {
	/// A literal, or why a name names nothing.
	Value(FormulaResult),
	Cell(LinkedCell),
	Range(LinkedRange),
	/// The cell of `column` in the row the key names.
	Lookup {
		table: usize,
		column: u32,
		key: Box<Self>,
	},
	Negate(Box<Self>),
	Percent(Box<Self>),
	Binary(FormulaOperator, Box<Self>, Box<Self>),
	Call(FormulaFunction, Vec<Self>),
	/// An aggregate that is the same whichever row asks, worked out once.
	Shared(Box<Self>),
	/// An aggregate of `each`, worked out in every row of the table's body.
	Each {
		function: FormulaFunction,
		table: usize,
		each: Box<Self>,
	},
}

/// One cell of the document's table at `table`.
#[derive(Debug, Clone)]
pub(super) struct LinkedCell {
	pub table: usize,
	pub column: u32,
	pub row: LinkedRow,
	/// The slot as written, for one named by its slot.
	pub slot: Option<SlotReference>,
}

/// The row a cell is read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum LinkedRow {
	/// The row being worked out, or one so many above it.
	Current { above: u32 },
	/// One row, whichever is being worked out.
	Fixed(u32),
}

/// The slots between two corners, inclusive.
#[derive(Debug, Clone)]
pub(super) struct LinkedRange {
	pub table: usize,
	/// Its slots, clipped to its table's, the last before the first where the
	/// table has none of them.
	pub slots: URect,
	/// The range as written.
	pub spelling: SmolStr,
}

/// Cells a formula reads: columns of a table, over rows.
#[derive(Debug, Clone)]
pub(super) struct LinkedRead {
	pub table: usize,
	/// The first and last column.
	pub columns: (u32, u32),
	pub rows: LinkedRows,
}

/// The rows a [`LinkedRead`] is over.
#[derive(Debug, Clone, Copy)]
pub(super) enum LinkedRows {
	/// The formula's own, or one so many above it.
	Current { above: u32 },
	/// The first and last row.
	Fixed(u32, u32),
}

impl LinkedFormula {
	/// Links `source`, written in the table at `own`, to `tables`.
	pub fn link(tables: &[FormulaTable], own: usize, source: &str) -> Self {
		let mut linker = FormulaLinker {
			tables,
			own,
			frames: vec![LinkFrame {
				table: own,
				is_iterated: false,
			}],
			reads: Vec::new(),
			aggregated: Vec::new(),
		};
		let (expr, is_portable) = match FormulaParser::parse(source) {
			Ok((expr, is_portable)) => (linker.link(&expr, 0), is_portable),
			Err(error) => (LinkedExpr::Value(Err(error)), false),
		};
		Self {
			expr,
			reads: linker.reads,
			aggregated: linker.aggregated,
			is_portable,
		}
	}

	/// What it reads from a cell in `row`: a table, its first and last column
	/// and its first and last row, each run of rows begun by the cell
	/// spanning into it.
	pub fn reads<'a>(
		&'a self,
		tables: &'a [FormulaTable],
		row: u32,
	) -> impl Iterator<Item = (usize, URect)> + 'a {
		self.reads.iter().filter_map(move |read| {
			let table = &tables[read.table];
			let (first, last) = match read.rows {
				LinkedRows::Current { above } => {
					let row = row.checked_sub(above).filter(|row| {
						above == 0 || *row >= table.header_rows
					})?;
					(row, row)
				}
				LinkedRows::Fixed(first, last) => (first, last),
			};
			// a cell spanning down is read from its first row
			let first = (read.columns.0..=read.columns.1)
				.map(|column| table.read_row(UVec2::new(column, first)))
				.min()?;
			Some((
				read.table,
				URect::new(read.columns.0, first, read.columns.1, last),
			))
		})
	}

	/// Whether an aggregate in it folds `column` of its own table, so a cell
	/// of that column holding it is a total.
	pub fn is_total(&self, column: u32) -> bool {
		self.aggregated
			.iter()
			.any(|(first, last)| (*first..=*last).contains(&column))
	}

	/// Its answer in `row` of the table at `own`, `shared` holding what its
	/// other rows worked out already.
	pub fn answer(
		&self,
		tables: &[FormulaTable],
		shared: &SharedAnswers,
		own: usize,
		row: u32,
	) -> FormulaResult {
		FormulaRun { tables, shared }.answer(&self.expr, &RowFrame {
			table: own,
			row,
			outer: None,
		})
	}
}

/// The answers of the aggregates that are the same in every row, kept while
/// formulas compute in order: whatever one reads is worked out before the first
/// formula asking for it.
#[derive(Default)]
pub(super) struct SharedAnswers(
	core::cell::RefCell<HashMap<*const LinkedExpr, FormulaResult>>,
);

impl LinkedExpr {
	/// Whether it is the same whichever row asks, but for the rows of the
	/// tables in `iterated`, which it goes over itself.
	fn is_shared(&self, iterated: &[usize]) -> bool {
		match self {
			Self::Value(_) | Self::Range(_) | Self::Shared(_) => true,
			Self::Cell(cell) => match cell.row {
				LinkedRow::Fixed(_) => true,
				LinkedRow::Current { .. } => iterated.contains(&cell.table),
			},
			Self::Lookup { key: inner, .. }
			| Self::Negate(inner)
			| Self::Percent(inner) => inner.is_shared(iterated),
			Self::Binary(_, left, right) => {
				left.is_shared(iterated) && right.is_shared(iterated)
			}
			Self::Call(_, args) => {
				args.iter().all(|arg| arg.is_shared(iterated))
			}
			Self::Each { table, each, .. } => {
				each.is_shared(&[iterated, &[*table]].concat())
			}
		}
	}
}

/// Finds the names of an expression.
struct FormulaLinker<'a> {
	tables: &'a [FormulaTable],
	/// The table the formula is written in.
	own: usize,
	/// The tables with a row being worked out, innermost last.
	frames: Vec<LinkFrame>,
	reads: Vec<LinkedRead>,
	aggregated: Vec<(u32, u32)>,
}

/// A table with a row being worked out.
struct LinkFrame {
	table: usize,
	/// Whether an aggregate works out every row of its body.
	is_iterated: bool,
}

impl FormulaLinker<'_> {
	/// Links `expr`, worked out `above` rows over the current one.
	fn link(&mut self, expr: &FormulaExpr, above: u32) -> LinkedExpr {
		match expr {
			FormulaExpr::Literal(value) => {
				LinkedExpr::Value(value.clone().xok())
			}
			FormulaExpr::Negate(inner) => {
				LinkedExpr::Negate(Box::new(self.link(inner, above)))
			}
			FormulaExpr::Percent(inner) => {
				LinkedExpr::Percent(Box::new(self.link(inner, above)))
			}
			FormulaExpr::Binary(operator, left, right) => LinkedExpr::Binary(
				*operator,
				Box::new(self.link(left, above)),
				Box::new(self.link(right, above)),
			),
			FormulaExpr::Above(inner) => self.link(inner, above + 1),
			FormulaExpr::Call(function, args) => {
				self.call(*function, args, above)
			}
			FormulaExpr::Reference(reference) => self
				.reference(reference, above)
				.unwrap_or_else(|error| LinkedExpr::Value(Err(error))),
		}
	}

	fn call(
		&mut self,
		function: FormulaFunction,
		args: &[FormulaExpr],
		above: u32,
	) -> LinkedExpr {
		let expr = self.link_call(function, args, above);
		match function.is_aggregate() && expr.is_shared(&[]) {
			true => LinkedExpr::Shared(Box::new(expr)),
			false => expr,
		}
	}

	fn link_call(
		&mut self,
		function: FormulaFunction,
		args: &[FormulaExpr],
		above: u32,
	) -> LinkedExpr {
		let [each] = args else {
			return LinkedExpr::Call(
				function,
				args.iter().map(|arg| self.link(arg, above)).collect(),
			);
		};
		let mut named = Vec::new();
		if function.is_aggregate() {
			self.named_tables(each, &mut named);
		}
		// slots alone are the ones written
		if named.is_empty() {
			return LinkedExpr::Call(function, vec![self.link(each, above)]);
		}
		// another table's rows where one is named, this one's names then
		// being of the row the formula is in
		named.retain(|table| *table != self.own);
		named.sort_unstable();
		named.dedup();
		let table = match named.as_slice() {
			[] => self.own,
			[table] => *table,
			_ => {
				return LinkedExpr::Value(Err(FormulaError::value(format!(
					"`{}` reads the rows of one table at a time",
					function.name()
				))));
			}
		};
		self.frames.push(LinkFrame {
			table,
			is_iterated: true,
		});
		let each = Box::new(self.link(each, 0));
		self.frames.pop();
		LinkedExpr::Each {
			function,
			table,
			each,
		}
	}

	/// The tables whose columns `expr` names in the current row, but those an
	/// aggregate inside it works out for itself.
	fn named_tables(&self, expr: &FormulaExpr, out: &mut Vec<usize>) {
		match expr {
			FormulaExpr::Literal(_) => {}
			FormulaExpr::Negate(inner)
			| FormulaExpr::Percent(inner)
			| FormulaExpr::Above(inner) => self.named_tables(inner, out),
			FormulaExpr::Binary(_, left, right) => {
				self.named_tables(left, out);
				self.named_tables(right, out);
			}
			FormulaExpr::Call(function, args) => {
				if function.is_aggregate() && args.len() == 1 {
					return;
				}
				for arg in args {
					self.named_tables(arg, out);
				}
			}
			FormulaExpr::Reference(FormulaReference { table, target }) => {
				match target {
					ReferenceTarget::Column(_) => {
						out.extend(self.table(table.as_deref()).ok())
					}
					ReferenceTarget::Lookup(_, key) => {
						self.named_tables(key, out)
					}
					ReferenceTarget::Slot(_)
					| ReferenceTarget::Range(..)
					| ReferenceTarget::Columns(..) => {}
				}
			}
		}
	}

	/// The table called `name`, the formula's own for none.
	fn table(&self, name: Option<&str>) -> Result<usize, FormulaError> {
		let Some(name) = name else {
			return self.own.xok();
		};
		let wanted = FormulaTable::normalize(name);
		let mut found = self.tables.iter().enumerate().filter(|(_, table)| {
			table
				.name
				.as_deref()
				.is_some_and(|name| FormulaTable::normalize(name) == wanted)
		});
		let reason = match (found.next(), found.next()) {
			(Some((index, _)), None) => return index.xok(),
			(Some(_), Some(_)) => {
				format!("more than one table is called `{name}`")
			}
			(None, _) => format!("no table is called `{name}`"),
		};
		Err(FormulaError::new(FormulaErrorCode::Name, reason))
	}

	fn reference(
		&mut self,
		reference: &FormulaReference,
		above: u32,
	) -> Result<LinkedExpr, FormulaError> {
		let index = self.table(reference.table.as_deref())?;
		let table = &self.tables[index];
		match &reference.target {
			ReferenceTarget::Column(name) => {
				self.read_headers(index);
				let column = table.column(name)?;
				let Some(frame) =
					self.frames.iter().rev().find(|frame| frame.table == index)
				else {
					let table = reference.table.as_deref().unwrap_or_default();
					return Err(FormulaError::value(format!(
						"`{table}!{name}` is every row of another table, so say which, `{table}!{name}[\"key\"]`, or fold them, `sum({table}!{name})`"
					)));
				};
				// an aggregate reads its body, moved up where `above` is
				let body = table.body();
				let rows = match frame.is_iterated {
					false => LinkedRows::Current { above }.xmap(Some),
					true => (body.end.checked_sub(1 + above))
						.map(|last| {
							let first = body.start.saturating_sub(above);
							(first.max(table.header_rows), last)
						})
						.filter(|(first, last)| first <= last)
						.map(|(first, last)| LinkedRows::Fixed(first, last)),
				};
				let is_aggregated = frame.is_iterated;
				if let Some(rows) = rows {
					self.read(index, (column, column), rows, is_aggregated);
				}
				LinkedExpr::Cell(LinkedCell {
					table: index,
					column,
					row: LinkedRow::Current { above },
					slot: None,
				})
			}
			ReferenceTarget::Lookup(name, key) => {
				self.read_headers(index);
				let (first, last) = (table.header_rows, table.size.y);
				if first < last {
					self.read_rows(index, 0, first, last - 1);
				}
				let column = table.column(name)?;
				// a key written out is one row, whatever changes
				if let FormulaExpr::Literal(key) = key.as_ref() {
					let row = table.row(key)?;
					self.read_rows(index, column, row, row);
					return LinkedExpr::Cell(LinkedCell {
						table: index,
						column,
						row: LinkedRow::Fixed(row),
						slot: None,
					})
					.xok();
				}
				let key = Box::new(self.link(key, above));
				if first < last {
					self.read_rows(index, column, first, last - 1);
				}
				LinkedExpr::Lookup {
					table: index,
					column,
					key,
				}
			}
			ReferenceTarget::Slot(reference) => {
				let slot = reference.slot();
				let is_inside = slot.cmplt(table.size).all();
				if !is_inside && !table.is_worksheet {
					return Err(self.outside(index, *reference));
				}
				if is_inside {
					self.read_rows(index, slot.x, slot.y, slot.y);
				}
				LinkedExpr::Cell(LinkedCell {
					table: index,
					column: slot.x,
					row: LinkedRow::Fixed(slot.y),
					slot: Some(*reference),
				})
			}
			ReferenceTarget::Range(first, last) => self.range(
				index,
				URect::from_corners(first.slot(), last.slot()),
				format!("{first}:{last}"),
			),
			ReferenceTarget::Columns(first, last) => self.range(
				index,
				URect::from_corners(
					UVec2::new(first.column, 0),
					UVec2::new(last.column, u32::MAX),
				),
				format!("{first}:{last}"),
			),
		}
		.xok()
	}

	/// Every slot of `slots` the table at `index` has, which may be none.
	fn range(
		&mut self,
		index: usize,
		slots: URect,
		spelling: String,
	) -> LinkedExpr {
		let size = self.tables[index].size;
		let slots = URect {
			min: slots.min,
			max: slots.max.min(size.saturating_sub(UVec2::ONE)),
		};
		if slots.min.cmplt(size).all() {
			self.read(
				index,
				(slots.min.x, slots.max.x),
				LinkedRows::Fixed(slots.min.y, slots.max.y),
				true,
			);
		}
		LinkedExpr::Range(LinkedRange {
			table: index,
			slots,
			spelling: spelling.into(),
		})
	}

	/// Notes that the formula reads a table's names, found or not, so one
	/// computing the name it is found by is a circle.
	fn read_headers(&mut self, index: usize) {
		let table = &self.tables[index];
		if let (Some(row), Some(last)) = (
			table.header_rows.checked_sub(1),
			table.size.x.checked_sub(1),
		) {
			let rows = LinkedRows::Fixed(row, row);
			self.read(index, (0, last), rows, false);
		}
	}

	fn read_rows(&mut self, table: usize, column: u32, first: u32, last: u32) {
		let rows = LinkedRows::Fixed(first, last);
		self.read(table, (column, column), rows, false);
	}

	/// Notes cells the formula reads, and whether an aggregate folds them.
	fn read(
		&mut self,
		table: usize,
		columns: (u32, u32),
		rows: LinkedRows,
		is_aggregated: bool,
	) {
		if is_aggregated && table == self.own {
			self.aggregated.push(columns);
		}
		self.reads.push(LinkedRead {
			table,
			columns,
			rows,
		});
	}

	/// The error of `reference` being outside the table at `index`.
	fn outside(&self, index: usize, reference: SlotReference) -> FormulaError {
		let table = &self.tables[index];
		let hint = match table.column(&reference.to_string()) {
			Ok(_) => format!(", and the column is written `[{reference}]`"),
			Err(_) => String::new(),
		};
		FormulaError::new(
			FormulaErrorCode::Reference,
			format!(
				"the slot `{reference}` is outside the table, whose last is `{}`{hint}",
				A1Reference(table.size.max(UVec2::ONE) - UVec2::ONE)
			),
		)
	}
}

/// The row of a table being worked out, and those around it.
struct RowFrame<'a> {
	table: usize,
	row: u32,
	outer: Option<&'a RowFrame<'a>>,
}

impl RowFrame<'_> {
	/// The row of `table` being worked out, the innermost.
	fn row(&self, table: usize) -> Option<u32> {
		match self.table == table {
			true => Some(self.row),
			false => self.outer?.row(table),
		}
	}
}

/// Works out linked expressions over a document's tables.
struct FormulaRun<'a> {
	tables: &'a [FormulaTable],
	shared: &'a SharedAnswers,
}

impl FormulaRun<'_> {
	fn answer(&self, expr: &LinkedExpr, frame: &RowFrame) -> FormulaResult {
		match expr {
			LinkedExpr::Value(value) => value.clone(),
			LinkedExpr::Shared(inner) => {
				let key = &raw const **inner;
				if let Some(answer) = self.shared.0.borrow().get(&key) {
					return answer.clone();
				}
				let answer = self.answer(inner, frame);
				self.shared.0.borrow_mut().insert(key, answer.clone());
				answer
			}
			LinkedExpr::Cell(cell) => match self.slot(cell, frame) {
				// a slot written is the one cell starting there, as a
				// spreadsheet's merged cells are
				Some(slot) => {
					self.tables[cell.table].value(slot, cell.slot.is_none())
				}
				None => FormulaValue::Blank.xok(),
			},
			// the parser refuses one where it would be worked out
			LinkedExpr::Range(_) => FormulaValue::Blank.xok(),
			LinkedExpr::Lookup { table, column, key } => {
				let table = &self.tables[*table];
				let row = table.row(&self.answer(key, frame)?)?;
				table.value(UVec2::new(*column, row), true)
			}
			LinkedExpr::Negate(inner) => FormulaNumber::ZERO
				.subtract(self.number(inner, frame)?)
				.map(Into::into),
			LinkedExpr::Percent(inner) => self
				.number(inner, frame)?
				.divide(100.into())
				.map(Into::into),
			LinkedExpr::Binary(operator, left, right) => {
				self.binary(*operator, left, right, frame)
			}
			LinkedExpr::Call(function, args) => {
				self.call(*function, args, frame)
			}
			LinkedExpr::Each {
				function,
				table,
				each,
			} => {
				let mut fold = FormulaFold::new(*function);
				// a cell spanning rows is each row's in a sum worked out row
				// by row, and one cell where the column itself is folded
				for row in self.tables[*table].body() {
					let frame = RowFrame {
						table: *table,
						row,
						outer: Some(frame),
					};
					let value = match each.as_ref() {
						LinkedExpr::Cell(cell) => {
							match self.slot(cell, &frame) {
								Some(slot) => self.tables[cell.table]
									.value(slot, false)?,
								None => continue,
							}
						}
						each => self.answer(each, &frame)?,
					};
					if fold.reads_numbers() {
						match &value {
							// what a condition left out
							FormulaValue::Bool(_) => continue,
							FormulaValue::Text(_)
								if value.number().is_err() =>
							{
								let place = match each.as_ref() {
									LinkedExpr::Cell(cell) => {
										self.describe(cell, &frame)
									}
									_ => format!("row {}", row as u64 + 1),
								};
								return Err(FormulaError::value(format!(
									"{place} is {}, not a number",
									value.described()
								)));
							}
							_ => {}
						}
					}
					fold.push(&value)?;
				}
				fold.finish()
			}
		}
	}

	/// The slot `cell` is read from, `None` above its table's first row.
	fn slot(&self, cell: &LinkedCell, frame: &RowFrame) -> Option<UVec2> {
		let row = match cell.row {
			LinkedRow::Fixed(row) => row,
			LinkedRow::Current { above: 0 } => frame.row(cell.table)?,
			LinkedRow::Current { above } => frame
				.row(cell.table)?
				.checked_sub(above)
				.filter(|row| *row >= self.tables[cell.table].header_rows)?,
		};
		Some(UVec2::new(cell.column, row))
	}

	fn describe(&self, cell: &LinkedCell, frame: &RowFrame) -> String {
		self.slot(cell, frame)
			.map(|slot| self.tables[cell.table].describe(slot))
			.unwrap_or_default()
	}

	/// `expr` as a number, its cell named where it is none.
	fn number(
		&self,
		expr: &LinkedExpr,
		frame: &RowFrame,
	) -> Result<FormulaNumber, FormulaError> {
		self.as_number(&self.answer(expr, frame)?, expr, frame)
	}

	/// `value`, the answer of `expr`, as a number.
	fn as_number(
		&self,
		value: &FormulaValue,
		expr: &LinkedExpr,
		frame: &RowFrame,
	) -> Result<FormulaNumber, FormulaError> {
		value.number().map_err(|error| match expr {
			LinkedExpr::Cell(cell) => FormulaError::value(format!(
				"{} is {}, not a number",
				self.describe(cell, frame),
				value.described()
			)),
			_ => error,
		})
	}

	fn binary(
		&self,
		operator: FormulaOperator,
		left: &LinkedExpr,
		right: &LinkedExpr,
		frame: &RowFrame,
	) -> FormulaResult {
		let arithmetic = match operator {
			FormulaOperator::Add => FormulaNumber::add,
			FormulaOperator::Subtract => FormulaNumber::subtract,
			FormulaOperator::Multiply => FormulaNumber::multiply,
			FormulaOperator::Divide => FormulaNumber::divide,
			FormulaOperator::Power => FormulaNumber::power,
			_ => {
				let left = self.answer(left, frame)?;
				let right = self.answer(right, frame)?;
				let answer = match operator {
					FormulaOperator::Join => format!("{left}{right}").into(),
					FormulaOperator::Equal => left.same(&right).into(),
					FormulaOperator::NotEqual => (!left.same(&right)).into(),
					FormulaOperator::Less => {
						left.compare(&right)?.is_lt().into()
					}
					FormulaOperator::LessOrEqual => {
						left.compare(&right)?.is_le().into()
					}
					FormulaOperator::Greater => {
						left.compare(&right)?.is_gt().into()
					}
					_ => left.compare(&right)?.is_ge().into(),
				};
				return Ok(answer);
			}
		};
		let left = self.number(left, frame)?;
		let right = self.number(right, frame)?;
		arithmetic(left, right).map(Into::into)
	}

	fn call(
		&self,
		function: FormulaFunction,
		args: &[LinkedExpr],
		frame: &RowFrame,
	) -> FormulaResult {
		let value = |index: usize| match args.get(index) {
			Some(arg) => self.answer(arg, frame),
			None => FormulaValue::Blank.xok(),
		};
		let number = |index: usize, default: i64| match args.get(index) {
			Some(arg) => self.number(arg, frame),
			None => FormulaNumber::Int(default).xok(),
		};
		match function {
			function if function.is_aggregate() => {
				let mut fold = FormulaFold::new(function);
				for arg in args {
					self.fold(&mut fold, arg, frame)?;
				}
				fold.finish()
			}
			FormulaFunction::If => match value(0)?.condition()? {
				true => value(1),
				// a spreadsheet's `if` answers this where it has no third
				false if args.len() < 3 => FormulaValue::Bool(false).xok(),
				false => value(2),
			},
			FormulaFunction::IfError => value(0).or_else(|_| value(1)),
			FormulaFunction::IsBlank => match value(0) {
				Ok(value) => value.is_blank(),
				Err(_) => false,
			}
			.xmap(FormulaValue::Bool)
			.xok(),
			FormulaFunction::Left => {
				let count = FormulaFunction::character_count(number(1, 1)?)?;
				FormulaFunction::characters(&value(0)?.to_string(), 0, count)
					.xok()
			}
			FormulaFunction::Right => {
				let text = value(0)?.to_string();
				let count = FormulaFunction::character_count(number(1, 1)?)?;
				let start = text.chars().count().saturating_sub(count);
				FormulaFunction::characters(&text, start, count).xok()
			}
			FormulaFunction::Mid => {
				let text = value(0)?.to_string();
				let start = number(1, 1)?;
				let count = FormulaFunction::character_count(number(2, 0)?)?;
				match FormulaFunction::character_count(start)?.checked_sub(1) {
					Some(start) => {
						FormulaFunction::characters(&text, start, count).xok()
					}
					None => Err(FormulaError::value(format!(
						"characters count from 1, and {start} is before them"
					))),
				}
			}
			FormulaFunction::Fixed => {
				let separator = match value(2)?.condition()? {
					true => "",
					false => ",",
				};
				FormulaFunction::fixed(number(0, 0)?, number(1, 2)?, separator)
			}
			FormulaFunction::Not
			| FormulaFunction::Len
			| FormulaFunction::Upper
			| FormulaFunction::Lower
			| FormulaFunction::Trim => function.answer(&[], &value(0)?),
			_ => {
				let numbers = args
					.iter()
					.map(|arg| self.number(arg, frame))
					.collect::<Result<Vec<_>, _>>()?;
				function.answer(&numbers, &FormulaValue::Blank)
			}
		}
	}

	/// Folds in one of several values an aggregate was given. Slots are read
	/// for what is there, so text and booleans among them are passed over,
	/// while a value named is one the author meant.
	fn fold(
		&self,
		fold: &mut FormulaFold,
		arg: &LinkedExpr,
		frame: &RowFrame,
	) -> Result<(), FormulaError> {
		let counts_kind = |fold: &FormulaFold, value: &FormulaValue| {
			!fold.reads_numbers() || matches!(value, FormulaValue::Number(_))
		};
		match arg {
			LinkedExpr::Range(range) => {
				let table = &self.tables[range.table];
				for row in range.slots.min.y..=range.slots.max.y {
					for column in range.slots.min.x..=range.slots.max.x {
						let value =
							table.value(UVec2::new(column, row), false)?;
						if counts_kind(fold, &value) && fold.reads(&value) {
							fold.push(&value)?;
						}
					}
				}
				Ok(())
			}
			LinkedExpr::Cell(cell) if cell.slot.is_some() => {
				let value = self.answer(arg, frame)?;
				if counts_kind(fold, &value) && fold.reads(&value) {
					fold.push(&value)?;
				}
				Ok(())
			}
			arg if fold.reads_numbers() => match self.answer(arg, frame)? {
				FormulaValue::Blank => Ok(()),
				value => fold.push(&self.as_number(&value, arg, frame)?.into()),
			},
			arg => fold.push(&self.answer(arg, frame)?),
		}
	}
}
