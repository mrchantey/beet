//! A formula as a workbook's own, its names the slots they are found at.
use super::formula_table::FormulaTable;
use super::linked_formula::*;
use super::*;
use beet_core::prelude::*;

/// Writes a linked formula as a workbook's, where one says the same.
pub(super) struct WorkbookFormula<'a> {
	pub tables: &'a [FormulaTable],
	/// The sheet each table writes as, `None` for one that is no sheet.
	pub sheets: &'a [Option<SmolStr>],
	/// The table the formula is in.
	pub own: usize,
	/// The row it is in.
	pub row: u32,
}

/// What an expression is read as, deciding how one is written that a
/// workbook reads otherwise.
#[derive(Clone, Copy, Default)]
struct WriteContext {
	/// Whether it is read as a number, where a workbook refuses empty text.
	is_number: bool,
	/// The table whose whole columns its cells are, inside a `SUMPRODUCT`.
	each: Option<usize>,
}

impl WorkbookFormula<'_> {
	/// The precedence of what is never parenthesized.
	const WHOLE: u8 = u8::MAX;

	/// Whether `formula`'s own text says the same in the workbook: spelled as
	/// a workbook spells it, its tables by their sheets' names.
	pub fn is_verbatim(&self, formula: &LinkedFormula) -> bool {
		formula.is_portable && self.names_sheets(&formula.expr)
	}

	/// Whether every table `expr` names is found by that name as a sheet, and
	/// every name was found.
	fn names_sheets(&self, expr: &LinkedExpr) -> bool {
		let is_sheet = |table: usize| {
			table == self.own
				|| match (&self.tables[table].name, &self.sheets[table]) {
					(Some(name), Some(sheet)) => {
						FormulaTable::normalize(name)
							== FormulaTable::normalize(sheet)
					}
					_ => false,
				}
		};
		match expr {
			LinkedExpr::Value(value) => value.is_ok(),
			LinkedExpr::Cell(cell) => is_sheet(cell.table),
			LinkedExpr::Range(range) => is_sheet(range.table),
			LinkedExpr::Negate(inner)
			| LinkedExpr::Percent(inner)
			| LinkedExpr::Shared(inner) => self.names_sheets(inner),
			LinkedExpr::Binary(_, left, right) => {
				self.names_sheets(left) && self.names_sheets(right)
			}
			LinkedExpr::Call(_, args) => {
				args.iter().all(|arg| self.names_sheets(arg))
			}
			// a name, which no workbook spells so
			LinkedExpr::Lookup { .. } | LinkedExpr::Each { .. } => false,
		}
	}

	/// `expr` as a workbook writes it, `None` where none says the same.
	pub fn write(&self, expr: &LinkedExpr) -> Option<String> {
		self.expr(expr, default()).map(|(text, _)| text)
	}

	/// `expr` and its precedence.
	fn expr(
		&self,
		expr: &LinkedExpr,
		cx: WriteContext,
	) -> Option<(String, u8)> {
		let number = WriteContext {
			is_number: true,
			..cx
		};
		match expr {
			LinkedExpr::Shared(inner) => return self.expr(inner, cx),
			LinkedExpr::Value(value) => match value.as_ref().ok()? {
				FormulaValue::Blank => Self::blank(cx).to_string(),
				FormulaValue::Bool(true) => "TRUE".to_string(),
				FormulaValue::Bool(false) => "FALSE".to_string(),
				FormulaValue::Number(number) => number.to_string(),
				FormulaValue::Text(text) => {
					format!("\"{}\"", text.replace('"', "\"\""))
				}
			}
			.xmap(|text| (text, Self::WHOLE)),
			LinkedExpr::Cell(cell) => (self.cell(cell, cx)?, Self::WHOLE),
			LinkedExpr::Range(range) => (
				format!("{}{}", self.sheet(range.table)?, range.spelling),
				Self::WHOLE,
			),
			LinkedExpr::Lookup { table, column, key } => {
				let read = &self.tables[*table];
				let rows = read.header_rows..read.size.y;
				// the key is matched to every cell of the first column
				let (text, _) = self.expr(key, WriteContext {
					is_number: false,
					..cx
				})?;
				(
					format!(
						"INDEX({},MATCH({text},{},0))",
						self.column(*table, *column, rows.clone(), true)?,
						self.column(*table, 0, rows, true)?,
					),
					Self::WHOLE,
				)
			}
			LinkedExpr::Negate(inner) => {
				(format!("-{}", self.operand(inner, number, 7)?), 6)
			}
			LinkedExpr::Percent(inner) => {
				(format!("{}%", self.operand(inner, number, 7)?), 7)
			}
			LinkedExpr::Binary(operator, left, right) => {
				let precedence = Self::precedence(*operator);
				let cx = match operator.is_arithmetic() {
					true => number,
					false => WriteContext {
						is_number: false,
						..cx
					},
				};
				(
					format!(
						"{}{}{}",
						self.operand(left, cx, precedence)?,
						operator.as_str(),
						self.operand(right, cx, precedence + 1)?
					),
					precedence,
				)
			}
			LinkedExpr::Call(function, args) => {
				(self.call(*function, args, cx)?, Self::WHOLE)
			}
			LinkedExpr::Each {
				function,
				table,
				each,
			} => (self.each(*function, *table, each, cx)?, Self::WHOLE),
		}
		.xmap(Some)
	}

	/// How tightly a workbook binds `operator`.
	fn precedence(operator: FormulaOperator) -> u8 {
		match operator {
			FormulaOperator::Power => 5,
			FormulaOperator::Multiply | FormulaOperator::Divide => 4,
			FormulaOperator::Add | FormulaOperator::Subtract => 3,
			FormulaOperator::Join => 2,
			_ => 1,
		}
	}

	/// `expr` where an operator binding as tightly as `least` reads it.
	fn operand(
		&self,
		expr: &LinkedExpr,
		cx: WriteContext,
		least: u8,
	) -> Option<String> {
		let (text, precedence) = self.expr(expr, cx)?;
		match precedence < least {
			true => format!("({text})"),
			false => text,
		}
		.xmap(Some)
	}

	/// A cell that is not there, ie above the first row.
	fn blank(cx: WriteContext) -> &'static str {
		if cx.is_number { "0" } else { "\"\"" }
	}

	/// The sheet of `table` as a reference is led by it, nothing for the
	/// formula's own.
	fn sheet(&self, table: usize) -> Option<String> {
		if table == self.own {
			return Some(String::new());
		}
		let sheet = self.sheets[table].as_ref()?;
		Some(format!("'{}'!", sheet.replace('\'', "''")))
	}

	fn cell(&self, cell: &LinkedCell, cx: WriteContext) -> Option<String> {
		let table = &self.tables[cell.table];
		let sheet = self.sheet(cell.table)?;
		if let Some(slot) = cell.slot {
			return Some(format!("{sheet}{slot}"));
		}
		let row = match cell.row {
			LinkedRow::Fixed(row) => row,
			LinkedRow::Current { above } if cx.each == Some(cell.table) => {
				// a column moved up is a row out of step with the others
				return match above {
					0 => {
						self.column(cell.table, cell.column, table.body(), true)
					}
					_ => None,
				};
			}
			LinkedRow::Current { .. } if cell.table != self.own => return None,
			LinkedRow::Current { above } => match self
				.row
				.checked_sub(above)
				.filter(|row| above == 0 || *row >= table.header_rows)
			{
				Some(row) => row,
				None => return Some(Self::blank(cx).into()),
			},
		};
		// a merged range holds its value in its first cell alone
		let slot = UVec2::new(cell.column, row);
		let start = table
			.cell_at(slot)
			.map(|index| table.cells[index].place.start)
			.filter(|start| start.x == slot.x)
			.unwrap_or(slot);
		Some(format!("{sheet}{}", A1Reference(start)))
	}

	/// The slots of `column` over `rows`, `None` for no rows, and where
	/// `is_each` for a cell spanning several, which holds its value in the
	/// first alone.
	fn column(
		&self,
		table: usize,
		column: u32,
		rows: core::ops::Range<u32>,
		is_each: bool,
	) -> Option<String> {
		let read = &self.tables[table];
		let last =
			rows.end.checked_sub(1).filter(|last| *last >= rows.start)?;
		let spans = |row: u32| {
			read.cell_at(UVec2::new(column, row))
				.is_some_and(|index| read.cells[index].place.span.y > 1)
		};
		if is_each && rows.clone().any(spans) {
			return None;
		}
		Some(format!(
			"{}{}:{}",
			self.sheet(table)?,
			A1Reference(UVec2::new(column, rows.start)),
			A1Reference(UVec2::new(column, last))
		))
	}

	fn call(
		&self,
		function: FormulaFunction,
		args: &[LinkedExpr],
		cx: WriteContext,
	) -> Option<String> {
		// a function of one row's values is not one of a column of them
		if cx.each.is_some() {
			return None;
		}
		let is_nothing = |arg: &LinkedExpr| match arg {
			LinkedExpr::Cell(LinkedCell {
				table,
				row: LinkedRow::Current { above },
				..
			}) if *above > 0 => self
				.row
				.checked_sub(*above)
				.is_none_or(|row| row < self.tables[*table].header_rows),
			_ => false,
		};
		let args = args
			.iter()
			.enumerate()
			// an aggregate passes over a cell that is not there
			.filter(|(_, arg)| !(function.is_aggregate() && is_nothing(arg)))
			.map(|(index, arg)| {
				let is_number = match function {
					FormulaFunction::If => index > 0 && cx.is_number,
					FormulaFunction::IfError => cx.is_number,
					function => function.reads_number(index),
				};
				self.expr(arg, WriteContext {
					is_number,
					..default()
				})
				.map(|(text, _)| text)
			})
			.collect::<Option<Vec<_>>>()?;
		if args.is_empty() {
			return None;
		}
		Some(format!("{}({})", Self::name(function), args.join(",")))
	}

	/// The name a workbook calls `function` by.
	fn name(function: FormulaFunction) -> String {
		let name = function.name().to_uppercase();
		match FormulaParser::is_newer_function(function) {
			true => format!("{}{name}", FormulaParser::NEWER),
			false => name,
		}
	}

	/// An aggregate over the rows of `table`: of a column its slots, and a
	/// sum of arithmetic over several a `SUMPRODUCT`.
	fn each(
		&self,
		function: FormulaFunction,
		table: usize,
		each: &LinkedExpr,
		cx: WriteContext,
	) -> Option<String> {
		if let LinkedExpr::Cell(LinkedCell {
			table: read,
			column,
			row: LinkedRow::Current { above },
			..
		}) = each && *read == table
		{
			let body = self.tables[table].body();
			let first = body
				.start
				.saturating_sub(*above)
				.max(self.tables[table].header_rows);
			let rows = first..body.end.saturating_sub(*above);
			let slots = self.column(table, *column, rows, false)?;
			return Some(format!("{}({slots})", Self::name(function)));
		}
		if function != FormulaFunction::Sum
			|| cx.each.is_some()
			|| !Self::is_arithmetic(each)
		{
			return None;
		}
		let (text, _) = self.expr(each, WriteContext {
			is_number: true,
			each: Some(table),
		})?;
		Some(format!("SUMPRODUCT({text})"))
	}

	/// Whether `expr` is arithmetic alone, which a workbook works out for
	/// whole columns as it does for one row.
	fn is_arithmetic(expr: &LinkedExpr) -> bool {
		match expr {
			LinkedExpr::Value(Ok(FormulaValue::Number(_)))
			| LinkedExpr::Cell(_)
			| LinkedExpr::Each { .. } => true,
			LinkedExpr::Negate(inner)
			| LinkedExpr::Percent(inner)
			| LinkedExpr::Shared(inner) => Self::is_arithmetic(inner),
			LinkedExpr::Binary(operator, left, right) => {
				operator.is_arithmetic()
					&& Self::is_arithmetic(left)
					&& Self::is_arithmetic(right)
			}
			_ => false,
		}
	}
}
