//! [`TablesWritten`]: how a runtime hears that another process of its machine
//! wrote the tables its user's records are kept in.
#[cfg(doc)]
use crate::prelude::*;
use beet_core::prelude::*;

/// Triggered on a [`UserTableStore`]'s entity once a process of this machine
/// wrote its tables, this one included, so whoever shows a user's records
/// reads them again: a command saving beside a running server is on the
/// server's next page, and the server's next save is made over it.
///
/// Told by the files the tables are kept in
/// ([`TableProvider::watch_paths`]), so natively and of a store in files
/// alone. The runtimes of one browser tell each other through the
/// [`RecordsChannel`] instead.
#[derive(Debug, Clone, EntityTargetEvent)]
pub struct TablesWritten;

#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
pub(super) use native::*;

#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
mod native {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// On the entity of a table store: the watchers of the files it is kept
	/// in, despawned with it.
	#[derive(Debug, Component)]
	#[relationship_target(relationship = TableWatchOf, linked_spawn)]
	pub struct TableWatches(Vec<Entity>);

	/// On an [`FsWatcher`] of a file some tables are kept in: their entity.
	#[derive(Debug, Component)]
	#[relationship(relationship_target = TableWatches)]
	pub struct TableWatchOf(#[entities] Entity);

	impl TableWatchOf {
		/// Observer: watch the files a user's tables are kept in as they
		/// land, in place of those the store before them was kept in.
		pub fn tables_landed(
			ev: On<Insert<(TableStore, UserTableStore)>>,
			stores: Query<&TableStore, With<UserTableStore>>,
			mut commands: Commands,
		) {
			let Ok(store) = stores.get(ev.entity) else {
				return;
			};
			commands.entity(ev.entity).despawn_related::<TableWatches>();
			for path in store.watch_paths() {
				commands
					.spawn((FsWatcher::new(path), Self(ev.entity)))
					.observe_any(Self::tell);
			}
		}

		/// Observer: say the tables a watcher is of were written.
		fn tell(
			ev: On<DirEvent>,
			watches: Query<&Self>,
			mut commands: Commands,
		) {
			if let Ok(tables) = watches.get(ev.target()) {
				commands.entity(tables.0).try_trigger_target(TablesWritten);
			}
		}
	}
}

#[cfg(all(test, feature = "fs", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The tables of `store` tell of a write made by another process, here a
	/// store of its own over the same files.
	async fn tells_of(store: impl Bundle, other: TableStore) {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin, StorePlugin))
			.add_observer(|_: On<TablesWritten>, mut commands: Commands| {
				commands.write_message(AppExit::Success);
			});
		app.world_mut().spawn((store, UserTableStore));
		app.world_mut().run_async(async move |_| -> Result {
			// the watcher may start after the first write
			for count in 0.. {
				other
					.table::<table_test::NamedRow>()
					.put(table_test::NamedRow::new("ada", count))
					.await?;
				time_ext::sleep_millis(100).await;
			}
			OK
		});
		app.run_async().await.xpect_eq(AppExit::Success);
	}

	#[beet_core::test(timeout_ms = 30_000)]
	async fn json_files() {
		let dir = TempDir::new().unwrap();
		let store = FsStore::new(dir.path().clone());
		let other =
			JsonTableStore::over(BlobStore::new(store.clone())).unwrap();
		tells_of((store, JsonTableStore::default()), other).await;
	}

	#[cfg(feature = "sqlite")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_database() {
		let dir = TempDir::new().unwrap();
		let store = SqliteStore::new(dir.path().join("user.db"));
		tells_of(store.clone(), TableStore::new(store)).await;
	}
}
