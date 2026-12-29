//! Free functions over the [`ChildOf`] hierarchy of a [`World`].
use crate::prelude::*;

/// Whether `entity` is `ancestor` or beneath it.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut world = World::new();
/// let parent = world.spawn_empty().id();
/// let child = world.spawn(ChildOf(parent)).id();
/// hierarchy_ext::is_within(&world, child, parent).xpect_true();
/// hierarchy_ext::is_within(&world, parent, child).xpect_false();
/// ```
pub fn is_within(world: &World, entity: Entity, ancestor: Entity) -> bool {
	core::iter::successors(Some(entity), |entity| {
		world.get::<ChildOf>(*entity).map(ChildOf::parent)
	})
	.any(|entity| entity == ancestor)
}
