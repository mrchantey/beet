//! [`WorldBatch`]: a span of world edits whose derived state settles once, at
//! its end.
use crate::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::atomic::AtomicUsize;
use bevy::platform::sync::atomic::Ordering;

/// A span of world edits over which derived state settles once, at its end,
/// rather than once per edit.
///
/// An index derived from many entities, ie a url space's `RouteTree`, reacts
/// to each one joining it. A build spawns them one at a time, and bevy applies
/// each command's own commands before the next, so a reaction queued as a
/// command still runs once per entity. Inside a batch such a reaction is
/// recorded instead, and settles on [`WorldBatchEnd`], triggered as the
/// outermost batch closes, before control returns to whoever opened it.
///
/// Batches nest, only the outermost triggering the event. A batch unwound by a
/// panic closes without triggering it, so whatever it deferred settles with
/// the next reaction outside a batch.
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Default, Resource)]
/// struct Ends(usize);
///
/// let mut world = World::new();
/// world.init_resource::<Ends>();
/// world.add_observer(|_: On<WorldBatchEnd>, mut ends: ResMut<Ends>| {
/// 	ends.0 += 1;
/// });
/// WorldBatch::scoped(&mut world, |world| {
/// 	WorldBatch::is_open(world).xpect_true();
/// 	WorldBatch::scoped(world, |_| {});
/// });
/// WorldBatch::is_open(&world).xpect_false();
/// world.resource::<Ends>().0.xpect_eq(1);
/// ```
#[derive(Debug, Default, Clone, Resource)]
pub struct WorldBatch {
	/// The open batches, shared with each one's [`OpenBatch`] so an unwind
	/// still closes it.
	depth: Arc<AtomicUsize>,
}

/// Triggered as the outermost [`WorldBatch`] closes, for whatever the batch
/// deferred to settle.
#[derive(Debug, Default, Clone, Copy, Event)]
pub struct WorldBatchEnd;

impl WorldBatch {
	/// Run `func` inside a batch, triggering [`WorldBatchEnd`] as it returns
	/// unless an outer batch is still open.
	pub fn scoped<O>(
		world: &mut World,
		func: impl FnOnce(&mut World) -> O,
	) -> O {
		let open = OpenBatch::new(
			world.get_resource_or_init::<WorldBatch>().depth.clone(),
		);
		let out = func(world);
		if open.close() {
			world.trigger(WorldBatchEnd);
			// what the observers queued settles before the opener resumes
			world.flush();
		}
		out
	}

	/// Whether a batch is open, so a reaction defers to [`WorldBatchEnd`].
	pub fn is_open(world: &World) -> bool {
		world
			.get_resource::<WorldBatch>()
			.is_some_and(|batch| batch.depth.load(Ordering::Acquire) > 0)
	}
}

/// One open [`WorldBatch`], closed when dropped, an unwind included.
struct OpenBatch(Arc<AtomicUsize>);

impl OpenBatch {
	fn new(depth: Arc<AtomicUsize>) -> Self {
		depth.fetch_add(1, Ordering::AcqRel);
		Self(depth)
	}

	/// Close this batch, answering whether it was the outermost.
	fn close(self) -> bool {
		let depth = self.0.clone();
		drop(self);
		depth.load(Ordering::Acquire) == 0
	}
}

impl Drop for OpenBatch {
	fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}
