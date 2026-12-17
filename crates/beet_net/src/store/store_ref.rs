//! The relationship binding a store *consumer* to a declared store.

use beet_core::prelude::*;
use bevy::ecs::query::Or;

/// The entity whose store this subtree reads and writes: the source half of
/// the [`StoreRefs`] relationship.
///
/// An inherited relation ([`AncestorQuery`]'s module docs): a consumer reads
/// the store of the nearest entity of its lineage holding either a store or a
/// `StoreRef`, the latter's target's, so a store held nearer wins over a
/// relation further up and the global entity's store is the fallback
/// ([`StoreRefQuery`]).
///
/// Backend-agnostic on purpose. A provider component materializes the erased
/// currency of what it holds on its entity (a
/// [`BlobStore`](crate::prelude::BlobStore) or a
/// [`TableStore`](crate::prelude::TableStore)), so the consumer reads the kind
/// it needs off the target rather than the relation naming one, and a target
/// of the other kind is refused, never read through.
///
/// A resource is declared once, as its provider block, and every consumer names
/// that declaration rather than a backend or a resource name. Spawn it beside the
/// consumer marker so the relationship machinery remaps its `$entity:name` reference:
///
/// ```html
/// <SqliteStore bx:ref="index" path="data.db"/>
/// <Route path="senders" {(SqlSelect{sql:".."}, StoreRef($entity:index))}/>
/// ```
///
/// `allow_self_referential` so a consumer co-located with its store on one
/// entity still links.
///
/// One store per consumer: a consumer of SEVERAL names them one field per role
/// in one place, since a generic `StoreRef` beside a specifically named twin
/// leaves the generic one silently role-bearing. That is the action's own
/// `#[field(required)] #[entities]` fields where nothing else needs the set
/// (`AnalyticsRollupJob`), or one shared component where several consumers do
/// (beet_egress' `LogRef`). `resolve` below is the shared resolver every shape
/// calls.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Component)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = StoreRefs, allow_self_referential)]
pub struct StoreRef(#[entities] pub Entity);

impl StoreRef {
	/// The store entity this consumer is bound to.
	pub fn store(&self) -> Entity { self.0 }

	/// Read a store component an entity materializes asynchronously, ie the
	/// erased [`BlobStore`](crate::prelude::BlobStore) a declaration lands. A
	/// table store is resolved by `TableStore::declared`, whose error says how
	/// to declare one, and a package's own tables by `PackageTableStore`.
	///
	/// A declaration's runtime half lands through the command queue (the
	/// ancestry a stack scope resolves against arrives with the rest of the
	/// scene), so a consumer reading one straight off the entity would race it.
	/// Backs off before failing, and the failure names the entity so an operator
	/// can see which declaration answered nothing.
	pub async fn resolve<T: Component + Clone>(
		world: &AsyncWorld,
		target: Entity,
	) -> Result<T> {
		Self::find(world, target).await.ok_or_else(|| {
			bevyhow!(
				"entity {target} has no `{}`: give the declaration it names a \
				 store provider component of that kind, ie `<FsStore/>` for a \
				 `BlobStore`",
				TypeName::of::<T>()
			)
		})
	}

	/// The `T` `entity` reads, see [`StoreRefQuery`]: its own or an
	/// ancestor's, else that a [`StoreRef`] names, awaited as
	/// [`resolve`](Self::resolve) awaits it, an error where neither is found.
	pub async fn nearest<T: Component + Clone>(
		entity: &AsyncEntity,
	) -> Result<T> {
		let source = entity
			.with_state::<StoreRefQuery<T>, _>(|entity, query| {
				query.source(entity)
			})
			.await?;
		match source {
			Some(StoreSource::Named(target)) => {
				Self::resolve(&entity.world(), target).await
			}
			Some(StoreSource::Held(holder)) => {
				entity
					.world()
					.entity(holder)
					.get::<T, _>(Clone::clone)
					.await
			}
			None => bevybail!(
				"entity {} has no `{}` and no `StoreRef` at or above it: \
				 declare a store provider, ie `<FsStore/>`",
				entity.id(),
				TypeName::of::<T>()
			),
		}
	}

	/// [`resolve`](Self::resolve) answering `None` where it errors, for a
	/// caller whose own error says what to declare.
	pub async fn find<T: Component + Clone>(
		world: &AsyncWorld,
		target: Entity,
	) -> Option<T> {
		let mut backoff = Backoff::default().with_max_attempts(5).stream();
		loop {
			if let Ok(store) = world
				.entity(target)
				.get::<T, _>(|store| store.clone())
				.await
			{
				return Some(store);
			}
			backoff.next().await?;
		}
	}
}

/// Every consumer bound to a store: the target half of the [`StoreRef`]
/// relationship, on the store entity.
#[derive(Debug, Default, Reflect, Component)]
#[reflect(Component)]
#[relationship_target(relationship = StoreRef)]
pub struct StoreRefs(Vec<Entity>);

/// Where the store of kind `T` an entity reads is, see [`StoreRefQuery`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoreSource {
	/// The entity holding the store, the reader's own or an ancestor's.
	Held(Entity),
	/// The target of the nearest [`StoreRef`], where its store lands,
	/// perhaps still landing.
	Named(Entity),
}

impl StoreSource {
	/// The entity the store is, or will be, on.
	pub fn entity(&self) -> Entity {
		match self {
			Self::Held(entity) | Self::Named(entity) => *entity,
		}
	}
}

/// Resolves the store of kind `T` a subtree reads, the inherited
/// [`StoreRef`]: the nearest entity of its lineage holding a `T` or a
/// `StoreRef`, the global entity's `T` where none nearer does.
#[derive(SystemParam)]
pub struct StoreRefQuery<'w, 's, T: Component> {
	lineage: AncestorQuery<
		'w,
		's,
		(Has<T>, Option<&'static StoreRef>),
		Or<(With<T>, With<StoreRef>)>,
	>,
}

impl<T: Component> StoreRefQuery<'_, '_, T> {
	/// Where the `T` `entity` reads is, `None` where its lineage holds
	/// neither.
	pub fn source(&self, entity: Entity) -> Option<StoreSource> {
		let holder = self.lineage.get_entity(entity).ok()?;
		match self.lineage.query().get(holder).ok()? {
			(true, _) => StoreSource::Held(holder),
			(false, Some(store_ref)) => StoreSource::Named(store_ref.store()),
			(false, None) => return None,
		}
		.xsome()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[derive(Debug, Clone, PartialEq, Component)]
	struct Shelf(&'static str);

	fn source(world: &mut World, entity: Entity) -> Option<StoreSource> {
		world
			.with_state::<StoreRefQuery<Shelf>, _>(|query| query.source(entity))
	}

	/// A subtree inherits the store its root names, through a scope, and
	/// a store held nearer wins.
	#[beet_core::test]
	fn inherits_a_store_ref() {
		let mut world = CorePlugin::world();
		world.global_mut().insert(Shelf("global"));
		let declared = world.spawn(Shelf("declared")).id();
		let place = world.spawn(StoreRef(declared)).id();
		let page = world.spawn(ScopeOf(place)).id();
		let leaf = world.spawn(ChildOf(page)).id();
		let held = world.spawn((ChildOf(leaf), Shelf("held"))).id();
		let inner = world.spawn(ChildOf(held)).id();
		let detached = world.spawn_empty().id();
		source(&mut world, leaf).xpect_eq(Some(StoreSource::Named(declared)));
		source(&mut world, inner).xpect_eq(Some(StoreSource::Held(held)));
		let global = world.global().id();
		source(&mut world, detached).xpect_eq(Some(StoreSource::Held(global)));
	}

	#[beet_core::test]
	async fn resolves_the_nearest() {
		let mut world = AsyncPlugin::world();
		let declared = world.spawn(Shelf("declared")).id();
		let root = world.spawn(StoreRef(declared)).id();
		let leaf = world.spawn(ChildOf(root)).id();
		world
			.entity_mut(leaf)
			.run_async_local_then(async |entity| {
				StoreRef::nearest::<Shelf>(&entity).await
			})
			.await
			.unwrap()
			.xpect_eq(Shelf("declared"));
	}
}
