//! [`RecordRead`]: what whoever writes a record last read of it.
use beet_core::prelude::*;

/// What whoever writes a record last read of it, so a write changes only what
/// they did ([`Records::change_from`](crate::prelude::Records::change_from)).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RecordRead {
	/// What it read as, `None` where nothing did.
	pub value: Option<Value>,
	/// Whether a layer held it, false of one shown by its defaults alone.
	pub is_held: bool,
}

impl RecordRead {
	/// One no layer held, shown as its defaults, `value`.
	pub fn unheld(value: Value) -> Self {
		Self {
			value: Some(value),
			is_held: false,
		}
	}
}

/// One a layer held where there is a value.
impl From<Option<Value>> for RecordRead {
	fn from(value: Option<Value>) -> Self {
		Self {
			is_held: value.is_some(),
			value,
		}
	}
}

impl From<Option<&Value>> for RecordRead {
	fn from(value: Option<&Value>) -> Self { value.cloned().into() }
}

/// A change of a package's record that was held when it was read and was
/// removed since, which would bring it back for everybody.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` was removed since it was read, so no change of it is made")]
pub struct RemovedMeanwhile(pub RecordId);
