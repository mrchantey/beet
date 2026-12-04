//! [`GlobalScope`]: the entity every [`AncestorQuery`] lineage ends at.
use crate::prelude::*;
use bevy::ecs::component::Mutable;

/// Marks the entity holding the world's default of every component resolved
/// by ancestry ([`AncestorQuery`]), the one read where nothing in the asking
/// entity's lineage declares its own, ie the runtime's default theme.
///
/// No tree reaches it by [`ChildOf`]: it is the implicit outermost scope,
/// appended to every lineage. One per world, enforced by its insert hook at
/// the next flush. Spawned by whichever plugin first installs a default
/// ([`GlobalScope::entity`]), never by hand.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = hook_ext::exclusive_with::<GlobalScope>(
	"read or extend the existing one through `GlobalScope::entity`"
))]
pub struct GlobalScope;

impl GlobalScope {
	/// The global scope's entity, spawned where the world has none yet.
	pub fn entity(world: &mut World) -> Entity {
		match Self::find(world) {
			Some(entity) => entity,
			None => world.spawn(Self).id(),
		}
	}

	/// The global scope's entity, if the world has one.
	pub fn find(world: &World) -> Option<Entity> {
		world
			.try_query_filtered::<Entity, With<Self>>()?
			.iter(world)
			.next()
	}

	/// The global scope's `T`, if it carries one.
	pub fn get<T: Component>(world: &World) -> Option<&T> {
		world.get::<T>(Self::find(world)?)
	}

	/// Insert `bundle` on the global scope, spawning it where absent, ie the
	/// runtime's default theme. Returns its entity.
	pub fn insert(world: &mut World, bundle: impl Bundle) -> Entity {
		let global = Self::entity(world);
		world.entity_mut(global).insert(bundle);
		global
	}

	/// The global scope's `T`, its default inserted where absent: how a
	/// plugin extends a default, ie registers its style rules.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// #[derive(Default, Component)]
	/// struct Count(u32);
	/// let mut world = World::new();
	/// GlobalScope::get_or_init::<Count>(&mut world).0 += 1;
	/// GlobalScope::get_or_init::<Count>(&mut world).0.xpect_eq(1);
	/// ```
	pub fn get_or_init<T: Default + Component<Mutability = Mutable>>(
		world: &mut World,
	) -> Mut<'_, T> {
		let entity = Self::entity(world);
		let mut entity = world.entity_mut(entity);
		if !entity.contains::<T>() {
			entity.insert(T::default());
		}
		entity
			.into_mut::<T>()
			.expect("inserted when absent, and a component is never refused")
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	#[should_panic = "already carries one"]
	fn one_per_world() {
		let mut world = World::new();
		world.spawn(GlobalScope);
		world.spawn(GlobalScope);
		world.flush();
	}
}
