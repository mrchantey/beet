//! [`Loading`]: the mark on an entity whose content is still arriving, the
//! one signal a surface and a settle wait on.
use crate::prelude::*;

/// Marks an entity whose content is still arriving: a scene blob, a
/// document blob, a document naming a located schema, a record its url or
/// a script is still answering, from its spawn until its read lands.
///
/// One mark for every reader, so "has this tree settled" is one walk
/// ([`TemplatePending::arriving_at`]): a surface waits on it before its first
/// paint, and every settle ([`TemplatePending::settle`]) before it returns,
/// so a render or a bake never reads a record still arriving. A reader
/// carries it from spawn (`#[require(Loading)]`), so a tree is unsettled the
/// frame its readers appear rather than the frame their reads begin. It
/// doubles as the readers' in-flight guard: a store churning while a read
/// runs issues no second one.
///
/// Cleared when the read lands or fails and is reported
/// ([`Loading::clear`]), since the world is then as settled as it is going
/// to be and the next change retries the read. A blob reader's read only
/// runs once its blob has resolved, so it stays
/// [`Pending`](Loading::Pending) until a store arrives above it, which a
/// bounded settle ([`TemplatePending::settle_before`]) reports by name.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub enum Loading {
	/// Content is expected and no read is running: the reader was just
	/// spawned, or no ancestor store has arrived to read from.
	#[default]
	Pending,
	/// A read is in flight.
	InFlight,
}

impl Loading {
	/// Whether a reader may issue a read: nothing is already in flight.
	pub fn may_read(loading: Option<&Loading>) -> bool {
		!matches!(loading, Some(Loading::InFlight))
	}

	/// Clear the mark on `entity`: its read landed, or failed and was reported
	/// by the caller, retried on the next change.
	#[cfg(feature = "bevy_async")]
	pub async fn clear(entity: &AsyncEntity) -> Result {
		entity
			.with(|mut entity| {
				entity.remove::<Loading>();
			})
			.await
	}
}
