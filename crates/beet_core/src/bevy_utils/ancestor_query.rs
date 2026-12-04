//! The ancestor traversal: what applies to an entity is declared on it or the
//! nearest of its ancestors, else on the [`GlobalScope`].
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
//! - **next**: where an entity's lookups continue, its [`ScopeAnchor`], else
//!   its parent. A tree built apart from the place it belongs to, ie a page
//!   built per request for a route, is anchored there; an anchor at the
//!   [`GlobalScope`] isolates a tree mounted under another, ie a package
//!   hosted under a route of the host's.
//! - **lineage**: an entity, then each `next`, stopping at the first entity
//!   revisited, then the [`GlobalScope`] where the walk did not reach it.
//!
//! A lookup reads the first entity of the lineage matching, a layered read
//! ([`AncestorQuery::get_entities`]) every one, nearest first.
//!
//! ```mermaid
//! flowchart TD
//! 	widget --> page[page root, ScopeAnchor]
//! 	page -. anchor .-> route
//! 	route --> router
//! 	router -. walk ends .-> global[GlobalScope]
//! ```
use crate::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::ecs::query::QueryFilter;
use bevy::ecs::system::SystemParam;

/// Resolves `D` by ancestry from the entity that asks: the nearest of its
/// lineage matching, see the [module docs](self).
///
/// The scoped counterpart of a resource: `AncestorQuery<&Theme>` reads the
/// theme a subtree declares on its root, and the [`GlobalScope`]'s for a tree
/// declaring none.
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Debug, PartialEq, Component)]
/// struct Ink(&'static str);
/// let mut world = World::new();
/// GlobalScope::insert(&mut world, Ink("black"));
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
	anchors: Query<'w, 's, &'static ScopeAnchor>,
	globals: Query<'w, 's, Entity, With<GlobalScope>>,
}

impl<'w, 's, D: 'static + QueryData, F: 'static + QueryFilter>
	AncestorQuery<'w, 's, D, F>
{
	/// The entity a lookup visits after `entity`, see
	/// [`AncestorQuery::step`].
	pub fn next(&self, entity: Entity) -> Option<Entity> {
		AncestorQuery::step(
			self.anchors.get(entity).ok(),
			self.parents.get(entity).ok(),
			self.attributes.get(entity).ok(),
		)
	}

	/// `entity` then each entity a lookup visits after it, stopping at the
	/// first revisited, the [`GlobalScope`] never appended.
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
		let mut lineage = self.ancestors_inclusive(entity).collect::<Vec<_>>();
		if let Some(global) = self
			.global_entity()
			.filter(|global| !lineage.contains(global))
		{
			lineage.push(global);
		}
		lineage
	}

	/// Whether `entity`'s lineage matches the query, ie
	/// `AncestorQuery<(), With<Inert>>` asking if a subtree is inert.
	pub fn contains(&self, entity: Entity) -> bool {
		self.lineage(entity)
			.into_iter()
			.any(|scope| self.query.contains(scope))
	}

	/// The [`GlobalScope`]'s entity, if the world has one.
	pub fn global_entity(&self) -> Option<Entity> { self.globals.iter().next() }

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
					"neither entity {entity}, its ancestors nor the global scope carry `{}`",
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

	/// The [`GlobalScope`]'s `D`.
	pub fn global(
		&self,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, 's>> {
		let global = self
			.global_entity()
			.ok_or_else(|| bevyhow!("this world has no global scope"))?;
		self.query.get(global)?.xok()
	}
}

impl AncestorQuery<'static, 'static> {
	/// The single lookup step: the anchor, else the parent
	/// ([`ElementTraverseQuery::element_parent`]), `None` at a root.
	pub fn step(
		anchor: Option<&ScopeAnchor>,
		child_of: Option<&ChildOf>,
		attribute_of: Option<&AttributeOf>,
	) -> Option<Entity> {
		anchor.map(|anchor| anchor.0).or_else(|| {
			ElementTraverseQuery::element_parent(child_of, attribute_of)
		})
	}

	/// [`AncestorQuery::lineage`] over a `&World`, for code outside a system,
	/// ie a hook or a read by reflection.
	pub fn world_lineage(world: &World, entity: Entity) -> Vec<Entity> {
		let mut lineage = vec![entity];
		let mut current = entity;
		while let Some(next) = world
			.get_entity(current)
			.ok()
			.and_then(|current| {
				Self::step(
					current.get::<ScopeAnchor>(),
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
		if let Some(global) =
			GlobalScope::find(world).filter(|global| !lineage.contains(global))
		{
			lineage.push(global);
		}
		lineage
	}

	/// The entity whose `T` `entity` resolves, see
	/// [`AncestorQuery::get_entity`]: the walk for code holding a `&World`.
	pub fn world_entity<T: Component>(
		world: &World,
		entity: Entity,
	) -> Option<Entity> {
		Self::world_lineage(world, entity)
			.into_iter()
			.find(|scope| world.entity(*scope).contains::<T>())
	}

	/// The `T` `entity` resolves, see [`AncestorQuery::get`]: the read for
	/// code holding a `&World`.
	pub fn world_get<T: Component>(
		world: &World,
		entity: Entity,
	) -> Option<&T> {
		world.get::<T>(Self::world_entity::<T>(world, entity)?)
	}
}

/// On the root of a tree built apart from where it belongs, ie a page built
/// per request for a route: the entity its lookups continue from, so the tree
/// reads what applies there. Wins over the entity's parent, so an anchor at
/// the [`GlobalScope`] isolates a tree mounted under another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct ScopeAnchor(#[entities] pub Entity);

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Debug, PartialEq, Component)]
	struct Ink(u32);

	/// A world whose global scope inks `0`.
	fn world() -> World {
		let mut world = World::new();
		GlobalScope::insert(&mut world, Ink(0));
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
			let global = query.global_entity().unwrap();
			query
				.get_entities(leaf)
				.xpect_eq(vec![inner, outer, global]);
		});
	}

	/// A detached tree reads what applies where it belongs.
	#[crate::test]
	fn an_anchor_continues_the_walk() {
		let mut world = world();
		let place = world.spawn(Ink(3)).id();
		let page = world.spawn(ScopeAnchor(place)).id();
		let leaf = world.spawn(ChildOf(page)).id();
		ink(&mut world, leaf).xpect_eq(Some(3));
		AncestorQuery::world_lineage(&world, leaf).xpect_eq(vec![
			leaf,
			page,
			place,
			GlobalScope::find(&world).unwrap(),
		]);
	}

	/// An anchor at the global scope cuts a tree off from the one it is
	/// mounted under.
	#[crate::test]
	fn an_anchor_at_the_global_isolates() {
		let mut world = world();
		let global = GlobalScope::find(&world).unwrap();
		let host = world.spawn(Ink(4)).id();
		let hosted = world.spawn((ChildOf(host), ScopeAnchor(global))).id();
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

	/// A malformed anchor loop ends rather than spinning.
	#[crate::test]
	fn a_cycle_ends() {
		let mut world = world();
		let first = world.spawn_empty().id();
		let second = world.spawn(ScopeAnchor(first)).id();
		world.entity_mut(first).insert(ScopeAnchor(second));
		ink(&mut world, first).xpect_eq(Some(0));
		AncestorQuery::world_lineage(&world, first)
			.len()
			.xpect_eq(3);
	}

	#[crate::test]
	fn no_global_reads_nothing() {
		let mut world = World::new();
		let entity = world.spawn_empty().id();
		ink(&mut world, entity).xpect_none();
	}
}
