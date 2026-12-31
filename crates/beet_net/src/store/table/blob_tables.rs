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
/// store, its own included.
fn resolve_tables<T: BlobTables>(
	entities: impl IntoIterator<Item = Entity>,
	tables: &Query<&T>,
	stores: &AncestorQuery<&BlobStore>,
	commands: &mut Commands,
) {
	for entity in entities {
		if let Ok(declared) = tables.get(entity)
			&& let Ok(blobs) = stores.get(entity)
		{
			let (declared, blobs) = (declared.clone(), blobs.clone());
			commands.entity(entity).queue_silenced(
				move |mut entity: EntityWorldMut| match declared.tables(&blobs)
				{
					Ok(tables) => tables.land(&mut entity),
					Err(err) => entity.world_scope(|world| {
						world.handle_command_error::<T>(err)
					}),
				},
			);
		}
	}
}

/// A declaration lands its tables.
fn on_insert_tables<T: BlobTables>(
	ev: On<Insert<T>>,
	tables: Query<&T>,
	stores: AncestorQuery<&BlobStore>,
	mut commands: Commands,
) {
	resolve_tables([ev.entity], &tables, &stores, &mut commands);
}

/// A blob store inserted at or above a declaration is the one it is now over.
fn on_insert_blobs<T: BlobTables>(
	ev: On<Insert<BlobStore>>,
	children: Query<&Children>,
	tables: Query<&T>,
	stores: AncestorQuery<&BlobStore>,
	mut commands: Commands,
) {
	resolve_tables(
		children.iter_descendants_inclusive(ev.entity),
		&tables,
		&stores,
		&mut commands,
	);
}

/// A declaration parented under a blob store after it spawned.
fn on_parent_tables<T: BlobTables>(
	ev: On<Insert<ChildOf>>,
	children: Query<&Children>,
	tables: Query<&T>,
	stores: AncestorQuery<&BlobStore>,
	mut commands: Commands,
) {
	resolve_tables(
		children.iter_descendants_inclusive(ev.entity),
		&tables,
		&stores,
		&mut commands,
	);
}

/// A removed blob store takes the tables over it with it.
fn on_remove_blobs<T: BlobTables>(
	ev: On<Remove<BlobStore>>,
	children: Query<&Children>,
	tables: Query<&T>,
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
