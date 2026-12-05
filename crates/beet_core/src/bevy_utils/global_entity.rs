//! The global entity: the one entity every world carries, holding the
//! world's default of every component resolved by ancestry.
//!
//! [`CorePlugin`] spawns it and it is never spawned by hand: no tree reaches
//! it by [`ChildOf`], it is the implicit outermost scope appended to every
//! [`AncestorQuery`] lineage, ie where the runtime's default theme lives. A
//! scene declares what it applies on its own root; reaching past that to the
//! global entity takes a script or template.
//!
//! - From a world: [`World::global`] and [`World::global_mut`].
//! - From a system: [`Global`] and [`GlobalMut`] read one of its components
//!   the way [`Res`] and [`ResMut`] read a resource, [`GlobalEntity`] its id.
//!
//! The entity is an invariant: a despawn logs an error and respawns it,
//! empty, at the next flush.
use crate::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::component::Mutable;
use bevy::ecs::query::QueryData;
use bevy::ecs::system::ReadOnlySystemParam;
use bevy::ecs::system::SystemAccess;
use bevy::ecs::system::SystemMeta;
use bevy::ecs::system::SystemParam;
use bevy::ecs::system::SystemParamValidationError;
use bevy::ecs::world::unsafe_world_cell::UnsafeWorldCell;

/// The global entity's id as a [`SystemParam`], see the
/// [module docs](self). A system taking it in a world without one is an
/// error naming [`CorePlugin`], never silently skipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalEntity(Entity);

impl GlobalEntity {
	/// The global entity.
	pub fn entity(&self) -> Entity { self.0 }
}

/// The global entity's `T`, read like [`Res`], see the
/// [module docs](self). A system taking it where the global entity carries
/// no `T` is an error, never silently skipped.
#[derive(Debug)]
pub struct Global<'w, T: Component> {
	value: &'w T,
}

/// The global entity's `T`, written like [`ResMut`], see [`Global`].
#[derive(Debug)]
pub struct GlobalMut<'w, T: Component<Mutability = Mutable>> {
	value: Mut<'w, T>,
}

impl<'w, T: Component> Global<'w, T> {
	/// The component, outliving the param.
	pub fn into_inner(self) -> &'w T { self.value }
}

impl<T: Component> core::ops::Deref for Global<'_, T> {
	type Target = T;
	fn deref(&self) -> &T { self.value }
}

impl<'w, T: Component<Mutability = Mutable>> GlobalMut<'w, T> {
	/// The component, outliving the param.
	pub fn into_inner(self) -> Mut<'w, T> { self.value }
}

impl<T: Component<Mutability = Mutable>> core::ops::Deref for GlobalMut<'_, T> {
	type Target = T;
	fn deref(&self) -> &T { &self.value }
}

impl<T: Component<Mutability = Mutable>> core::ops::DerefMut
	for GlobalMut<'_, T>
{
	fn deref_mut(&mut self) -> &mut T { &mut self.value }
}

/// Marks the global entity, see the [module docs](self).
#[derive(Component)]
#[component(
	on_insert = hook_ext::exclusive_with::<IsGlobal>(
		"the global entity is spawned once, by `CorePlugin`"
	),
	on_despawn = IsGlobal::on_despawn,
)]
pub(crate) struct IsGlobal;

impl IsGlobal {
	/// The global entity, spawned where the world has none.
	pub(crate) fn init(world: &mut World) -> Entity {
		match Self::find(world) {
			Some(entity) => entity,
			None => world.spawn(Self).id(),
		}
	}

	/// The global entity, if the world has one.
	pub(crate) fn find(world: &World) -> Option<Entity> {
		world
			.try_query_filtered::<Entity, With<Self>>()?
			.iter(world)
			.next()
	}

	/// The global entity, panicking where the world has none.
	#[track_caller]
	pub(crate) fn expect(world: &World) -> Entity {
		Self::find(world).expect(Self::MISSING)
	}

	const MISSING: &str =
		"this world has no global entity: add `CorePlugin`, which spawns it";

	/// Restores the invariant. An error, not a raise through the error
	/// handler: the default handler panics, and the respawn already recovers.
	fn on_despawn(mut world: DeferredWorld, cx: HookContext) {
		error!(
			"the global entity {} was despawned: it is respawned empty, so \
			 every default it carried is lost",
			cx.entity
		);
		world.commands().queue(|world: &mut World| {
			Self::init(world);
		});
	}
}

/// A validation failure naming what is missing, an error rather than the
/// silent skip `Single` reports.
fn missing<P>(what: &str) -> SystemParamValidationError {
	SystemParamValidationError::invalid::<P>(format!(
		"the global entity {what}: `CorePlugin` spawns it"
	))
}

/// The state of a global param, opaque so the marker stays private.
#[doc(hidden)]
pub struct GlobalState<D: 'static + QueryData>(QueryState<D, With<IsGlobal>>);

/// Implements [`SystemParam`] by delegating to a `Single` over the global
/// entity, mapping its failure to [`missing`].
macro_rules! delegate_single {
	($data:ty) => {
		type State = GlobalState<$data>;

		fn init_state(world: &mut World) -> Self::State {
			GlobalState(GlobalSingle::<$data>::init_state(world))
		}

		fn init_access(
			state: &Self::State,
			system_meta: &mut SystemMeta,
			system_access: &mut SystemAccess,
			world: &mut World,
		) {
			GlobalSingle::<$data>::init_access(
				&state.0,
				system_meta,
				system_access,
				world,
			);
		}
	};
}

type GlobalSingle<'w, 's, D> = Single<'w, 's, D, With<IsGlobal>>;

// SAFETY: delegates every access to the `Single` it reads
unsafe impl SystemParam for GlobalEntity {
	delegate_single!(Entity);
	type Item<'w, 's> = GlobalEntity;

	unsafe fn get_param<'w, 's>(
		state: &'s mut Self::State,
		system_meta: &SystemMeta,
		world: UnsafeWorldCell<'w>,
		change_tick: Tick,
	) -> Result<Self::Item<'w, 's>, SystemParamValidationError> {
		// SAFETY: the caller upholds `get_param`'s contract for the wrapped param
		unsafe {
			GlobalSingle::<Entity>::get_param(
				&mut state.0,
				system_meta,
				world,
				change_tick,
			)
		}
		.map(|single| GlobalEntity(*single))
		.map_err(|_| missing::<Self>("is missing"))
	}
}

// SAFETY: only reads
unsafe impl ReadOnlySystemParam for GlobalEntity {}

// SAFETY: delegates every access to the `Single` it reads
unsafe impl<T: Component> SystemParam for Global<'_, T> {
	delegate_single!(&'static T);
	type Item<'w, 's> = Global<'w, T>;

	unsafe fn get_param<'w, 's>(
		state: &'s mut Self::State,
		system_meta: &SystemMeta,
		world: UnsafeWorldCell<'w>,
		change_tick: Tick,
	) -> Result<Self::Item<'w, 's>, SystemParamValidationError> {
		// SAFETY: the caller upholds `get_param`'s contract for the wrapped param
		unsafe {
			GlobalSingle::<&T>::get_param(
				&mut state.0,
				system_meta,
				world,
				change_tick,
			)
		}
		.map(|single| Global {
			value: single.into_inner(),
		})
		.map_err(|_| {
			missing::<Self>(&format!(
				"carries no `{}`, or is missing",
				TypeName::of::<T>().short()
			))
		})
	}
}

// SAFETY: only reads
unsafe impl<T: Component> ReadOnlySystemParam for Global<'_, T> {}

// SAFETY: delegates every access to the `Single` it writes
unsafe impl<T: Component<Mutability = Mutable>> SystemParam
	for GlobalMut<'_, T>
{
	delegate_single!(&'static mut T);
	type Item<'w, 's> = GlobalMut<'w, T>;

	unsafe fn get_param<'w, 's>(
		state: &'s mut Self::State,
		system_meta: &SystemMeta,
		world: UnsafeWorldCell<'w>,
		change_tick: Tick,
	) -> Result<Self::Item<'w, 's>, SystemParamValidationError> {
		// SAFETY: the caller upholds `get_param`'s contract for the wrapped param
		unsafe {
			GlobalSingle::<&mut T>::get_param(
				&mut state.0,
				system_meta,
				world,
				change_tick,
			)
		}
		.map(|single| GlobalMut {
			value: single.into_inner(),
		})
		.map_err(|_| {
			missing::<Self>(&format!(
				"carries no `{}`, or is missing",
				TypeName::of::<T>().short()
			))
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Debug, Default, PartialEq, Component)]
	struct Count(u32);

	#[crate::test]
	#[should_panic = "already carries one"]
	fn one_per_world() {
		let mut world = CorePlugin::world();
		world.spawn(IsGlobal);
		world.flush();
	}

	#[crate::test]
	fn a_despawn_respawns() {
		let mut world = CorePlugin::world();
		world.global_mut().insert(Count(1));
		let first = world.global().id();
		world.despawn(first);
		world.flush();
		world.global().id().xpect_not_eq(first);
		world.global().contains::<Count>().xpect_false();
	}

	#[crate::test]
	fn params_read_and_write() {
		let mut world = CorePlugin::world();
		world.global_mut().get_or_init::<Count>().0 += 1;
		world.with_state::<GlobalMut<Count>, _>(|mut count| count.0 += 1);
		world
			.with_state::<Global<Count>, _>(|count| count.0)
			.xpect_eq(2);
		world
			.with_state::<GlobalEntity, _>(|global| global.entity())
			.xpect_eq(world.global().id());
	}

	#[crate::test]
	fn a_missing_component_is_an_error() {
		CorePlugin::world()
			.try_with_state::<Global<Count>, _>(|_| ())
			.unwrap_err()
			.skipped
			.xpect_false();
	}
}
