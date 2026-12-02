//! An asset read from a store rather than the asset server's directory.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Fills a reserved asset [`Handle`] from the store its entity resolves: the
/// target of a sibling [`StoreRef`], else the nearest ancestor [`BlobStore`],
/// the package store.
///
/// A load spawned during a template build parks the template's [`Ready`]
/// until the asset lands, so a load verb never runs ahead of it; a failed load
/// reports through the world's error handler and releases the park.
///
/// ```ignore
/// let handle = berts.reserve_handle();
/// (BertHandle(handle.clone()), StoreAsset::on_spawn(handle, Bert::loader("minilm")))
/// ```
pub struct StoreAsset;

impl StoreAsset {
	/// An [`OnSpawn`] loading `handle`'s asset through `load` from the store
	/// the spawned entity resolves.
	pub fn on_spawn<A, Func, Fut>(handle: Handle<A>, load: Func) -> OnSpawn
	where
		A: Asset,
		Func: 'static + Send + Sync + FnOnce(BlobStore) -> Fut,
		Fut: 'static + Future<Output = Result<A>>,
	{
		OnSpawn::new(move |entity: &mut EntityWorldMut| {
			let id = entity.id();
			let guard = entity.world_scope(|world| {
				world
					.get_resource::<TemplateBuildRoot>()
					.map(|root| **root)
					.map(|root| {
						TemplatePending::park_on(
							world,
							root,
							PendingKind::Passive,
							format!("store asset on {id}"),
						)
					})
			});
			entity.run_async_local(
				async move |entity: AsyncEntity| -> Result {
					let asset = load(Self::store(&entity).await?).await?;
					entity
						.world()
						.with(move |world: &mut World| -> Result {
							world
								.resource_mut::<Assets<A>>()
								.insert(&handle, asset)?;
							// the asset has landed, so `Ready` may resolve
							drop(guard);
							Ok(())
						})
						.await
				},
			);
		})
	}

	/// The store `entity` reads from: its [`StoreRef`]'s, else its nearest
	/// ancestor's.
	async fn store(entity: &AsyncEntity) -> Result<BlobStore> {
		match entity.get(|store_ref: &StoreRef| store_ref.store()).await {
			Ok(target) => {
				StoreRef::resolve::<BlobStore>(&entity.world(), target).await
			}
			Err(_) => entity.get_in_ancestors_cloned::<BlobStore>().await,
		}
	}
}
