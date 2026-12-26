//! [`Loading`]: the mark on an entity whose content is still arriving, the
//! one signal a surface and a settle wait on.
use crate::prelude::*;
use core::any::TypeId;

/// Marks an entity whose content is still arriving: a scene blob, a
/// document blob, a document whose fields another package's record holds, a
/// record its url or a script is still answering, from its spawn until its read lands.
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
/// to be and the next change retries the read. A second reader of the same
/// entity holds the mark past the first's clear ([`LoadingHold`]). A blob reader's read only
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
		entity.with(|mut entity| Self::clear_on(&mut entity)).await
	}

	/// [`clear`](Self::clear) on an entity in hand: the mark removed, or left
	/// [`Pending`](Loading::Pending) where a [`LoadingHold`] holds it.
	pub fn clear_on(entity: &mut EntityWorldMut) {
		match entity.get_mut::<LoadingHold>() {
			Some(mut hold) => {
				hold.marked = true;
				entity.insert(Loading::Pending);
			}
			None => {
				entity.remove::<Loading>();
			}
		}
	}

	/// Hold `entity` [`Loading`] for `Holder` until its
	/// [`release`](Self::release), past its own reader's clear, once however
	/// often `Holder` asks.
	pub fn hold<Holder: 'static>(entity: &mut EntityWorldMut) {
		let holder = TypeId::of::<Holder>();
		if let Some(mut hold) = entity.get_mut::<LoadingHold>() {
			hold.holders.insert(holder);
			return;
		}
		let marked = !entity.contains::<Loading>();
		if marked {
			entity.insert(Loading::Pending);
		}
		entity.insert(LoadingHold {
			marked,
			holders: HashSet::from_iter([holder]),
		});
	}

	/// End the [`hold`](Self::hold) of `Holder` on `entity`, the mark removed
	/// where no other holds it and no reader of its own is left in flight or
	/// waiting.
	pub fn release<Holder: 'static>(entity: &mut EntityWorldMut) {
		let Some(mut hold) = entity.get_mut::<LoadingHold>() else {
			return;
		};
		hold.holders.remove(&TypeId::of::<Holder>());
		if !hold.holders.is_empty() {
			return;
		}
		let Some(hold) = entity.take::<LoadingHold>() else {
			return;
		};
		if hold.marked && entity.get::<Loading>() == Some(&Loading::Pending) {
			entity.remove::<Loading>();
		}
	}
}

/// Holds an entity [`Loading`] for the other readers of it, ie a record
/// reading its layers over the document a seed reader just landed, so the
/// first reader's clear leaves it [`Pending`](Loading::Pending) until the
/// last hold's [`release`](Loading::release).
#[derive(Debug, Clone, Component)]
pub struct LoadingHold {
	/// Whether the mark is the hold's own to remove: it set it, or the
	/// entity's own reader cleared it while held.
	marked: bool,
	/// The type of each reader holding it.
	holders: HashSet<TypeId>,
}

#[cfg(test)]
mod test {
	use super::*;

	struct First;
	struct Second;

	/// Each holder's release leaves the mark to the others.
	#[crate::test]
	fn a_hold_outlasts_anothers_release() {
		let mut world = World::new();
		let mut held = world.spawn_empty();
		Loading::hold::<First>(&mut held);
		Loading::hold::<Second>(&mut held);
		Loading::release::<First>(&mut held);
		held.contains::<Loading>().xpect_true();
		Loading::release::<Second>(&mut held);
		held.contains::<Loading>().xpect_false();
	}

	/// A hold keeps the mark past its reader's clear, its release removing
	/// it, and leaves a reader still waiting alone.
	#[crate::test]
	fn a_hold_outlasts_its_readers_clear() {
		let mut world = World::new();
		let mut read = world.spawn(Loading::InFlight);
		Loading::hold::<First>(&mut read);
		Loading::clear_on(&mut read);
		read.get::<Loading>().xpect_eq(Some(&Loading::Pending));
		Loading::release::<First>(&mut read);
		read.contains::<Loading>().xpect_false();

		let mut held = world.spawn_empty();
		Loading::hold::<First>(&mut held);
		Loading::hold::<First>(&mut held);
		held.get::<Loading>().xpect_eq(Some(&Loading::Pending));
		Loading::release::<First>(&mut held);
		held.contains::<Loading>().xpect_false();

		let mut waiting = world.spawn(Loading::Pending);
		Loading::hold::<First>(&mut waiting);
		Loading::release::<First>(&mut waiting);
		waiting.get::<Loading>().xpect_eq(Some(&Loading::Pending));
	}
}
