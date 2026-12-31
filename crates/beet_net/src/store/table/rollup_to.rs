//! [`RollupTo`]: tables kept in a bucket, as a document declares them.
use crate::prelude::*;
use beet_core::prelude::*;

/// The bucket a table store's partitions are kept in ([`TableRollup`]),
/// spread on the store's own declaration:
///
/// ```bsx
/// <FsStore bx:ref="backups" path="/mnt/elsewhere/backups"/>
/// <SqliteStore path="accounts.db" {RollupTo($entity:backups)}/>
/// ```
///
/// A bucket on the machine whose loss it is for keeps nothing, so a real one
/// is elsewhere, ie an `<S3Store/>` or a `<R2BucketBlock/>`. Beside a
/// [`DurableObjectStore`] each partition is kept by whatever hosts it: this
/// process natively, and in a Worker its object, which reaches the bucket
/// through the declaration's [`R2Binding`].
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
#[component(on_insert = RollupTo::on_insert)]
pub struct RollupTo(#[entities] pub Entity);

/// How the table store an entity declares lands on it, kept there so a
/// [`RollupTo`] written after the declaration lands it again, in its bucket.
#[derive(Clone, Copy, Component)]
pub(crate) struct TableLanding(pub fn(&mut EntityWorldMut));

impl TableLanding {
	/// Land the store of `entity`, from its declaration's own hook.
	pub fn queue(self, world: &mut DeferredWorld, entity: Entity) {
		world.commands().entity(entity).queue_silenced(
			move |mut entity: EntityWorldMut| {
				entity.insert(self);
				self.0(&mut entity);
			},
		);
	}
}

impl RollupTo {
	/// Land the store again where its declaration came first, as a document
	/// writes an entity's components one at a time: nothing is left holding
	/// tables kept nowhere, nor waking what is in them.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		world.commands().entity(cx.entity).queue_silenced(
			|mut entity: EntityWorldMut| {
				if let Some(landing) = entity.get::<TableLanding>().copied() {
					entity
						.remove::<(TableStore, PartitionClock, PartitionChanges)>(
						);
					landing.0(&mut entity);
				}
			},
		);
	}

	/// Hand `entity`, a table store's declaration, to `land` with the bucket
	/// its spread names, once that has landed, and at once with none where it
	/// names none.
	pub(crate) fn resolve(
		entity: &mut EntityWorldMut,
		land: impl 'static
		+ Send
		+ FnOnce(&mut EntityWorldMut, Option<BlobStore>) -> Result,
	) {
		let bucket = match entity.get::<Self>() {
			None => None,
			Some(Self(target)) => {
				let target = *target;
				match entity.world().get::<BlobStore>(target).cloned() {
					Some(bucket) => Some(bucket),
					None => {
						entity.run_async(async move |entity| -> Result {
							let bucket = StoreRef::resolve::<BlobStore>(
								&entity.world(),
								target,
							)
							.await?;
							entity
								.with(move |mut entity| {
									land(&mut entity, bucket.xsome())
								})
								.await?
						});
						return;
					}
				}
			}
		};
		if let Err(err) = land(entity, bucket) {
			entity.world_scope(|world| {
				world.handle_command_error::<TableStore>(err)
			});
		}
	}

	/// `tables` kept in `bucket`, where there is one.
	pub(crate) fn wrap(
		tables: TableStore,
		bucket: Option<BlobStore>,
	) -> Result<TableStore> {
		let Some(bucket) = bucket else {
			return tables.xok();
		};
		cfg_if! {
			if #[cfg(feature = "std")] {
				TableRollup::new(tables, bucket)?.store().xok()
			} else {
				bevybail!(
					"`{}` cannot be kept in `{}`: shipping what changes needs \
					 the `std` feature",
					tables.describe(),
					bucket.describe()
				)
			}
		}
	}
}

#[cfg(all(test, feature = "sqlite", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use table_test::NamedRow;

	/// The tables the declaration `bundle` lands, kept in `bucket`, whichever
	/// of the two is declared first, and whether its spread is written with
	/// it or after, as a document does.
	async fn declared(
		bundle: impl Bundle,
		bucket: BlobStore,
		bucket_first: bool,
	) -> TableStore {
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let backups = world.spawn_empty().id();
		if bucket_first {
			world.entity_mut(backups).insert(bucket.clone());
		}
		let tables = world.spawn(bundle).id();
		world.flush();
		world.entity_mut(tables).insert(RollupTo(backups));
		world.flush();
		if !bucket_first {
			world.entity_mut(backups).insert(bucket);
		}
		world
			.run_async_then(async move |world| {
				TableStore::declared(&world, tables, "a test").await
			})
			.await
			.unwrap()
	}

	/// A declared store's partitions are restored from its bucket by the next
	/// machine, a [`SqliteStore`]'s and a hosted partition's alike.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn keeps_a_declared_store() {
		let dir = TempDir::new_ws().unwrap();
		let sqlite = |name: &str| SqliteStore::new(dir.path().join(name));
		let object = |name: &str| {
			DurableObjectStore::new("TABLES").with_dir(dir.path().join(name))
		};
		let bucket = BlobStore::temp();
		let store = declared(sqlite("first.db"), bucket.clone(), true).await;
		let ada = store.partition("ada").unwrap().table::<NamedRow>();
		ada.put(NamedRow::new("one", 1)).await.unwrap();
		ada.store().kept().await.unwrap();
		// a machine hosting the partitions as objects would
		let store = declared(object("second"), bucket.clone(), false).await;
		let ada = store.partition("ada").unwrap().table::<NamedRow>();
		ada.get("one").await.unwrap().unwrap().value.xpect_eq(1);
		ada.put(NamedRow::new("two", 2)).await.unwrap();
		ada.store().kept().await.unwrap();
		ada.store().compact().await.unwrap();
		let store = declared(sqlite("third.db"), bucket, false).await;
		store
			.partition("ada")
			.unwrap()
			.table::<NamedRow>()
			.get_all()
			.await
			.unwrap()
			.len()
			.xpect_eq(2);
	}
}
