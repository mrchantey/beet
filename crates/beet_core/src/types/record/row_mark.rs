//! [`RowMark`]: where a listed row's record lives, [`OpenRow`], the row
//! its list has open, [`CommittableRow`], a file its author may commit, and
//! [`ContentRows`], a list nothing is picked from.
use crate::prelude::*;

/// Where a listed row's record lives (design item 348), marking the row's
/// element, which carries its [`class`](Self::class) on the web and leads
/// with its [word](Self::as_str), ie `[changed]`, on a terminal, so a rule
/// reaches what sits in it by `within`.
/// What a row offers follows from it: an `upstream` one opens and saves as,
/// a `changed` one also reverts, and a record the user `created` also saves,
/// renames and deletes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Component)]
#[component(
	on_insert = Classes::mark(RowMark::classes),
	on_discard = Classes::unmark(RowMark::classes)
)]
pub enum RowMark {
	/// A file of its package, or a record its collection's seed gives, the
	/// user has changed nothing of.
	Upstream,
	/// One of either the user has changed.
	Changed,
	/// A record the user created, in their layer.
	Created,
}

impl RowMark {
	/// Its word, ie `changed`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Upstream => "upstream",
			Self::Changed => "changed",
			Self::Created => "created",
		}
	}

	/// The class a row it marks carries, ie `record-changed`.
	pub fn class(&self) -> ClassName {
		ClassName::new_static(match self {
			Self::Upstream => "record-upstream",
			Self::Changed => "record-changed",
			Self::Created => "record-created",
		})
	}

	fn classes(&self) -> [ClassName; 1] { [self.class()] }
}

/// Marks the row its list has open, its element carrying the class.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(
	on_insert = Classes::mark(OpenRow::classes),
	on_discard = Classes::unmark(OpenRow::classes)
)]
pub struct OpenRow;

impl OpenRow {
	/// The class the open row carries.
	pub const CLASS: ClassName = ClassName::new_static("record-open");

	fn classes(&self) -> [ClassName; 1] { [Self::CLASS] }
}

/// Marks a listed row its author may commit into the package, its list's
/// package run from their source here or by the launch serving the page: a
/// file into itself, and any row as a new file under its list's name
/// ([`CommitRecord`]). Its element carries the class, so a page offers the
/// commit there alone.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(
	on_insert = Classes::mark(CommittableRow::classes),
	on_discard = Classes::unmark(CommittableRow::classes)
)]
pub struct CommittableRow;

impl CommittableRow {
	/// The class a committable row carries.
	pub const CLASS: ClassName = ClassName::new_static("record-committable");

	fn classes(&self) -> [ClassName; 1] { [Self::CLASS] }
}

/// On a list whose rows are what its page is made of, ie a workspace's panes,
/// rather than records its user picks among: one it creates is not
/// [opened](OpenRow), and one it deletes is not announced for an undo.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct ContentRows;
