//! [`GlobalScope`]: the entity every [`AncestorQuery`] lineage ends at.
use crate::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::component::Mutable;
use bevy::ecs::system::ReadOnlySystemParam;
use bevy::ecs::system::SystemAccess;
use bevy::ecs::system::SystemMeta;
use bevy::ecs::system::SystemParam;
use bevy::ecs::system::SystemParamValidationError;
use bevy::ecs::world::unsafe_world_cell::UnsafeWorldCell;

/// Marks the entity holding the world's default of every component resolved
/// by ancestry ([`AncestorQuery`]), the one read where nothing in the asking
/// entity's lineage declares its own, ie the runtime's default theme.
///
/// No tree reaches it by [`ChildOf`]: it is the implicit outermost scope,
/// appended to every lineage. Exactly one per world: spawned by whichever
/// plugin first installs a default ([`GlobalScope::entity`]) or system param
/// first reads it ([`GlobalScopeEntity`]), never by hand, a second refused by
/// its insert hook at the next flush. Read it from a `&World` with
/// `world.single::<T, With<GlobalScope>>()`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = hook_ext::exclusive_with::<GlobalScope>(
	"read or extend the existing one through `GlobalScope::entity`"
))]
pub struct GlobalScope;

impl GlobalScope {
	/// The global scope's entity, spawned where the world has none yet.
	pub fn entity(world: &mut World) -> Entity {
		match world.find::<With<Self>>() {
			Some(entity) => entity,
			None => world.spawn(Self).id(),
		}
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

/// The [`GlobalScope`]'s entity as a [`SystemParam`], spawned as the param
/// initializes where the world has none, so a system reading it is never
/// skipped for want of one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalScopeEntity(Entity);

impl GlobalScopeEntity {
	/// The global scope's entity.
	pub fn entity(&self) -> Entity { self.0 }
}

type GlobalSingle = Single<'static, 'static, Entity, With<GlobalScope>>;

// SAFETY: delegates every access to the `Single` it reads
unsafe impl SystemParam for GlobalScopeEntity {
	type State = <GlobalSingle as SystemParam>::State;
	type Item<'w, 's> = GlobalScopeEntity;

	fn init_state(world: &mut World) -> Self::State {
		GlobalScope::entity(world);
		GlobalSingle::init_state(world)
	}

	fn init_access(
		state: &Self::State,
		system_meta: &mut SystemMeta,
		system_access: &mut SystemAccess,
		world: &mut World,
	) {
		GlobalSingle::init_access(state, system_meta, system_access, world);
	}

	unsafe fn get_param<'w, 's>(
		state: &'s mut Self::State,
		system_meta: &SystemMeta,
		world: UnsafeWorldCell<'w>,
		change_tick: Tick,
	) -> Result<Self::Item<'w, 's>, SystemParamValidationError> {
		// SAFETY: the caller upholds `get_param`'s contract for the wrapped param
		unsafe {
			GlobalSingle::get_param(state, system_meta, world, change_tick)
		}
		.map(|single| GlobalScopeEntity(*single))
	}
}

// SAFETY: `Single<Entity, ..>` only reads
unsafe impl ReadOnlySystemParam for GlobalScopeEntity {}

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

	#[crate::test]
	fn a_read_spawns_the_global() {
		let mut world = World::new();
		let global =
			world.with_state::<GlobalScopeEntity, _>(|global| global.entity());
		world.find::<With<GlobalScope>>().xpect_eq(Some(global));
	}
}
