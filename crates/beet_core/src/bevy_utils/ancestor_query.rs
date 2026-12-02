use crate::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::ecs::query::QueryFilter;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

/// Utilities for working with ancestors
#[derive(SystemParam)]
pub struct AncestorQuery<
	'w,
	's,
	D: 'static + QueryData = (),
	F: 'static + QueryFilter = (),
> {
	commands: Commands<'w, 's>,
	query: Query<'w, 's, D, F>,
	ancestors: Query<'w, 's, &'static ChildOf>,
}

impl<'w, 's, D: 'static + QueryData, F: 'static + QueryFilter>
	AncestorQuery<'w, 's, D, F>
{
	/// Get the root ancestor of the given entity.
	pub fn root_ancestor(&self, entity: Entity) -> Entity {
		self.ancestors.root_ancestor(entity)
	}

	/// Get the r query data for the matching entity highest up the
	/// hierarchy, which may not be the actual root ancestors.
	pub fn find_root_ancestor(
		&self,
		entity: Entity,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, '_>> {
		let items = self.get_ancestors(entity);
		items.into_iter().next().ok_or_else(|| {
			bevyhow!("No ancestor found matching query for entity {:?}", entity)
		})
	}

	/// Gets all matching ancestors inclusive of the given entity,
	/// in order from root to entity.
	pub fn get_ancestors(
		&self,
		entity: Entity,
	) -> Vec<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, '_>> {
		let mut items: Vec<_> = self
			.ancestors
			.iter_ancestors_inclusive(entity)
			.filter_map(|entity| self.query.get(entity).ok())
			.collect();
		items.reverse();
		items
	}

	/// Get the first ancestor of the given entity that matches the query,
	/// inclusive of the given entity.
	pub fn get(
		&self,
		entity: Entity,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, '_>> {
		for entity in self.ancestors.iter_ancestors_inclusive(entity) {
			if let Ok(entity_data) = self.query.get(entity) {
				return Ok(entity_data);
			}
		}
		bevybail!("No ancestor found matching query for entity {:?}", entity);
	}

	/// Whether `entity` or an ancestor matches the query, ie
	/// `AncestorQuery<(), With<Inert>>` asking if a subtree is inert.
	pub fn contains(&self, entity: Entity) -> bool {
		self.ancestors
			.iter_ancestors_inclusive(entity)
			.any(|ancestor| self.query.contains(ancestor))
	}

	/// Get the [`Entity`] of the first ancestor (inclusive) matching the query,
	/// the entity counterpart of [`get`](Self::get) for when the matched entity
	/// itself is wanted rather than its query data (eg threading the matched
	/// entity into a later read).
	pub fn get_entity(&self, entity: Entity) -> Result<Entity> {
		self.ancestors
			.iter_ancestors_inclusive(entity)
			.find(|ancestor| self.query.contains(*ancestor))
			.ok_or_else(|| {
				bevyhow!("No ancestor found matching query for entity {entity}")
			})
	}
	/// Get the first ancestor of the given entity that matches the query,
	/// inclusive of the given entity.
	pub fn get_mut<'a>(
		&'a mut self,
		entity: Entity,
	) -> Result<<D as QueryData>::Item<'a, 's>>
	where
		'w: 'a,
	{
		// First find the matching entity without borrowing mutably
		let matching_entity = self
			.ancestors
			.iter_ancestors_inclusive(entity)
			.find(|&ancestor| self.query.contains(ancestor));

		if let Some(matched) = matching_entity {
			// Now get mutable access to the found entity
			return self.query.get_mut(matched)?.xok();
		}
		bevybail!("No ancestor found matching query for entity {:?}", entity);
	}

	/// Get the first ancestor of the given entity that matches the query,
	/// exclusive of the given entity.
	pub fn get_exclusive(
		&self,
		entity: Entity,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, '_>> {
		for entity in self.ancestors.iter_ancestors(entity) {
			if let Ok(entity_data) = self.query.get(entity) {
				return Ok(entity_data);
			}
		}
		bevybail!("No ancestor found matching query for entity {:?}", entity);
	}

	/// Get the first ancestor of the given entity that matches the query,
	/// exclusive of the given entity.
	pub fn get_mut_exclusive<'a>(
		&'a mut self,
		entity: Entity,
	) -> Result<<D as QueryData>::Item<'a, 's>>
	where
		'w: 'a,
	{
		// First find the matching entity without borrowing mutably
		let matching_entity = self
			.ancestors
			.iter_ancestors(entity)
			.find(|&ancestor| self.query.contains(ancestor));

		if let Some(matched) = matching_entity {
			// Now get mutable access to the found entity
			return self.query.get_mut(matched)?.xok();
		}
		bevybail!("No ancestor found matching query for entity {:?}", entity);
	}

	/// insert into the root ancestor
	pub fn insert(
		&mut self,
		entity: Entity,
		component: impl Bundle,
	) -> Result<()>
	where
		'w: 's,
	{
		let root = self.ancestors.root_ancestor(entity);
		self.commands.entity(root).insert(component);
		Ok(())
	}
}
