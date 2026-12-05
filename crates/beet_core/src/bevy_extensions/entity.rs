//! Extension methods for Bevy's [`EntityWorldMut`].

use bevy::ecs::component::Mutable;
use bevy::ecs::query::QueryEntityError;
use bevy::ecs::system::SystemParamValidationError;

use crate::prelude::*;

/// Extension trait adding utility methods to [`EntityRef`].
#[extend::ext(name=EntityRefExt)]
pub impl<'a> EntityRef<'a> {
	/// Gets a reference to the component of type `T`, or returns an error if it doesn't exist.
	fn get_or_else<T: Component>(&self) -> Result<&T> {
		self.get::<T>().ok_or_else(|| {
			bevyhow!("Component not found: {}", TypeName::of::<T>())
		})
	}
}
/// Extension trait adding utility methods to [`EntityWorldMut`].
#[extend::ext(name=EntityWorldMutExt)]
pub impl<'a> EntityWorldMut<'a> {
	/// This entity's `T`, its default inserted where absent, ie how a plugin
	/// extends the global entity's rule set.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// #[derive(Default, Component)]
	/// struct Count(u32);
	/// let mut world = CorePlugin::world();
	/// world.global_mut().get_or_init::<Count>().0 += 1;
	/// world.global_mut().get_or_init::<Count>().0.xpect_eq(1);
	/// ```
	///
	/// Consumes the entity like [`EntityWorldMut::into_mut`], so the
	/// component outlives a temporary `world.global_mut()`.
	fn get_or_init<T: Default + Component<Mutability = Mutable>>(
		mut self,
	) -> Mut<'a, T> {
		if !self.contains::<T>() {
			self.insert(T::default());
		}
		self.into_mut::<T>()
			.expect("inserted when absent, and a component is never refused")
	}

	/// Gets all children as a [`Vec<EntityRef>`].
	fn children(self) -> Vec<EntityRef<'a>> { self.related::<Children>() }

	/// Gets all related entities as a [`Vec<EntityRef>`].
	fn related<R: RelationshipTarget>(self) -> Vec<EntityRef<'a>> {
		let related = self
			.get::<R>()
			.map(|related| related.iter().collect::<Vec<_>>())
			.unwrap_or_default();
		let world = self.into_world_mut();
		related
			.into_iter()
			.map(|child| world.entity(child))
			.collect()
	}

	/// All descendants reachable through [`Children`], breadth-first,
	/// excluding this entity.
	fn iter_descendants(&mut self) -> Vec<Entity> {
		self.with_state::<Query<&Children>, _>(|entity, query| {
			query.iter_descendants(entity).collect()
		})
	}

	/// This entity followed by all its descendants, breadth-first.
	fn iter_descendants_inclusive(&mut self) -> Vec<Entity> {
		self.with_state::<Query<&Children>, _>(|entity, query| {
			query.iter_descendants_inclusive(entity).collect()
		})
	}

	/// All descendants reachable through [`Children`], depth-first pre-order,
	/// excluding this entity.
	fn iter_descendants_dfs(&mut self) -> Vec<Entity> {
		self.with_state::<Query<&Children>, _>(|entity, query| {
			query.iter_descendants_depth_first(entity).collect()
		})
	}

	/// This entity followed by all its descendants, depth-first pre-order.
	fn iter_descendants_dfs_inclusive(&mut self) -> Vec<Entity> {
		self.with_state::<Query<&Children>, _>(|entity, query| {
			query
				.iter_descendants_inclusive_depth_first(entity)
				.collect()
		})
	}

	/// Runs a function with access to the entity id and a system parameter state.
	///
	/// # Panics
	///
	/// Panics if the system parameter fails validation, ie a required resource
	/// is missing. Use [`Self::try_with_state`] to propagate the error instead.
	fn with_state<T: 'static + SystemParam, O>(
		&mut self,
		func: impl FnOnce(Entity, T::Item<'_, '_>) -> O,
	) -> O {
		self.try_with_state::<T, O>(func).unwrap()
	}

	/// Like [`Self::with_state`], but propagates a [`SystemParamValidationError`]
	/// instead of panicking.
	fn try_with_state<T: 'static + SystemParam, O>(
		&mut self,
		func: impl FnOnce(Entity, T::Item<'_, '_>) -> O,
	) -> Result<O, SystemParamValidationError> {
		let id = self.id();
		self.world_scope(|world| {
			let mut state = world.state::<T>();
			let item = state.get_mut(world)?;
			let result = func(id, item);
			state.apply(world);
			Ok(result)
		})
	}

	/// Gets a reference to the component of type `T`, or returns an error if it doesn't exist.
	fn get_or_else<T: Component>(&mut self) -> Result<&T> {
		self.get::<T>().ok_or_else(|| {
			bevyhow!("Component not found: {}", TypeName::of::<T>())
		})
	}
	/// Gets a mutable reference to the component of type `T`, or returns an error if it doesn't exist.
	fn get_or_else_mut<T: Component<Mutability = Mutable>>(
		&mut self,
	) -> Result<Mut<'_, T>> {
		self.get_mut::<T>().ok_or_else(|| {
			bevyhow!("Component not found: {}", TypeName::of::<T>())
		})
	}

	/// Runs a function with this entity's data from a query.
	///
	/// # Panics
	///
	/// Panics if the query fails validation. Use [`Self::try_with_query`] to
	/// propagate the error instead.
	fn with_query<T: 'static + QueryData, O>(
		&mut self,
		func: impl FnOnce(T::Item<'_, '_>) -> O,
	) -> Result<O, QueryEntityError> {
		let id = self.id();
		self.world_scope(|world| {
			let mut state = world.state::<Query<T>>();
			let mut query = state.get_mut(world).unwrap();
			let result = query.get_mut(id).map(func);
			state.apply(world);
			result
		})
	}

	/// Like [`Self::with_query`], but propagates errors as a [`BevyError`]
	/// instead of panicking: a [`SystemParamValidationError`] if the query
	/// fails validation, or a [`QueryEntityError`] if this entity is missing
	/// from the query.
	fn try_with_query<T: 'static + QueryData, O>(
		&mut self,
		func: impl FnOnce(T::Item<'_, '_>) -> O,
	) -> Result<O> {
		let id = self.id();
		self.world_scope(|world| {
			let mut state = world.state::<Query<T>>();
			let mut query = state.get_mut(world)?;
			let result = query.get_mut(id).map(func)?;
			state.apply(world);
			Ok(result)
		})
	}

	/// Gets a reference to the component of type `T`, or returns an error if it doesn't exist.
	fn try_get<T: Component>(&self) -> Result<&T> {
		self.get::<T>().ok_or_else(|| {
			bevyhow!("Component not found: {}", TypeName::of::<T>())
		})
	}

	/// Gets a mutable reference to the child entity at the specified index, if it exists.
	fn child(self, index: usize) -> Option<EntityWorldMut<'a>> {
		let children = self.get::<Children>()?;
		let child_entity = *children.get(index)?;
		let world = self.into_world_mut();
		world.entity_mut(child_entity).xsome()
	}

	/// Logs the names of all components on this entity.
	fn log_component_names(&mut self) -> &mut Self {
		let id = self.id();
		self.world_scope(|world| {
			world.log_component_names(id);
		});
		self
	}

	/// Sets the value of a component if it is different from the existing value, or inserts it if not present.
	fn set_if_ne_or_insert<T: Component<Mutability = Mutable> + PartialEq>(
		&mut self,
		value: T,
	) {
		match self.get_mut::<T>() {
			Some(mut existing) => {
				existing.set_if_neq(value);
			}
			None => {
				self.insert(value);
			}
		}
	}

	/// Gets a mutable reference to a component, inserting the default value if not present.
	fn get_mut_or_default<T: Component<Mutability = Mutable> + Default>(
		&mut self,
	) -> Mut<'_, T> {
		if !self.contains::<T>() {
			self.insert(T::default());
		}
		self.get_mut::<T>()
			.expect("Component was just inserted or already existed")
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn iter_descendants() {
		// tree: root -> [a -> [c, d], b]
		let mut world = World::new();
		let a = world.spawn_empty().id();
		let b = world.spawn_empty().id();
		let c = world.spawn_empty().id();
		let d = world.spawn_empty().id();
		world.entity_mut(a).add_children(&[c, d]);
		let root = world.spawn_empty().add_children(&[a, b]).id();

		world
			.entity_mut(root)
			.iter_descendants()
			.xpect_eq(vec![a, b, c, d]);
		world
			.entity_mut(root)
			.iter_descendants_inclusive()
			.xpect_eq(vec![root, a, b, c, d]);
		world
			.entity_mut(root)
			.iter_descendants_dfs()
			.xpect_eq(vec![a, c, d, b]);
		world
			.entity_mut(root)
			.iter_descendants_dfs_inclusive()
			.xpect_eq(vec![root, a, c, d, b]);
		// a leaf yields only itself (inclusive) or nothing (exclusive)
		world.entity_mut(c).iter_descendants().xpect_eq(vec![]);
		world
			.entity_mut(c)
			.iter_descendants_inclusive()
			.xpect_eq(vec![c]);
	}
}
