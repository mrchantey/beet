//! The entity an action acts on, an inherited relation.
//!
//! Actions often operate on one entity other than themselves, ie the
//! character holding a [`Transform`] a movement action moves. That entity is
//! one structural fact about an action, independent of which components a
//! caller asks for: the target of the nearest [`ActionOf`] at or above it,
//! along the walk [`AncestorQuery`] defines, else its tree's root.
use beet_core::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::ecs::query::QueryEntityError;
use bevy::ecs::query::QueryFilter;
use bevy::ecs::query::ROQueryItem;

/// The entity every action at or beneath this one acts on: the source half
/// of the [`Actions`] relationship.
///
/// An inherited relation ([`AncestorQuery`]'s module docs): an action acts
/// on the target of the nearest `ActionOf` at or above it, through any
/// [`ScopeOf`], else on its tree's root, never the global entity
/// ([`ActionOfQuery`]).
///
/// On its own entity it makes that entity what every action beneath acts on,
/// wherever the subtree is mounted: mount a control-flow node above a
/// character and the node becomes the tree's root, so without it every action
/// below would act on an entity holding none of the components it reads. A
/// nested one is nearer, so it wins.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// # let mut world = World::new();
/// let character = world.spawn(Transform::default()).id();
/// let action = world.spawn(ActionOf(character)).id();
/// ```
///
/// In BSX, the entity a subtree acts on names itself by its `bx:ref`:
///
/// ```bsx
/// <Fallback>
///     <Name("Malenia") bx:ref="malenia" {(Health(100.0), ActionOf($entity:malenia), Repeat)}>..</Name>
///     <EndWith/>
/// </Fallback>
/// ```
///
/// Acting on an entity is all it means: call resolution is self-only, so an
/// action related to an entity never becomes a dispatch candidate for it.
#[derive(Deref, Reflect, Component)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = Actions, allow_self_referential)]
pub struct ActionOf(pub Entity);

/// Every action acting on this entity, the target half of the [`ActionOf`]
/// relationship. Linked by spawn: an action has no life apart from the entity
/// it acts on.
#[derive(Deref, Reflect, Component)]
#[reflect(Component)]
#[relationship_target(relationship = ActionOf, linked_spawn)]
pub struct Actions(Vec<Entity>);

/// Resolves the entity an action acts on, see [`ActionOf`].
///
/// Accepts optional `QueryData` and `QueryFilter` generics for querying
/// components on the resolved entity. Every accessor resolves through
/// [`entity`](ActionOfQuery::entity), so the entity never depends on the
/// components asked for.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// fn example_system(targets: ActionOfQuery<&Transform>) {
/// 	for action in [Entity::PLACEHOLDER] {
/// 		if let Ok(transform) = targets.get(action) {
/// 			let _ = transform;
/// 		}
/// 	}
/// }
/// ```
#[derive(SystemParam)]
pub struct ActionOfQuery<'w, 's, D = (), F = ()>
where
	D: 'static + QueryData,
	F: 'static + QueryFilter,
{
	relations: AncestorQuery<'w, 's, &'static ActionOf>,
	traverse: ElementTraverseQuery<'w, 's>,
	children: Query<'w, 's, &'static Children>,
	query: Query<'w, 's, D, F>,
}

impl ActionOfQuery<'_, '_, (), ()> {
	/// The entity `action` acts on, resolved asynchronously.
	pub async fn entity_async(world: &AsyncWorld, action: Entity) -> Entity {
		world
			.run_system_cached_with(
				|In(action): In<Entity>, query: ActionOfQuery| {
					query.entity(action)
				},
				action,
			)
			.await
			.unwrap()
	}
}

impl<'w, 's, D, F> ActionOfQuery<'w, 's, D, F>
where
	D: 'static + QueryData,
	F: 'static + QueryFilter,
{
	/// The entity `action` acts on: the nearest [`ActionOf`]'s target, else
	/// its tree's root.
	pub fn entity(&self, action: Entity) -> Entity {
		self.relations
			.related(action)
			.unwrap_or_else(|| self.traverse.root(action))
	}

	/// Whether the entity `action` acts on matches the query.
	pub fn contains(&self, action: Entity) -> bool {
		self.query.contains(self.entity(action))
	}

	/// The query item for the entity `action` acts on.
	pub fn get(
		&self,
		action: Entity,
	) -> Result<ROQueryItem<'_, 's, D>, QueryEntityError> {
		self.query.get(self.entity(action))
	}

	/// The mutable query item for the entity `action` acts on.
	pub fn get_mut(
		&mut self,
		action: Entity,
	) -> Result<D::Item<'_, 's>, QueryEntityError> {
		let entity = self.entity(action);
		self.query.get_mut(entity)
	}

	/// The query item for the entity `action` acts on, or its first matching
	/// descendant, breadth first.
	pub fn get_descendent(
		&self,
		action: Entity,
	) -> Result<ROQueryItem<'_, 's, D>> {
		self.children
			.iter_descendants_inclusive(self.entity(action))
			.find_map(|entity| self.query.get(entity).ok())
			.ok_or_else(|| {
				bevyhow!(
					"nothing at or beneath the entity {action} acts on matches the query"
				)
			})
	}

	/// The mutable query item for the entity `action` acts on, or its first
	/// matching descendant, breadth first.
	pub fn get_descendent_mut(
		&mut self,
		action: Entity,
	) -> Result<D::Item<'_, 's>> {
		let entity = self
			.children
			.iter_descendants_inclusive(self.entity(action))
			.find(|entity| self.query.contains(*entity))
			.ok_or_else(|| {
				bevyhow!(
					"nothing at or beneath the entity {action} acts on matches the query"
				)
			})?;
		self.query.get_mut(entity)?.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The entity `action` acts on.
	fn acts_on(world: &mut World, action: Entity) -> Entity {
		world.with_state::<ActionOfQuery, _>(|query| query.entity(action))
	}

	/// The first child of `entity`.
	fn first_child(world: &World, entity: Entity) -> Entity {
		world.entity(entity).get::<Children>().unwrap()[0]
	}

	#[beet_core::test]
	fn a_lone_action_acts_on_itself() {
		let mut world = CorePlugin::world();
		let action = world.spawn_empty().id();
		acts_on(&mut world, action).xpect_eq(action);
	}

	#[beet_core::test]
	fn acts_on_its_tree_root() {
		let mut world = CorePlugin::world();
		let root = world.spawn(children![()]).id();
		let child = first_child(&world, root);
		acts_on(&mut world, child).xpect_eq(root);
	}

	#[beet_core::test]
	fn acts_on_its_action_of() {
		let mut world = CorePlugin::world();
		let target = world.spawn_empty().id();
		let action = world.spawn(ActionOf(target)).id();
		acts_on(&mut world, action).xpect_eq(target);
	}

	#[beet_core::test]
	fn inherits_an_ancestor_action_of() {
		let mut world = CorePlugin::world();
		let target = world.spawn_empty().id();
		let root = world.spawn((ActionOf(target), children![()])).id();
		let child = first_child(&world, root);
		acts_on(&mut world, child).xpect_eq(target);
		acts_on(&mut world, root).xpect_eq(target);
	}

	/// A subtree acting on its own root keeps working when something is
	/// mounted above it, the shape a `<Fallback>` around a character makes.
	#[beet_core::test]
	fn acts_on_its_own_entity_wherever_mounted() {
		#[derive(Component, PartialEq, Debug)]
		struct Health(u32);

		let mut world = CorePlugin::world();
		let wrapper = world.spawn(children![(Health(100), children![()])]).id();
		let character = first_child(&world, wrapper);
		world.entity_mut(character).insert(ActionOf(character));
		let action = first_child(&world, character);

		acts_on(&mut world, action).xpect_eq(character);
		acts_on(&mut world, character).xpect_eq(character);
		world.with_state::<ActionOfQuery<&Health>, _>(|query| {
			query.get(action).unwrap().xpect_eq(Health(100));
		});
	}

	/// The nearest relation wins, a nested root over an outer one.
	#[beet_core::test]
	fn a_nested_root_is_nearer() {
		let mut world = CorePlugin::world();
		let outer = world.spawn(children![children![()]]).id();
		world.entity_mut(outer).insert(ActionOf(outer));
		let inner = first_child(&world, outer);
		world.entity_mut(inner).insert(ActionOf(inner));
		let action = first_child(&world, inner);
		acts_on(&mut world, action).xpect_eq(inner);
	}

	/// The relation is inherited through a scope, as anything resolved by
	/// ancestry is, while the tree's root stays the fallback.
	#[beet_core::test]
	fn inherits_through_a_scope() {
		let mut world = CorePlugin::world();
		let target = world.spawn_empty().id();
		let place = world.spawn(ActionOf(target)).id();
		let page = world.spawn((ScopeOf(place), children![()])).id();
		let action = first_child(&world, page);
		acts_on(&mut world, action).xpect_eq(target);

		let unrelated = world.spawn_empty().id();
		let page = world.spawn((ScopeOf(unrelated), children![()])).id();
		let action = first_child(&world, page);
		acts_on(&mut world, action).xpect_eq(page);
	}

	/// Removing the entity an action acts on removes the action with it.
	#[beet_core::test]
	fn despawns_with_its_target() {
		let mut world = CorePlugin::world();
		let character = world.spawn_empty().id();
		world.entity_mut(character).insert(ActionOf(character));
		let action = world.spawn(ActionOf(character)).id();
		world.entity_mut(character).despawn();
		world.get_entity(action).is_err().xpect_true();
	}
}
