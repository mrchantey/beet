//! [`UserTableStore`]: the tables a package's users keep their records in.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// Designates the [`TableStore`] declared on this entity as the tables the
/// package's users keep their records in ([`Owner::User`]), found per
/// package as [`PackageTableStore`] is, in any package a runtime hosts
/// rather than its own alone, so the store never sits above the
/// tree it serves and no other table consumer finds it as its nearest.
/// Spread on the store's own declaration:
///
/// ```html
/// <LocalStorageStore store_name="user" {(JsonTableStore, UserTableStore)}/>
/// <Router>..</Router>
/// ```
///
/// One on an entity wrapping content overrides the package's for that
/// subtree alone, the nearest winning, ie a section whose records live and
/// die with the session:
///
/// ```html
/// <section {(InMemoryTableStore, UserTableStore)}>..</section>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct UserTableStore;

impl TableDesignation for UserTableStore {
	/// A designation wrapping content scopes that content alone, so the
	/// package's is a bare declaration.
	type Declared = Without<Children>;
	/// Every package keeps its own users' records, whichever runtime hosts
	/// it.
	const RUNTIME_ONLY: bool = false;
	const TABLES: &'static str = "the user tables";
	const EXAMPLE: &'static str = "`<LocalStorageStore store_name=\"user\" \
	                               {(JsonTableStore, UserTableStore)}/>`";
}

/// Resolves the [`UserTableStore`] an entity's records are kept in: the
/// nearest designation at or above it, else its package's one bare
/// declaration ([`DesignatedTablesQuery`]).
#[derive(SystemParam)]
pub struct UserTableStoreQuery<'w, 's> {
	nearest: AncestorQuery<
		'w,
		's,
		(Entity, Option<&'static TableStore>),
		With<UserTableStore>,
	>,
	package: DesignatedTablesQuery<'w, 's, UserTableStore>,
}

impl UserTableStoreQuery<'_, '_> {
	/// The user tables of `subject` or why they cannot be had, `None` where
	/// nothing designates any for it.
	pub fn designated(&self, subject: Entity) -> Option<Result<TableStore>> {
		match self.nearest.get(subject) {
			Ok((entity, store)) => store
				.cloned()
				.ok_or_else(|| self.package.unattached(subject, entity))
				.xsome(),
			Err(_) => self.package.designated(subject),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn designated(world: &mut World, subject: Entity) -> Option<TableStore> {
		world.with_state::<UserTableStoreQuery, _>(|query| {
			query.designated(subject).map(Result::unwrap)
		})
	}

	/// The package's designation serves its tree, never as the nearest
	/// store of a table consumer beneath a router beside it, and a subtree
	/// designating its own overrides it there alone.
	#[beet_core::test]
	fn resolves_per_package_and_overrides_a_subtree() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let user = tables();
		world.spawn((ChildOf(root), user.clone(), UserTableStore));
		let router = world.spawn(ChildOf(root)).id();
		let route = world.spawn(ChildOf(router)).id();
		designated(&mut world, route)
			.unwrap()
			.same(&user)
			.xpect_true();
		world
			.with_state::<AncestorQuery<&TableStore>, _>(|query| {
				query.get(route).is_err()
			})
			.xpect_true();

		let session = tables();
		let section = world
			.spawn((ChildOf(router), session.clone(), UserTableStore))
			.id();
		let inside = world.spawn(ChildOf(section)).id();
		designated(&mut world, inside)
			.unwrap()
			.same(&session)
			.xpect_true();
		designated(&mut world, route)
			.unwrap()
			.same(&user)
			.xpect_true();
	}

	/// A package designating none has none, and a designation that never
	/// attached a store is refused by name.
	#[beet_core::test]
	fn none_designated_and_unattached() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let subject = world.spawn(ChildOf(root)).id();
		designated(&mut world, subject).xpect_none();
		world.spawn((ChildOf(root), UserTableStore));
		world
			.with_state::<UserTableStoreQuery, _>(|query| {
				query.designated(subject).unwrap().unwrap_err()
			})
			.to_string()
			.xpect_contains("the user tables")
			.xpect_contains("never attached a table store");
	}
}
