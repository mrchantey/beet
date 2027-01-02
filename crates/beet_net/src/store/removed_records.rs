//! [`RemovedRecords`]: what this process's single writers removed a moment ago.
use crate::prelude::*;
use alloc::collections::VecDeque;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;

/// The records the [`RecordWriter`]s of this process removed, each for as long
/// as its page may offer to undo it: what lets one back in as it was stored,
/// whatever its collection's fields have become since it was written, no
/// caller's word taken for it.
///
/// Held as each record's content id alone, so nothing removed is kept, and in
/// this process alone, so an undo reaching another is checked as any create.
pub(super) struct RemovedRecords;

/// One record removed.
struct RemovedRecord {
	/// The store it was removed from, its [`identity`](TableStore::identity).
	store: usize,
	collection: Nsid,
	key: Rkey,
	/// The content id of its value.
	cid: Cid,
	removed: Instant,
}

/// The latest removed, the oldest first.
static REMOVED: Mutex<VecDeque<RemovedRecord>> = Mutex::new(VecDeque::new());

impl RemovedRecords {
	/// How long one is remembered: an undo is offered for some seconds, and a
	/// slow line answers late.
	const KEPT: Duration = Duration::from_secs(60);
	/// The most remembered, the oldest forgotten first.
	const MOST: usize = 1024;

	/// Remember that `record` of `collection` was removed from `store`.
	///
	/// ## Errors
	/// Errors where its value is no record's.
	pub fn remember(
		store: &TableStore,
		collection: &Nsid,
		record: &StoredRecord,
	) -> Result {
		let removed = RemovedRecord {
			store: store.identity(),
			collection: collection.clone(),
			key: record.key.clone(),
			cid: Self::cid(&record.value)?,
			removed: Instant::now(),
		};
		let mut held = Self::held();
		if held.len() == Self::MOST {
			held.pop_front();
		}
		held.push_back(removed);
		OK
	}

	/// Whether `value` is what was last removed at `key` of `collection` from
	/// `store`.
	pub fn is_removed(
		store: &TableStore,
		collection: &Nsid,
		key: &Rkey,
		value: &Value,
	) -> bool {
		let Ok(cid) = Self::cid(value) else {
			return false;
		};
		Self::held()
			.iter()
			.rev()
			.find(|removed| {
				removed.store == store.identity()
					&& removed.collection == *collection
					&& removed.key == *key
			})
			.is_some_and(|removed| removed.cid == cid)
	}

	/// Those not yet forgotten.
	fn held() -> impl core::ops::DerefMut<Target = VecDeque<RemovedRecord>> {
		let mut held = REMOVED
			.lock()
			.unwrap_or_else(|poisoned| poisoned.into_inner());
		held.retain(|removed| removed.removed.elapsed() < Self::KEPT);
		held
	}

	/// The content id of `value`, as its row would hold it.
	fn cid(value: &Value) -> Result<Cid> {
		AtprotoValue::try_from(value.clone())?
			.into_wire()
			.dag_cbor_cid()
	}
}
