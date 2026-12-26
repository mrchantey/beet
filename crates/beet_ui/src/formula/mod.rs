//! Formulas: a table's cell computes from the cells around it, whatever the
//! table was read from.
//!
//! A `td` or `th` holding a `data-formula` is a [`Formula`], and its text the
//! answer. A markdown cell led by `=` is one, and so is a workbook's:
//!
//! ```md
//! | Item  | Price | Qty | Cost         |
//! |-------|------:|----:|-------------:|
//! | Beets |  2.50 |   4 | =Price * Qty |
//! | Total |       |     | =sum(Cost)   |
//! ```
//!
//! # Naming cells
//!
//! | Written | Reads |
//! |---|---|
//! | `Price`, `[Unit price]` | the column's cell in this row, named by the last row of the header, in any case |
//! | `sum(Price)`, `sum(Price * Qty)` | every row of the body, an aggregate given one value folding it row by row |
//! | `sum(Price, Tax)` | this row's, an aggregate given several folding those |
//! | `Price["Beets"]` | the row whose first cell is `Beets` |
//! | `above(Balance)` | the row above's, blank above the first |
//! | `B3`, `$B$3`, `B2:B4`, `B:B` | slots, as a spreadsheet names them, the header being row 1 |
//! | `Rates!Rate["EUR"]`, `[My rates]!B3` | another table of the document, by its `data-worksheet`, else its `caption`, else its `id` |
//!
//! A word shaped as a slot is one, so a column called `Q1` is `[Q1]`. The
//! operators are a spreadsheet's, `-2^2` refused since spreadsheets and
//! mathematics differ on it, and the functions are [`FormulaFunction`].
//!
//! # Totals
//!
//! An aggregate reads a table's body: the rows between its header (its
//! `thead`, else a first row of `th`s) and its footer, a `tfoot`, else the rows
//! from the first in which a formula folds its own column. So a total is never
//! counted by another, whichever formula asks. A `<col data-formula>` is the
//! formula of every body cell of its column with none of its own.
//!
//! # Values
//!
//! A cell's text is read as a person reads it, `1,200` and `50%` numbers and
//! `true` a boolean, and a cell holding one control as the control's value.
//! Numbers hold 15 significant digits, so `0.1 + 0.2 = 0.3`. Text where a name
//! is read as a number is an error saying which cell, while a range of slots
//! passes over it, as a spreadsheet does.
//!
//! An error ([`FormulaErrorCode`]) is the cell's text, its reason the cell's
//! `title`, and a cell reading it shows it and where it arose.
//!
//! # Recalculation
//!
//! [`FormulaPlugin`], installed with the `formulas` feature wherever documents
//! are parsed, computes in
//! [`RecordSync`](beet_core::prelude::RecordSync) between the records read
//! into the tree and the cells written back to them, so a formula follows a
//! record, and a cell bound to a field writes its answer to it, in one pass.
//! [`Formulas`], on the document's root, holds what every formula reads and
//! the order they compute in: an edit computes what reads the edited cell and
//! nothing else, and one that names a row, a column or a table, or changes a
//! table's shape, finds every name again. Formulas that read each other are a
//! circle, named in each of its cells.
//!
//! # Typing into a cell
//!
//! [`EditableCells`] on a table, or on anything around it, makes each unlocked
//! cell of plain text an [`EditableCell`]. The [`Focus`] in one is a
//! [`CellEdit`]: its text node holds the source as a draft, which no formula
//! reads and no answer overwrites, committed as the focus leaves.
//!
//! What formulas compute is derived, so a saved document holds the formula
//! and a rendered one its answer.
mod a1_reference;
mod cell_edit;
mod cell_values;
mod editable_cells;
mod formula_expr;
mod formula_function;
mod formula_parser;
mod formula_table;
mod formula_value;
mod formulas;
mod linked_formula;
mod workbook_formula;
pub use a1_reference::*;
pub use cell_edit::*;
pub use cell_values::*;
pub use editable_cells::*;
pub use formula_expr::*;
pub use formula_function::*;
use formula_parser::*;
pub use formula_value::*;
pub use formulas::*;
