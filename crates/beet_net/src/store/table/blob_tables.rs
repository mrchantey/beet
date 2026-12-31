//! [`BlobTables`]: tables a declaration keeps in the nearest blob store at or
//! above it, landing as the store does.
use crate::prelude::*;
use beet_core::prelude::*;
use core::marker::PhantomData;

/// A declaration of tables kept as files in the nearest [`BlobStore`] at or
/// above it, whose [`TableStore`] [`BlobTablesPlugin`] lands beside it.
pub(crate) trait BlobTables: Clone + Component {
	/// The tables this declares in `blobs`.
	fn tables(&self, blobs: &BlobStore) -> Result<TableStore>;
}

/// Lands the tables of every `T` once its blob store does, and follows it as
/// stores are inserted, parented and removed above.
pub(crate) struct BlobTablesPlugin<T>(PhantomData<fn() -> T>);

impl<T> Default for BlobTablesPlugin<T> {
	fn default() -> Self { Self(PhantomData) }
}

impl<T: BlobTables> Plugin for BlobTablesPlugin<T> {
	fn build(&self, app: &mut App) {
		app.add_observer(on_insert_tables::<T>)
			.add_observer(on_insert_blobs::<T>)
			.add_observer(on_parent_tables::<T>)
			.add_observer(on_remove_blobs::<T>)
			.add_observer(on_remove_tables::<T>);
	}
}

/// Land the [`TableStore`] of each `T` in `entities` over its nearest blob
/// store, its own included, found as the command runs: a store spawned beside
/// the declaration is still landing as this is called, and one above it is
/// never taken in its place.
fn resolve_tables<T: BlobTables>(
	entities: impl IntoIterator<Item = Entity>,
	tables: &Query<(), With<T>>,
	commands: &mut Commands,
) {
	for entity in entities
		.into_iter()
		.filter(|entity| tables.contains(*entity))
	{
		commands.entity(entity).queue_silenced(
			move |mut entity: EntityWorldMut| {
				let id = entity.id();
				let blobs = entity.world_scope(|world| {
					world.with_state::<AncestorQuery<&BlobStore>, _>(|stores| {
						stores.get(id).ok().cloned()
					})
				});
				let (Some(declared), Some(blobs)) =
					(entity.get::<T>().cloned(), blobs)
				else {
					return;
				};
				match declared.tables(&blobs) {
					Ok(tables) => tables.land(&mut entity),
					Err(err) => entity.world_scope(|world| {
						world.handle_command_error::<T>(err)
					}),
				}
			},
		);
	}
}

/// A declaration lands its tables.
fn on_insert_tables<T: BlobTables>(
	ev: On<Insert<T>>,
	tables: Query<(), With<T>>,
	mut commands: Commands,
) {
	resolve_tables([ev.entity], &tables, &mut commands);
}

/// A blob store inserted at or above a declaration is the one it is now over.
fn on_insert_blobs<T: BlobTables>(
	ev: On<Insert<BlobStore>>,
	children: Query<&Children>,
	tables: Query<(), With<T>>,
	mut commands: Commands,
) {
	resolve_tables(
		children.iter_descendants_inclusive(ev.entity),
		&tables,
		&mut commands,
	);
}

/// A declaration parented under a blob store after it spawned.
fn on_parent_tables<T: BlobTables>(
	ev: On<Insert<ChildOf>>,
	children: Query<&Children>,
	tables: Query<(), With<T>>,
	mut commands: Commands,
) {
	resolve_tables(
		children.iter_descendants_inclusive(ev.entity),
		&tables,
		&mut commands,
	);
}

/// A removed blob store takes the tables over it with it.
fn on_remove_blobs<T: BlobTables>(
	ev: On<Remove<BlobStore>>,
	children: Query<&Children>,
	tables: Query<(), With<T>>,
	stores: AncestorQuery<(Entity, &BlobStore)>,
	mut commands: Commands,
) {
	for entity in children.iter_descendants_inclusive(ev.entity) {
		// the store is still present during this observer
		if tables.contains(entity)
			&& stores
				.get(entity)
				.is_ok_and(|(holder, _)| holder == ev.entity)
		{
			commands.entity(entity).try_remove::<TableStore>();
		}
	}
}

/// A removed declaration takes its tables with it.
fn on_remove_tables<T: BlobTables>(ev: On<Remove<T>>, mut commands: Commands) {
	commands.entity(ev.entity).try_remove::<TableStore>();
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Where the tables of `declared` land, spawned beside a blob store of
	/// its own and beneath another.
	fn lands_over(declared: impl Bundle) -> String {
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let root = world.spawn(InMemoryBlobStore::named("above")).flush();
		let entity = world.spawn((ChildOf(root), declared)).flush();
		world.get::<TableStore>(entity).unwrap().describe()
	}

	/// Tables are over the blob store declared beside them, never the one
	/// above, whichever of the two is written first.
	#[beet_core::test]
	fn lands_over_its_own_blob_store() {
		let own = || InMemoryBlobStore::named("own");
		for described in [
			lands_over((JsonTableStore::default(), own())),
			lands_over((own(), JsonTableStore::default())),
			lands_over((RowFileTableStore::default(), own())),
			lands_over((own(), RowFileTableStore::default())),
		] {
			described.xpect_contains(":memory:own");
		}
		lands_over(RowFileTableStore::default())
			.xpect_contains(":memory:above");
	}
}
