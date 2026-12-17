//! [`PackageTableStore`]: the tables a package keeps its runtime rows in.
use crate::prelude::*;
use beet_core::prelude::*;

/// Designates the [`TableStore`] declared on this entity as its package's
/// tables: the rows the package writes as it runs, ie its analytics and its
/// records, beside its [`PackageStore`], the package itself. Spread on the
/// store's declaration:
///
/// ```html
/// <DynamoTableBlock label="events" {PackageTableStore}/>
/// <FsStore path="target/tables" {(JsonTableStore, PackageTableStore)}/>
/// ```
///
/// Tables are mutable state kept outside the package's versioned content, so
/// a deploy, a rollback or a package-content sync never touches them, and a
/// package with no table consumers declares none. Nothing infers them from
/// the package store or allocates them unasked: a consumer of a package
/// declaring none is refused with what to declare.
///
/// A consumer resolves them relative to itself
/// ([`PackageTableStoreQuery`], [`resolve`](Self::resolve)), never by a
/// world-wide lookup, and only when it belongs to the package the runtime
/// runs, the one whose root carries the [`PackageStore`]. A package loaded
/// beside it (a command rendering another entry, a hosted package) never
/// reaches those tables, and its own designation is inert, so one package
/// never reads another's rows.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PackageTableStore;

impl PackageTableStore {
	/// Why a visitor's runtime reaches no package tables
	/// ([`reachable`](Self::reachable)): the package's records are one shared
	/// copy its server writes, which a visitor reaches through its origin's
	/// records route ([`OriginRecords`]), refused with this where its
	/// package serves none or it was served from no origin.
	pub const UNREACHABLE: &'static str = "a visitor's runtime, a browser \
	                                       tab or its service worker, reaches \
	                                       its package's records through its \
	                                       origin's routes, never its tables";

	/// Whether this process reaches its package's tables: every runtime but
	/// a visitor's (`JsEnvironment::is_visitor`), a browser tab or its
	/// service worker, which holds no credential for them, so a row it would
	/// write is its origin's to write.
	pub fn reachable() -> bool {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				!js_runtime::environment().is_visitor()
			} else {
				true
			}
		}
	}

	/// The tables of the package `entity` belongs to, waiting out a
	/// designated declaration whose table store is still attaching.
	///
	/// ## Errors
	/// Errors as [`PackageTableStoreQuery::get`] refuses, once the wait is
	/// over.
	#[cfg(feature = "std")]
	pub async fn resolve(entity: &AsyncEntity) -> Result<TableStore> {
		let mut backoff = Backoff::default().with_max_attempts(5).stream();
		while backoff.next().await.is_some() {
			if let Some(store) = entity
				.with_state::<PackageTableStoreQuery, _>(|entity, query| {
					query.find(entity)
				})
				.await??
			{
				return Ok(store);
			}
		}
		entity
			.with_state::<PackageTableStoreQuery, _>(|entity, query| {
				query.get(entity)
			})
			.await?
	}
}

impl TableDesignation for PackageTableStore {
	const RUNTIME_ONLY: bool = true;
	const TABLES: &'static str = "the package tables";
	const EXAMPLE: &'static str = "`<DynamoTableBlock label=\"events\" \
	                               {PackageTableStore}/>` or `<FsStore \
	                               path=\"..\" {(JsonTableStore, \
	                               PackageTableStore)}/>`";
}

/// Resolves the [`PackageTableStore`] of the package an entity belongs to:
/// the root of the nearest [`PackageFiles`] at or above it, which must be the
/// runtime's own package, the one rooted beside the [`PackageStore`].
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let mut world = StorePlugin.into_world();
/// let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
/// let tables = TableStore::new(InMemoryTableStore::new());
/// world.spawn((ChildOf(root), tables.clone(), PackageTableStore));
/// let widget = world.spawn(ChildOf(root)).id();
/// world
/// 	.with_state::<PackageTableStoreQuery, _>(|query| query.get(widget))
/// 	.unwrap()
/// 	.same(&tables)
/// 	.xpect_true();
/// // an entity of no package has no tables
/// let stranger = world.spawn_empty().id();
/// world
/// 	.with_state::<PackageTableStoreQuery, _>(|query| query.get(stranger))
/// 	.unwrap_err();
/// ```
pub type PackageTableStoreQuery<'w, 's> =
	DesignatedTablesQuery<'w, 's, PackageTableStore>;

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A world whose driver package is rooted at the answered entity.
	fn driver(world: &mut World) -> Entity {
		world.spawn(PackageStore::root(BlobStore::temp())).id()
	}

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	/// `asker`'s package tables, or the error refusing them.
	fn resolve(world: &mut World, asker: Entity) -> Result<TableStore> {
		world.with_state::<PackageTableStoreQuery, _>(|query| query.get(asker))
	}

	#[beet_core::test]
	fn resolves_within_the_driver_package() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		let store = tables();
		world.spawn((ChildOf(root), store.clone(), PackageTableStore));
		let asker = world.spawn(ChildOf(root)).id();
		resolve(&mut world, asker)
			.unwrap()
			.same(&store)
			.xpect_true();
	}

	/// A tree built apart from its entry carries its package's files, and
	/// with them its root.
	#[beet_core::test]
	fn resolves_from_a_tree_built_apart() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		let files = world.entity(root).get::<PackageFiles>().unwrap().clone();
		let page = world.spawn(files).id();
		let widget = world.spawn(ChildOf(page)).id();
		resolve(&mut world, widget).unwrap();
	}

	/// An asker in a package loaded beside the runtime's is refused by name,
	/// whatever that package designates, and its designation never stands
	/// in for the runtime's.
	#[beet_core::test]
	fn refuses_another_package() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		let foreign = world.spawn(PackageFiles::new(BlobStore::temp())).id();
		world.spawn((ChildOf(foreign), tables(), PackageTableStore));
		let asker = world.spawn(ChildOf(foreign)).id();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains(&format!("rooted at {foreign}"))
			.xpect_contains("not the one this runtime runs");
		// the driver's own still resolves its one designation
		let driver_asker = world.spawn(ChildOf(root)).id();
		resolve(&mut world, driver_asker).unwrap();
	}

	#[beet_core::test]
	fn refuses_no_package() {
		let mut world = StorePlugin.into_world();
		world.spawn((tables(), PackageTableStore));
		let asker = world.spawn_empty().id();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains("belongs to no package");
	}

	/// Never inferred from a blob store or any nearer table store.
	#[beet_core::test]
	fn refuses_none_declared() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		let asker = world.spawn((ChildOf(root), tables())).id();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains("declares none")
			.xpect_contains("PackageTableStore");
	}

	#[beet_core::test]
	fn refuses_two() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		let asker = world.spawn(ChildOf(root)).id();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains("designates 2 `PackageTableStore` table stores");
	}

	/// A designation whose declaration this binary does not register names
	/// it, rather than dropping writes.
	#[beet_core::test]
	fn names_an_unregistered_declaration() {
		let mut world = StorePlugin.into_world();
		let root = driver(&mut world);
		world.spawn((
			ChildOf(root),
			PackageTableStore,
			Unregistered::new(
				"DynamoTableBlock",
				value!({ "label": "events" }),
			),
		));
		let asker = world.spawn(ChildOf(root)).id();
		world
			.with_state::<PackageTableStoreQuery, _>(|query| query.find(asker))
			.unwrap()
			.xpect_none();
		resolve(&mut world, asker)
			.unwrap_err()
			.to_string()
			.xpect_contains("`DynamoTableBlock`");
	}

	/// Rows outlive the package that wrote them: a reload despawns its root
	/// and roots it again, and the new designation over the same backend
	/// reads what the old one wrote, nothing allocated afresh.
	#[beet_core::test]
	async fn rows_survive_a_package_reload() {
		let backend = BlobStore::temp();
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		for expected in [1, 2] {
			let root = driver(&mut world);
			world.spawn((
				ChildOf(root),
				JsonTableStore::over(backend.clone()).unwrap(),
				PackageTableStore,
			));
			let asker = world.spawn(ChildOf(root)).id();
			let rows = resolve(&mut world, asker)
				.unwrap()
				.table::<table_test::NamedRow>();
			let held =
				rows.get("count").await.unwrap().map_or(0, |row| row.value);
			rows.put(table_test::NamedRow::new("count", held + 1))
				.await
				.unwrap();
			rows.get("count")
				.await
				.unwrap()
				.unwrap()
				.value
				.xpect_eq(expected);
			world.entity_mut(root).despawn();
		}
	}

	/// A table store landing after the consumer asks is waited for.
	#[beet_core::test]
	async fn waits_for_an_attaching_declaration() {
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let root = driver(&mut world);
		let declaration = world.spawn((ChildOf(root), PackageTableStore)).id();
		let asker = world.spawn(ChildOf(root)).id();
		let store = tables();
		let landed = store.clone();
		world
			.run_async_local_then(async move |world| {
				let resolving = async {
					PackageTableStore::resolve(&world.entity(asker)).await
				};
				let landing = async {
					time_ext::sleep(Duration::from_millis(50)).await;
					world.entity(declaration).insert(landed).await
				};
				let (resolved, landing) =
					beet_core::exports::futures_lite::future::zip(
						resolving, landing,
					)
					.await;
				landing.unwrap();
				resolved.unwrap().same(&store).xpect_true();
			})
			.await;
	}
}
