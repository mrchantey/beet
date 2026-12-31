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
	ancestors_inclusive(world, entity).any(|entity| entity == ancestor)
}

/// Whether a `T` is on `entity` or anything above it.
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Component)]
/// struct Kept;
///
/// let mut world = World::new();
/// let parent = world.spawn(Kept).id();
/// let child = world.spawn(ChildOf(parent)).id();
/// hierarchy_ext::is_beneath::<Kept>(&world, child).xpect_true();
/// ```
pub fn is_beneath<T: Component>(world: &World, entity: Entity) -> bool {
	ancestors_inclusive(world, entity)
		.any(|entity| world.get::<T>(entity).is_some())
}

/// `entity`, then each entity above it.
fn ancestors_inclusive(
	world: &World,
	entity: Entity,
) -> impl Iterator<Item = Entity> {
	core::iter::successors(Some(entity), |entity| {
		world.get::<ChildOf>(*entity).map(ChildOf::parent)
	})
}
