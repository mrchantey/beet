//! A formula as parsed: a [`FormulaExpr`] of what it says, naming cells and
//! reading none.
use super::formula_table::FormulaTable;
use super::*;
use beet_core::prelude::*;

/// A parsed formula, one expression over the names and slots of a table.
#[derive(Debug, Clone, PartialEq)]
pub enum FormulaExpr {
	/// A number, text or boolean as written.
	Literal(FormulaValue),
	/// The cells it names.
	Reference(FormulaReference),
	/// `-Price`.
	Negate(Box<Self>),
	/// `10%`.
	Percent(Box<Self>),
	/// `Price * Qty`.
	Binary(FormulaOperator, Box<Self>, Box<Self>),
	/// `round(Price, 2)`.
	Call(FormulaFunction, Vec<Self>),
	/// `above(Balance)`, worked out in the row above.
	Above(Box<Self>),
}

impl FormulaExpr {
	/// Parses `source`, a formula of a workbook whose sheets are `sheets`,
	/// `None` where it holds anything that is not computed here as it is
	/// there.
	pub fn from_workbook(source: &str, sheets: &[SmolStr]) -> Option<Self> {
		let is_sheet = |name: &&str| {
			let name = FormulaTable::normalize(name);
			sheets
				.iter()
				.any(|sheet| FormulaTable::normalize(sheet) == name)
		};
		FormulaParser::parse(source)
			.ok()
			.filter(|(expr, is_portable)| {
				*is_portable && expr.tables().iter().all(is_sheet)
			})
			.map(|(expr, _)| expr)
	}

	/// Every table it names other than its own, in order.
	pub fn tables(&self) -> Vec<&str> {
		match self {
			Self::Literal(_) => Vec::new(),
			Self::Negate(inner) | Self::Percent(inner) | Self::Above(inner) => {
				inner.tables()
			}
			Self::Binary(_, left, right) => {
				[left.tables(), right.tables()].concat()
			}
			Self::Call(_, args) => {
				args.iter().flat_map(|arg| arg.tables()).collect()
			}
			Self::Reference(FormulaReference { table, target }) => table
				.as_deref()
				.into_iter()
				.chain(match target {
					ReferenceTarget::Lookup(_, key) => key.tables(),
					_ => Vec::new(),
				})
				.collect(),
		}
	}

	/// Parses `source`, with or without the `=` that leads it, saying where
	/// it is no formula and what was expected there.
	///
	/// ```
	/// # use beet_ui::prelude::*;
	/// FormulaExpr::parse("=round(Price * Qty, 2)").unwrap();
	/// FormulaExpr::parse("=Price *").unwrap_err();
	/// ```
	pub fn parse(source: &str) -> Result<Self, FormulaError> {
		FormulaParser::parse(source).map(|(expr, _)| expr)
	}
}

/// The cells an expression names, in the table it is written in or another.
#[derive(Debug, Clone, PartialEq)]
pub struct FormulaReference {
	/// The table named before the `!`.
	pub table: Option<SmolStr>,
	/// What it names there.
	pub target: ReferenceTarget,
}

/// What a [`FormulaReference`] names in its table.
#[derive(Debug, Clone, PartialEq)]
pub enum ReferenceTarget {
	/// `Price` or `[Unit price]`, this row's cell of a column.
	Column(SmolStr),
	/// `Cost["Tax"]`, a column's cell in the row whose first cell is the key.
	Lookup(SmolStr, Box<FormulaExpr>),
	/// `B3`, one slot.
	Slot(SlotReference),
	/// `B2:B4`, every slot between two corners.
	Range(SlotReference, SlotReference),
	/// `B:C`, every slot of the columns between two.
	Columns(ColumnReference, ColumnReference),
}

/// A slot as a spreadsheet writes it, ie `B3` or `$B$3`, whose `$` says only
/// what a copy keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotReference {
	/// The column.
	pub column: ColumnReference,
	/// The row, counted from 0.
	pub row: u32,
	/// Whether the row is written after a `$`.
	pub is_row_fixed: bool,
}

impl SlotReference {
	/// The slot in its table's grid.
	pub fn slot(&self) -> UVec2 { UVec2::new(self.column.column, self.row) }

	/// Reads a word shaped as a slot, its letters in any case.
	pub(super) fn parse(word: &str) -> Option<Self> {
		let upper = word.to_ascii_uppercase();
		let letters = upper.trim_start_matches('$');
		let split = letters.find(|char: char| !char.is_ascii_uppercase())?;
		let (letters, row) = letters.split_at(split);
		let digits = row.strip_prefix('$').unwrap_or(row);
		let slot = A1Reference::parse(&format!("{letters}{digits}")).ok()?.0;
		let is_column_fixed = upper.starts_with('$');
		let reference = Self {
			column: ColumnReference {
				column: slot.x,
				is_fixed: is_column_fixed,
			},
			row: slot.y,
			is_row_fixed: digits.len() != row.len(),
		};
		(reference.to_string() == upper).then_some(reference)
	}
}

impl core::fmt::Display for SlotReference {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let fixed = if self.is_row_fixed { "$" } else { "" };
		write!(f, "{}{fixed}{}", self.column, self.row as u64 + 1)
	}
}

/// A column by its letters, ie `B` or `$B`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnReference {
	/// The column, counted from 0.
	pub column: u32,
	/// Whether it is written after a `$`.
	pub is_fixed: bool,
}

impl ColumnReference {
	/// Reads a word shaped as a column's letters, in any case.
	pub(super) fn parse(word: &str) -> Option<Self> {
		let letters = word.strip_prefix('$').unwrap_or(word);
		let slot =
			A1Reference::parse(&format!("{}1", letters.to_ascii_uppercase()))
				.ok()?
				.0;
		Self {
			column: slot.x,
			is_fixed: letters.len() != word.len(),
		}
		.xmap(Some)
	}
}

impl core::fmt::Display for ColumnReference {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let fixed = if self.is_fixed { "$" } else { "" };
		write!(f, "{fixed}{}", A1Reference::column_letters(self.column))
	}
}

/// An operator between two values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormulaOperator {
	/// `+`
	Add,
	/// `-`
	Subtract,
	/// `*`
	Multiply,
	/// `/`
	Divide,
	/// `^`
	Power,
	/// `&`, two values joined as text.
	Join,
	/// `=`, or `==`.
	Equal,
	/// `<>`, or `!=`.
	NotEqual,
	/// `<`
	Less,
	/// `<=`
	LessOrEqual,
	/// `>`
	Greater,
	/// `>=`
	GreaterOrEqual,
}

impl FormulaOperator {
	/// Whether it answers a number for two numbers.
	pub fn is_arithmetic(self) -> bool {
		matches!(
			self,
			Self::Add
				| Self::Subtract
				| Self::Multiply
				| Self::Divide
				| Self::Power
		)
	}

	/// The operator as a spreadsheet writes it.
	pub fn as_str(self) -> &'static str {
		match self {
			Self::Add => "+",
			Self::Subtract => "-",
			Self::Multiply => "*",
			Self::Divide => "/",
			Self::Power => "^",
			Self::Join => "&",
			Self::Equal => "=",
			Self::NotEqual => "<>",
			Self::Less => "<",
			Self::LessOrEqual => "<=",
			Self::Greater => ">",
			Self::GreaterOrEqual => ">=",
		}
	}
}
