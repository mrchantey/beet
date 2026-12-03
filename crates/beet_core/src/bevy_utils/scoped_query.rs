//! Scoped components: a component resolved by ancestry from the entity that
//! asks, the [`RootScope`]'s where no ancestor carries one.
//!
//! One world hosts many trees that each want their own copy of what would
//! otherwise be a resource, ie a terminal session's or another package's
//! theme. Such a component is declared on the root of the subtree it covers,
//! and read through [`ScopedQuery`], which walks from the entity asking up its
//! [`ChildOf`] ancestry, continuing through a [`ScopeAnchor`] where a tree was
//! built apart from where it is used, and falls back to the [`RootScope`],
//! the one entity holding the world's defaults.
use crate::prelude::*;
use bevy::ecs::component::Mutable;
use bevy::ecs::query::QueryData;
use bevy::ecs::query::QueryFilter;
use bevy::ecs::system::SystemParam;

/// Marks the entity holding the world's default of every scoped component,
/// the one a [`ScopedQuery`] reads where no ancestor of the entity asking
/// carries its own: the scope every tree has unless it declares another.
///
/// One per world, enforced by its insert hook at the next flush. Spawned by
/// whichever plugin first needs a default ([`RootScope::entity`]), never by
/// hand.
#[derive(Debug, Default, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = hook_ext::exclusive_with::<RootScope>(
	"read or extend the existing one through `RootScope::entity`"
))]
pub struct RootScope;

impl RootScope {
	/// The root scope's entity, spawned where the world has none yet.
	pub fn entity(world: &mut World) -> Entity {
		match Self::find(world) {
			Some(entity) => entity,
			None => world.spawn(Self).id(),
		}
	}

	/// The root scope's entity, if the world has one.
	pub fn find(world: &World) -> Option<Entity> {
		world
			.try_query_filtered::<Entity, With<Self>>()?
			.iter(world)
			.next()
	}

	/// The root scope's `T`, if the world has a root carrying one.
	pub fn get<T: Component>(world: &World) -> Option<&T> {
		world.get::<T>(Self::find(world)?)
	}

	/// Insert `bundle` on the root scope, spawning it where absent, ie the
	/// world's default theme. Returns the root's entity.
	pub fn insert(world: &mut World, bundle: impl Bundle) -> Entity {
		let root = Self::entity(world);
		world.entity_mut(root).insert(bundle);
		root
	}

	/// The root scope's `T`, its default inserted where absent: how a plugin
	/// extends a scoped default, ie registers its style rules.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// #[derive(Default, Component)]
	/// struct Count(u32);
	/// let mut world = World::new();
	/// RootScope::get_or_init::<Count>(&mut world).0 += 1;
	/// RootScope::get_or_init::<Count>(&mut world).0.xpect_eq(1);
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

/// On the root of a tree built apart from where it is used, ie a page built
/// per request for a route: the entity a [`ScopedQuery`] continues from, so
/// the tree reads the scope of the place it was built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct ScopeAnchor(#[entities] pub Entity);

impl ScopeAnchor {
	/// The entity a scoped lookup visits after one with `anchor` and `parent`:
	/// the anchor, else the parent.
	fn next(anchor: Option<&Self>, parent: Option<&ChildOf>) -> Option<Entity> {
		anchor
			.map(|anchor| anchor.0)
			.or_else(|| parent.map(ChildOf::parent))
	}

	/// `entity` and every entity a scoped lookup visits after it, nearest
	/// first, then the [`RootScope`] where none of them is it: the
	/// [`ScopedQuery`] walk for code holding a `&World`, ie reading a
	/// component by reflection.
	pub fn lineage(world: &World, entity: Entity) -> Vec<Entity> {
		let mut lineage = Vec::new();
		let mut next = Some(entity);
		while let Some(entity) =
			next.filter(|entity| world.get_entity(*entity).is_ok())
		{
			lineage.push(entity);
			next = Self::next(
				world.get::<Self>(entity),
				world.get::<ChildOf>(entity),
			);
		}
		if let Some(root) =
			RootScope::find(world).filter(|root| !lineage.contains(root))
		{
			lineage.push(root);
		}
		lineage
	}

	/// The `T` `entity` resolves, see [`ScopedQuery::get`]: the read for code
	/// holding a `&World`.
	pub fn get<T: Component>(world: &World, entity: Entity) -> Option<&T> {
		world.get::<T>(Self::scope::<T>(world, entity)?)
	}

	/// The entity whose `T` `entity` resolves, see [`ScopedQuery::scope`]:
	/// the walk for code holding a `&World`, ie a hook registering into the
	/// nearest scope.
	pub fn scope<T: Component>(
		world: &World,
		entity: Entity,
	) -> Option<Entity> {
		Self::lineage(world, entity)
			.into_iter()
			.find(|scope| world.entity(*scope).contains::<T>())
	}
}

/// Resolves `D` by ancestry from the entity that asks: the nearest of it and
/// its ancestors matching, continuing through a [`ScopeAnchor`], else the
/// [`RootScope`] where it matches.
///
/// The scoped counterpart of a resource: `ScopedQuery<&Theme>` reads the
/// theme a subtree declares on its root, and the root scope's for a tree
/// declaring none.
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Debug, PartialEq, Component)]
/// struct Ink(&'static str);
/// let mut world = World::new();
/// let root = RootScope::entity(&mut world);
/// world.entity_mut(root).insert(Ink("black"));
/// let plain = world.spawn_empty().id();
/// let red = world.spawn((Ink("red"), children![()])).id();
/// let child = world.entity(red).get::<Children>().unwrap()[0];
/// world.with_state::<ScopedQuery<&Ink>, _>(|query| {
/// 	query.get(plain).unwrap().xpect_eq(Ink("black"));
/// 	query.get(child).unwrap().xpect_eq(Ink("red"));
/// });
/// ```
#[derive(SystemParam)]
pub struct ScopedQuery<'w, 's, D, F = ()>
where
	D: 'static + QueryData,
	F: 'static + QueryFilter,
{
	query: Query<'w, 's, D, F>,
	parents: Query<'w, 's, &'static ChildOf>,
	anchors: Query<'w, 's, &'static ScopeAnchor>,
	roots: Query<'w, 's, Entity, With<RootScope>>,
}

impl<'w, 's, D, F> ScopedQuery<'w, 's, D, F>
where
	D: 'static + QueryData,
	F: 'static + QueryFilter,
{
	/// The entity a lookup visits after `entity`: its [`ScopeAnchor`], else
	/// its parent.
	pub fn next(&self, entity: Entity) -> Option<Entity> {
		ScopeAnchor::next(
			self.anchors.get(entity).ok(),
			self.parents.get(entity).ok(),
		)
	}

	/// The root scope's entity, if the world has one.
	pub fn root_entity(&self) -> Option<Entity> { self.roots.iter().next() }

	/// The underlying query, ie to read a scope [`scopes`](Self::scopes)
	/// named.
	pub fn query(&self) -> &Query<'w, 's, D, F> { &self.query }

	/// Every entity `entity` resolves `D` from, nearest first: each of it and
	/// its ancestors matching, then the root scope where it matches and is
	/// not among them. Where scopes layer, ie a subtree's style rules over
	/// the root's, this is the stack.
	pub fn scopes(&self, entity: Entity) -> Vec<Entity> {
		let mut scopes = Vec::new();
		let mut next = Some(entity);
		while let Some(entity) = next {
			if self.query.contains(entity) {
				scopes.push(entity);
			}
			next = self.next(entity);
		}
		if let Some(root) = self
			.root_entity()
			.filter(|root| self.query.contains(*root) && !scopes.contains(root))
		{
			scopes.push(root);
		}
		scopes
	}

	/// The entity `entity` resolves `D` from: the nearest of it and its
	/// ancestors matching, else the root scope where it matches.
	pub fn scope(&self, entity: Entity) -> Option<Entity> {
		let mut next = Some(entity);
		while let Some(entity) = next {
			if self.query.contains(entity) {
				return Some(entity);
			}
			next = self.next(entity);
		}
		self.root_entity().filter(|root| self.query.contains(*root))
	}

	/// The `D` `entity` resolves, see [`scope`](Self::scope).
	pub fn get(
		&self,
		entity: Entity,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, 's>> {
		let scope = self.scope(entity).ok_or_else(|| {
			bevyhow!(
				"neither entity {entity}, its ancestors nor the root scope carry `{}`",
				TypeName::of::<D>().short()
			)
		})?;
		self.query.get(scope)?.xok()
	}

	/// The `D` `entity` resolves, mutably, see [`scope`](Self::scope).
	pub fn get_mut(&mut self, entity: Entity) -> Result<D::Item<'_, 's>> {
		let scope = self.scope(entity).ok_or_else(|| {
			bevyhow!(
				"neither entity {entity}, its ancestors nor the root scope carry `{}`",
				TypeName::of::<D>().short()
			)
		})?;
		self.query.get_mut(scope)?.xok()
	}

	/// The root scope's `D`.
	pub fn root(
		&self,
	) -> Result<<<D as QueryData>::ReadOnly as QueryData>::Item<'_, 's>> {
		let root = self
			.root_entity()
			.ok_or_else(|| bevyhow!("this world has no root scope"))?;
		self.query.get(root)?.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Debug, PartialEq, Component)]
	struct Ink(u32);

	/// A world whose root scope inks `0`.
	fn world() -> World {
		let mut world = World::new();
		let root = RootScope::entity(&mut world);
		world.entity_mut(root).insert(Ink(0));
		world
	}

	fn ink(world: &mut World, entity: Entity) -> Option<u32> {
		world.with_state::<ScopedQuery<&Ink>, _>(|query| {
			query.get(entity).ok().map(|ink| ink.0)
		})
	}

	#[crate::test]
	fn nearest_wins_over_the_root() {
		let mut world = world();
		let outer = world.spawn(Ink(1)).id();
		let inner = world.spawn((Ink(2), ChildOf(outer))).id();
		let leaf = world.spawn(ChildOf(inner)).id();
		let beside = world.spawn(ChildOf(outer)).id();
		let detached = world.spawn_empty().id();
		ink(&mut world, leaf).xpect_eq(Some(2));
		ink(&mut world, beside).xpect_eq(Some(1));
		ink(&mut world, detached).xpect_eq(Some(0));
		world.with_state::<ScopedQuery<&Ink>, _>(|query| {
			let root = query.root_entity().unwrap();
			query.scopes(leaf).xpect_eq(vec![inner, outer, root]);
		});
	}

	/// A detached tree reads the scope of the place it was built for.
	#[crate::test]
	fn an_anchor_continues_the_walk() {
		let mut world = world();
		let place = world.spawn(Ink(3)).id();
		let page = world.spawn(ScopeAnchor(place)).id();
		let leaf = world.spawn(ChildOf(page)).id();
		ink(&mut world, leaf).xpect_eq(Some(3));
		ScopeAnchor::lineage(&world, leaf).xpect_eq(vec![
			leaf,
			page,
			place,
			RootScope::find(&world).unwrap(),
		]);
	}

	#[crate::test]
	fn no_root_reads_nothing() {
		let mut world = World::new();
		let entity = world.spawn_empty().id();
		ink(&mut world, entity).xpect_none();
	}

	#[crate::test]
	#[should_panic = "already carries one"]
	fn one_root_per_world() {
		let mut world = World::new();
		world.spawn(RootScope);
		world.spawn(RootScope);
		world.flush();
	}
}
