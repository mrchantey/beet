//! [`PackageTableStore`]: the tables a package keeps its runtime rows in.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// Designates the [`TableStore`] declared on this entity as its package's
/// tables: the rows the package writes as it runs, ie its analytics and its
/// [`PackageKvStore`] entries, beside its [`PackageStore`], the package
/// itself. Spread on the store's declaration:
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
#[derive(SystemParam)]
pub struct PackageTableStoreQuery<'w, 's> {
	files: AncestorQuery<'w, 's, &'static PackageFiles>,
	drivers: Query<'w, 's, (), With<PackageStore>>,
	designations: Query<
		'w,
		's,
		(Entity, Option<&'static TableStore>),
		With<PackageTableStore>,
	>,
	unregistered: UnregisteredQuery<'w, 's>,
}

impl PackageTableStoreQuery<'_, '_> {
	/// The package tables of `asker`, `None` while its package's one
	/// designation has yet to attach its table store.
	///
	/// ## Errors
	/// Errors when `asker` belongs to no package, to a package other than
	/// the runtime's own, or to one designating no tables or several.
	pub fn find(&self, asker: Entity) -> Result<Option<TableStore>> {
		let root = self.package_of(asker)?;
		let designations = self
			.designations
			.iter()
			.filter(|(entity, _)| self.package_of(*entity).ok() == Some(root))
			.collect::<Vec<_>>();
		match designations.as_slice() {
			[(_, store)] => store.cloned().xok(),
			[] => bevybail!(
				"{asker} needs its package's tables and its package declares \
				 none: spread `PackageTableStore` on a table store \
				 declaration, ie `<DynamoTableBlock label=\"events\" \
				 {{PackageTableStore}}/>` or `<FsStore path=\"..\" \
				 {{(JsonTableStore, PackageTableStore)}}/>`"
			),
			many => bevybail!(
				"{asker}'s package declares {} package table stores, at {}: \
				 designate one",
				many.len(),
				many.iter()
					.map(|(entity, _)| entity.to_string())
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// The package tables of `asker`.
	///
	/// ## Errors
	/// Errors as [`find`](Self::find) does, and when the designation has no
	/// table store, naming what it holds unregistered.
	pub fn get(&self, asker: Entity) -> Result<TableStore> {
		if let Some(store) = self.find(asker)? {
			return store.xok();
		}
		let root = self.package_of(asker)?;
		let (entity, _) = self
			.designations
			.iter()
			.find(|(entity, _)| self.package_of(*entity).ok() == Some(root))
			.ok_or_else(|| bevyhow!("{asker}'s package tables vanished"))?;
		match self.unregistered.names(entity).as_slice() {
			[] => bevybail!(
				"the package tables {asker} needs, designated at {entity}, \
				 never attached a table store: give the designation a table \
				 store declaration, ie `<DynamoTableBlock label=\"events\" \
				 {{PackageTableStore}}/>`"
			),
			names => bevybail!(
				"the package tables {asker} needs, designated at {entity}, \
				 never attached a table store: this binary does not register \
				 its declaration ({}), so build it with the feature that does",
				names
					.iter()
					.map(|name| format!("`{name}`"))
					.collect::<Vec<_>>()
					.join(", ")
			),
		}
	}

	/// The root of the runtime's own package `entity` belongs to.
	fn package_of(&self, entity: Entity) -> Result<Entity> {
		let files = self.files.get(entity).map_err(|_| {
			bevyhow!(
				"{entity} belongs to no package, so it has no package tables: \
				 an entry load roots its package"
			)
		})?;
		let root = files
			.root()
			.ok_or_else(|| bevyhow!("{entity}'s package files have no root"))?;
		match self.drivers.contains(root) {
			true => root.xok(),
			false => bevybail!(
				"{entity} belongs to the package rooted at {root} ({}), not \
				 the one this runtime runs: only the runtime's own package \
				 reaches its tables",
				files.describe()
			),
		}
	}
}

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
			.xpect_contains("declares 2 package table stores");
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
		let key = Nsid::parse("org.beet.test#count").unwrap();
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		for expected in [1, 2] {
			let root = driver(&mut world);
			world.spawn((
				ChildOf(root),
				JsonTableStore::over(backend.clone()).unwrap(),
				PackageTableStore,
			));
			let asker = world.spawn(ChildOf(root)).id();
			let kv = PackageKvStore::new(resolve(&mut world, asker).unwrap());
			kv.increment(&key, 1).await.unwrap().xpect_eq(expected);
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
