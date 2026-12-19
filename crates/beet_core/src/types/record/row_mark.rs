//! [`RowMark`]: where a listed row's record lives, and [`OpenedRow`], the
//! row its list has open.
use crate::prelude::*;

/// Where a listed row's record lives (design item 348), marking the row and
/// each element of it, which carries its [`class`](Self::class) on the web
/// and leads with its [word](Self::as_str), ie `[changed]`, on a terminal.
/// What a row offers follows from it: a `published` file opens and saves as,
/// a `changed` one also reverts, and a record the user `created` also saves,
/// renames and deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Component)]
#[component(
	on_insert = Classes::mark(RowMark::classes),
	on_discard = Classes::unmark(RowMark::classes)
)]
pub enum RowMark {
	/// A file only upstream holds, its package's own.
	Published,
	/// A file the user's patch lies over.
	Changed,
	/// A record the user created, in their layer.
	Created,
}

impl RowMark {
	/// Its word, ie `changed`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Published => "published",
			Self::Changed => "changed",
			Self::Created => "created",
		}
	}

	/// The class a row it marks carries, ie `record-changed`.
	pub fn class(&self) -> ClassName {
		ClassName::new_static(match self {
			Self::Published => "record-published",
			Self::Changed => "record-changed",
			Self::Created => "record-created",
		})
	}

	fn classes(&self) -> [ClassName; 1] { [self.class()] }
}

/// Marks the row its list has open, and each element of it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(
	on_insert = Classes::mark(OpenedRow::classes),
	on_discard = Classes::unmark(OpenedRow::classes)
)]
pub struct OpenedRow;

impl OpenedRow {
	/// The class the open row carries.
	pub const CLASS: ClassName = ClassName::new_static("record-open");

	fn classes(&self) -> [ClassName; 1] { [Self::CLASS] }
}
