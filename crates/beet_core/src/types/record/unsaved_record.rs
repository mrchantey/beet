//! [`UnsavedRecord`]: a record a draft holds an edit of, not yet saved.
use crate::prelude::*;

/// Marks a record whose draft holds an edit of it not yet written to its
/// owner's layer, and each element it is shown by, which carries
/// [`CLASS`](Self::CLASS) on the web and leads with `[unsaved]` on a
/// terminal. Saving or discarding the draft removes it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(
	on_insert = Classes::mark(UnsavedRecord::classes),
	on_discard = Classes::unmark(UnsavedRecord::classes)
)]
pub struct UnsavedRecord;

impl UnsavedRecord {
	/// The classes an element it marks carries.
	fn classes(&self) -> [ClassName; 1] { [Self::CLASS] }

	/// The class every element bound to an unsaved record carries.
	pub const CLASS: ClassName = ClassName::new_static("record-unsaved");
}
