//! The ancestor traversal: what applies to an entity is declared on it or the
//! nearest of its ancestors, else on the global entity ([`World::global`]).
//!
//! One world hosts many trees that each want their own store, secrets,
//! provider address or theme, so such a component is declared on the root of
//! the subtree it covers and read through [`AncestorQuery`]. The walk is
//! defined once:
//!
//! - **parent**: an entity's place in its tree, its [`ChildOf`] parent, else
//!   the element owning it as an attribute ([`AttributeOf`]), see
//!   [`ElementTraverseQuery::element_parent`]. A walk asking which tree or
//!   document an entity is in follows this alone ([`ElementTraverseQuery`]).
//! - **next**: where an entity's lookups continue, the anchor its [`ScopeOf`]
//!   names, else its parent. A tree built apart from the place it belongs to,
//!   ie a page built per request for a route, is a scope of that place; a
//!   scope of the global entity isolates a tree mounted under another, ie a
//!   package hosted under a route of the host's.
//! - **lineage**: an entity, then each `next`, stopping at the first entity
//!   revisited, then the global entity where the walk did not reach it. The
//!   surface a tree was built for, which the nearest [`UserSurfaceRef`] names,
//!   comes just before the global entity: what everyone on a runtime reads
//!   there, each person of a shared one has on their own surface.
//!
//! A lookup reads the first entity of the lineage matching, a layered read
//! ([`AncestorQuery::get_entities`]) every one, nearest first.
//!
//! ```mermaid
//! flowchart TD
//! 	widget --> page[page root, ScopeOf]
//! 	page -. scope of .-> route
//! 	route --> router
//! 	router -. walk ends .-> surface[surface, the page's UserSurfaceRef]
//! 	surface -.-> global[global entity]
//! ```
//!
//! ## Inherited relations
//!
//! An inherited relation is a relation on the root of a subtree that every
//! entity beneath inherits: its target is read off the nearest entity of the
//! lineage holding it ([`AncestorQuery::related`]), and each such relation
//! names its own fallback where none does, ie an action's `ActionOf` falling
//! back to its tree's root. [`ScopeOf`] is no inherited relation, it bends the
//! walk itself.
use crate::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::ecs::query::QueryFilter;
use bevy::ecs::relationship::Relationship;
use bevy::ecs::system::SystemParam;

/// Resolves `D` by ancestry from the entity that asks: the nearest of its
/// lineage matching, see the [module docs](self).
///
/// The scoped counterpart of a resource: `AncestorQuery<&Theme>` reads the
/// theme a subtree declares on its root, and the global entity's for a tree
/// declaring none.
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Debug, PartialEq, Component)]
/// struct Ink(&'static str);
/// let mut world = CorePlugin::world();
/// world.global_mut().insert(Ink("black"));
/// let plain = world.spawn_empty().id();
/// let red = world.spawn((Ink("red"), children![()])).id();
/// let child = world.entity(red).get::<Children>().unwrap()[0];
/// world.with_state::<AncestorQuery<&Ink>, _>(|query| {
/// 	query.get(plain).unwrap().xpect_eq(Ink("black"));
/// 	query.get(child).unwrap().xpect_eq(Ink("red"));
/// });
/// ```
#[derive(SystemParam)]
pub struct AncestorQuery<
	'w,
	's,
	D: 'static + QueryData = (),
	F: 'static + QueryFilter = (),
> {
	query: Query<'w, 's, D, F>,
	parents: Query<'w, 's, &'static ChildOf>,
	attributes: Query<'w, 's, &'static AttributeOf>,
	scopes: Query<'w, 's, &'static ScopeOf>,
	surfaces: Query<'w, 's, &'static UserSurfaceRef>,
	global: GlobalEntity,
}

impl<'w, 's, D: 'static + QueryData, F: 'static + QueryFilter>
	AncestorQuery<'w, 's, D, F>
{
	/// The entity a lookup visits after `entity`, see
	/// [`AncestorQuery::step`].
	pub fn next(&self, entity: Entity) -> Option<Entity> {
		AncestorQuery::step(
			self.scopes.get(entity).ok(),
			self.parents.get(entity).ok(),
			self.attributes.get(entity).ok(),
		)
	}

	/// `entity` then each entity a lookup visits after it, stopping at the
	/// first revisited, the global entity never appended.
	pub fn ancestors_inclusive(
		&self,
		entity: Entity,
	) -> impl '_ + Iterator<Item = Entity> {
		let mut visited = HashSet::<Entity>::default();
		visited.insert(entity);
		core::iter::successors(Some(entity), move |current| {
			self.next(*current).filter(|next| visited.insert(*next))
		})
	}

	/// The last entity [`ancestors_inclusive`](Self::ancestors_inclusive)
	/// reaches, `entity` itself where it has no ancestor.
	pub fn root_ancestor(&self, entity: Entity) -> Entity {
		self.ancestors_inclusive(entity).last().unwrap_or(entity)
	}

	/// `entity`'s lineage, see the [module docs](self).
	pub fn lineage(&self, entity: Entity) -> Vec<Entity> {
		AncestorQuery::end_lineage(
			self.ancestors_inclusive(entity).collect(),
			|entity| {
				self.surfaces.get(entity).ok().map(UserSurfaceRef::surface)
			},
			self.global_entity(),
		)
	}

	/// Whether `entity`'s lineage matches the query, ie
	/// `AncestorQuery<(), With<Inert>>` asking if a subtree is inert.
	pub fn contains(&self, entity: Entity) -> bool {
		self.lineage(entity)
			.into_iter()
			.any(|scope| self.query.contains(scope))
	}

	/// The global entity ([`World::global`]).
	pub fn global_entity(&self) -> Entity { self.global.entity() }

	/// The underlying query, ie to read an entity
	/// [`get_entities`](Self::get_entities) named.
	pub fn query(&self) -> &Query<'w, 's, D, F> { &self.query }

	/// The entity `entity` resolves `D` from: the nearest of its lineage
	/// matching.
	pub fn get_entity(&self, entity: Entity) -> Result<Entity> {
		self.lineage(entity)
			.into_iter()
			.find(|scope| self.query.contains(*scope))
			.ok_or_else(|| {
				bevyhow!(
					"neither entity {entity}, its ancestors nor the global entity carry `{}`",
					TypeName::of::<D>().short()
				)
			})
	}

	/// Every entity of `entity`'s lineage matching, nearest first: where
	/// declarations layer, ie a subtree's style rules over the global
	/// scope's, the stack.
	pub fn get_entities(&self, entity: Entity) -> Vec<Entity> {
		self.lineage(entity)
			.into_iter()
			.filter(|scope| self.query.contains(*scope))
			.collect()
	}

	/// The `D` `entity` resolves, see [`get_entity`](Self::get_entity).
	pub fn get(
		&self,
		entity: Entity,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, 's>> {
		self.query.get(self.get_entity(entity)?)?.xok()
	}

	/// The `D` `entity` resolves, mutably, see
	/// [`get_entity`](Self::get_entity).
	pub fn get_mut(&mut self, entity: Entity) -> Result<D::Item<'_, 's>> {
		let scope = self.get_entity(entity)?;
		self.query.get_mut(scope)?.xok()
	}

	/// Every `D` of `entity`'s lineage, nearest first, see
	/// [`get_entities`](Self::get_entities).
	pub fn get_all(
		&self,
		entity: Entity,
	) -> Vec<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, 's>> {
		self.lineage(entity)
			.into_iter()
			.filter_map(|scope| self.query.get(scope).ok())
			.collect()
	}

	/// The global entity's `D`.
	pub fn global(
		&self,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, 's>> {
		self.query.get(self.global_entity())?.xok()
	}
}

impl<'w, 's, R: Relationship, F: 'static + QueryFilter>
	AncestorQuery<'w, 's, &'static R, F>
{
	/// The target of the inherited relation `R` at `entity`: that of the
	/// nearest entity of its lineage holding one, see
	/// [Inherited relations](self#inherited-relations). `None` where none
	/// does, for the relation's own query to choose its fallback.
	pub fn related(&self, entity: Entity) -> Option<Entity> {
		self.get(entity).ok().map(Relationship::get)
	}
}

impl AncestorQuery<'static, 'static> {
	/// The single lookup step: the anchor `scope_of` names, else the parent
	/// ([`ElementTraverseQuery::element_parent`]), `None` at a root.
	pub fn step(
		scope_of: Option<&ScopeOf>,
		child_of: Option<&ChildOf>,
		attribute_of: Option<&AttributeOf>,
	) -> Option<Entity> {
		scope_of.map(ScopeOf::anchor).or_else(|| {
			ElementTraverseQuery::element_parent(child_of, attribute_of)
		})
	}

	/// [`AncestorQuery::lineage`] over a `&World`, for code outside a system,
	/// ie a hook or a read by reflection.
	///
	/// # Panics
	///
	/// Panics where the world has no global entity, ie lacks [`CorePlugin`].
	pub fn world_lineage(world: &World, entity: Entity) -> Vec<Entity> {
		let mut lineage = vec![entity];
		let mut current = entity;
		while let Some(next) = world
			.get_entity(current)
			.ok()
			.and_then(|current| {
				Self::step(
					current.get::<ScopeOf>(),
					current.get::<ChildOf>(),
					current.get::<AttributeOf>(),
				)
			})
			.filter(|next| {
				world.get_entity(*next).is_ok() && !lineage.contains(next)
			}) {
			lineage.push(next);
			current = next;
		}
		Self::end_lineage(
			lineage,
			|entity| {
				world
					.get::<UserSurfaceRef>(entity)
					.map(UserSurfaceRef::surface)
			},
			IsGlobal::expect(world),
		)
	}

	/// The walk `lineage` with what applies to it last: the surface the
	/// nearest [`UserSurfaceRef`] names, then the `global` entity.
	fn end_lineage(
		mut lineage: Vec<Entity>,
		surface_of: impl Fn(Entity) -> Option<Entity>,
		global: Entity,
	) -> Vec<Entity> {
		if let Some(surface) = lineage
			.iter()
			.find_map(|entity| surface_of(*entity))
			.filter(|surface| !lineage.contains(surface))
		{
			let end = lineage
				.iter()
				.position(|entity| *entity == global)
				.unwrap_or(lineage.len());
			lineage.insert(end, surface);
		}
		if !lineage.contains(&global) {
			lineage.push(global);
		}
		lineage
	}

	/// The entity whose `T` `entity` resolves, see
	/// [`AncestorQuery::get_entity`]: the walk for code holding a `&World`.
	///
	/// # Panics
	///
	/// Panics where `entity` is despawned, as [`World::entity`] does: a task
	/// reading an entity it holds across an await is scoped to it, ie
	/// `EntityCommands::queue_async`, so its despawn cancels the read.
	pub fn world_entity<T: Component>(
		world: &World,
		entity: Entity,
	) -> Option<Entity> {
		Self::world_lineage(world, entity)
			.into_iter()
			.find(|scope| world.entity(*scope).contains::<T>())
	}

	/// The `T` `entity` resolves, see [`AncestorQuery::get`]: the read for
	/// code holding a `&World`, panicking as
	/// [`world_entity`](Self::world_entity) does.
	pub fn world_get<T: Component>(
		world: &World,
		entity: Entity,
	) -> Option<&T> {
		world.get::<T>(Self::world_entity::<T>(world, entity)?)
	}

	/// The target of the inherited relation `R` at `entity`, see
	/// [`AncestorQuery::related`]: the read for code holding a `&World`,
	/// panicking as [`world_entity`](Self::world_entity) does.
	pub fn world_related<R: Relationship>(
		world: &World,
		entity: Entity,
	) -> Option<Entity> {
		Self::world_get::<R>(world, entity).map(Relationship::get)
	}
}

/// On the root of a tree built apart from where it belongs, ie a page built
/// per request for a route: the anchor its lookups continue from, so the tree
/// reads what applies there, the source half of the [`Scopes`] relationship.
/// Wins over the entity's parent, so a scope of the global entity isolates a
/// tree mounted under another.
///
/// Not linked by spawn: a scope is built apart and owned by its parent or its
/// request, the anchor only lending its lookups. A scope whose anchor is
/// despawned loses its `ScopeOf`, its lookups continuing from its parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[relationship(relationship_target = Scopes)]
pub struct ScopeOf(#[entities] pub Entity);

impl ScopeOf {
	/// The entity this scope's lookups continue from.
	pub fn anchor(&self) -> Entity { self.0 }
}

/// Every scope whose lookups continue from this entity: the target half of
/// the [`ScopeOf`] relationship, on the anchor.
#[derive(Debug, Default, Component)]
#[relationship_target(relationship = ScopeOf)]
pub struct Scopes(Vec<Entity>);

/// On the root of a tree built for one surface: the surface whose user it is
/// built for, the source half of the [`UserSurfaceRefs`] relationship.
/// Lookups beneath it reach the surface last, just before the global entity,
/// so what a surface holds of its own user, ie their account on a runtime many
/// people use, stands in for the runtime's, while whatever the package
/// declares still wins.
///
/// An inherited relation, nothing beneath a tree with none reading any one
/// surface's user. A page is released by its host, and one outliving its
/// surface is nobody's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[relationship(relationship_target = UserSurfaceRefs)]
pub struct UserSurfaceRef(#[entities] pub Entity);

impl UserSurfaceRef {
	/// The surface the tree was built for.
	pub fn surface(&self) -> Entity { self.0 }
}

/// Every tree built for this surface: the target half of the [`UserSurfaceRef`]
/// relationship.
#[derive(Debug, Default, Component)]
#[relationship_target(relationship = UserSurfaceRef)]
pub struct UserSurfaceRefs(Vec<Entity>);

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Debug, PartialEq, Component)]
	struct Ink(u32);

	/// A world whose global entity inks `0`.
	fn world() -> World {
		let mut world = CorePlugin::world();
		world.global_mut().insert(Ink(0));
		world
	}

	fn ink(world: &mut World, entity: Entity) -> Option<u32> {
		world.with_state::<AncestorQuery<&Ink>, _>(|query| {
			query.get(entity).ok().map(|ink| ink.0)
		})
	}

	#[crate::test]
	fn nearest_wins_over_the_global() {
		let mut world = world();
		let outer = world.spawn(Ink(1)).id();
		let inner = world.spawn((Ink(2), ChildOf(outer))).id();
		let leaf = world.spawn(ChildOf(inner)).id();
		let beside = world.spawn(ChildOf(outer)).id();
		let detached = world.spawn_empty().id();
		ink(&mut world, leaf).xpect_eq(Some(2));
		ink(&mut world, beside).xpect_eq(Some(1));
		ink(&mut world, detached).xpect_eq(Some(0));
		world.with_state::<AncestorQuery<&Ink>, _>(|query| {
			let global = query.global_entity();
			query
				.get_entities(leaf)
				.xpect_eq(vec![inner, outer, global]);
		});
	}

	/// A detached tree reads what applies where it belongs.
	#[crate::test]
	fn a_scope_continues_the_walk() {
		let mut world = world();
		let place = world.spawn(Ink(3)).id();
		let page = world.spawn(ScopeOf(place)).id();
		let leaf = world.spawn(ChildOf(page)).id();
		ink(&mut world, leaf).xpect_eq(Some(3));
		AncestorQuery::world_lineage(&world, leaf).xpect_eq(vec![
			leaf,
			page,
			place,
			world.global().id(),
		]);
	}

	/// A scope of the global entity cuts a tree off from the one it is
	/// mounted under.
	#[crate::test]
	fn a_scope_of_the_global_isolates() {
		let mut world = world();
		let global = world.global().id();
		let host = world.spawn(Ink(4)).id();
		let hosted = world.spawn((ChildOf(host), ScopeOf(global))).id();
		let leaf = world.spawn(ChildOf(hosted)).id();
		ink(&mut world, leaf).xpect_eq(Some(0));
	}

	/// An attribute entity reads through the element owning it.
	#[crate::test]
	fn an_attribute_reads_its_element() {
		let mut world = world();
		let element = world.spawn(Ink(5)).id();
		let attribute = world.spawn(AttributeOf::new(element)).id();
		ink(&mut world, attribute).xpect_eq(Some(5));
	}

	/// A surface stands in for the global entity in the trees built for it
	/// alone, whatever is declared nearer still winning.
	#[crate::test]
	fn a_surface_stands_in_for_the_global() {
		let mut world = world();
		let global = world.global().id();
		let route = world.spawn_empty().id();
		let surface = world.spawn(Ink(8)).id();
		let other = world.spawn(Ink(9)).id();
		let page = world.spawn((ScopeOf(route), UserSurfaceRef(surface))).id();
		let leaf = world.spawn(ChildOf(page)).id();
		let beside = world.spawn((ScopeOf(route), UserSurfaceRef(other))).id();
		let shared = world.spawn(ScopeOf(route)).id();
		ink(&mut world, leaf).xpect_eq(Some(8));
		ink(&mut world, beside).xpect_eq(Some(9));
		ink(&mut world, shared).xpect_eq(Some(0));
		AncestorQuery::world_lineage(&world, leaf)
			.xpect_eq(vec![leaf, page, route, surface, global]);
		// a walk reaching the global entity by scope passes the surface first
		world.entity_mut(route).insert(ScopeOf(global));
		AncestorQuery::world_lineage(&world, leaf)
			.xpect_eq(vec![leaf, page, route, surface, global]);
		world.entity_mut(route).insert(Ink(10));
		ink(&mut world, leaf).xpect_eq(Some(10));
		world.entity_mut(route).remove::<Ink>();
		world.entity_mut(surface).despawn();
		ink(&mut world, leaf).xpect_eq(Some(0));
	}

	/// A malformed scope loop ends rather than spinning.
	#[crate::test]
	fn a_cycle_ends() {
		let mut world = world();
		let first = world.spawn_empty().id();
		let second = world.spawn(ScopeOf(first)).id();
		world.entity_mut(first).insert(ScopeOf(second));
		ink(&mut world, first).xpect_eq(Some(0));
		AncestorQuery::world_lineage(&world, first)
			.len()
			.xpect_eq(3);
	}

	/// A scope outlives its anchor, its lookups continuing from its parent.
	#[crate::test]
	fn a_scope_drops_with_its_anchor() {
		let mut world = world();
		let parent = world.spawn(Ink(6)).id();
		let place = world.spawn(Ink(7)).id();
		let page = world.spawn((ChildOf(parent), ScopeOf(place))).id();
		let leaf = world.spawn(ChildOf(page)).id();
		ink(&mut world, leaf).xpect_eq(Some(7));
		world.entity_mut(place).despawn();
		world.entity(page).contains::<ScopeOf>().xpect_false();
		ink(&mut world, leaf).xpect_eq(Some(6));
	}

	#[derive(Component)]
	#[relationship(relationship_target = Inked)]
	struct InkOf(Entity);

	#[derive(Component)]
	#[relationship_target(relationship = InkOf)]
	struct Inked(Vec<Entity>);

	/// An inherited relation resolves at the nearest holder, through a scope.
	#[crate::test]
	fn resolves_an_inherited_relation() {
		let mut world = world();
		let near = world.spawn_empty().id();
		let far = world.spawn_empty().id();
		let place = world.spawn(InkOf(far)).id();
		let page = world.spawn(ScopeOf(place)).id();
		let leaf = world.spawn(ChildOf(page)).id();
		let nested = world.spawn((ChildOf(leaf), InkOf(near))).id();
		let inner = world.spawn(ChildOf(nested)).id();
		let detached = world.spawn_empty().id();
		world.with_state::<AncestorQuery<&InkOf>, _>(|query| {
			query.related(leaf).xpect_eq(Some(far));
			query.related(inner).xpect_eq(Some(near));
			query.related(detached).xpect_none();
		});
		AncestorQuery::world_related::<InkOf>(&world, leaf).xpect_eq(Some(far));
	}

	#[crate::test]
	fn an_empty_global_reads_nothing() {
		let mut world = CorePlugin::world();
		let entity = world.spawn_empty().id();
		ink(&mut world, entity).xpect_none();
	}
}
