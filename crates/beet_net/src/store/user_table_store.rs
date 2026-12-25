//! [`UserTableStore`]: the tables a package's users keep their records in.
use crate::prelude::*;
use beet_core::prelude::*;

/// Designates the [`TableStore`] declared on this entity as the tables the
/// package's users keep their records in ([`Owner::User`]): on this device,
/// the user's space for the package, the layer of [`Records`] the user's patches and
/// records land in (design item 135). Found per package as
/// [`PackageTableStore`] is, in any package a runtime hosts rather than its
/// own alone, so the store never sits above the tree it serves and no other
/// table consumer finds it as its nearest. Spread on the store's own
/// declaration:
///
/// ```html
/// <LocalStorageStore store_name="user" {(JsonTableStore, UserTableStore)}/>
/// <Router>..</Router>
/// ```
///
/// In a runtime that signs its user in ([`UserAccount`]) each account keeps
/// its own partition of these tables, a visitor the tables themselves, and
/// what a visitor made goes with them as they sign in.
///
/// A subtree whose records live and die with the session wraps itself in a
/// [`SessionTableStore`] rather than overriding this one.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct UserTableStore;

impl TableDesignation for UserTableStore {
	/// Every package keeps its own users' records, whichever runtime hosts
	/// it.
	const RUNTIME_ONLY: bool = false;
	const TABLES: &'static str = "the user tables";
	const EXAMPLE: &'static str = "`<LocalStorageStore store_name=\"user\" \
	                               {(JsonTableStore, UserTableStore)}/>`";
}

/// Resolves the [`UserTableStore`] an entity's records are kept in, its
/// package's one declaration ([`DesignatedTablesQuery`]).
pub type UserTableStoreQuery<'w, 's> =
	DesignatedTablesQuery<'w, 's, UserTableStore>;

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
	/// store of a table consumer beneath a router beside it.
	#[beet_core::test]
	fn resolves_per_package() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let user = world.spawn((ChildOf(root), tables(), UserTableStore)).id();
		let router = world.spawn(ChildOf(root)).id();
		let route = world.spawn(ChildOf(router)).id();
		designated(&mut world, route)
			.unwrap()
			.same(world.entity(user).get::<TableStore>().unwrap())
			.xpect_true();
		world
			.with_state::<AncestorQuery<&TableStore>, _>(|query| {
				query.get(route).is_err()
			})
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
