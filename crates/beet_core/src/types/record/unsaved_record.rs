//! [`UnsavedRecord`]: a record showing an edit that is not saved.
use crate::prelude::*;

/// Marks a record showing an edit its owner's layer does not hold, and each
/// element it is shown by, which carries [`CLASS`](Self::CLASS) on the web and
/// leads with `[unsaved]` on a terminal: a draft holds the edit, until it is
/// saved or discarded, or the layer refused it, until a later write lands.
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
