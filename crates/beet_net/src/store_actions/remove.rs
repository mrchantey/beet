use crate::prelude::*;
use beet_core::prelude::*;

/// The props for removing a blob from a store.
#[derive(Debug, Clone, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RemoveBlobProps {
	/// Path to the blob to remove.
	pub path: FwdPath,
}

/// Remove a blob from the nearest ancestor [`BlobStore`].
///
/// Emits a `Removed` [`BlobEvent`] on success, covering the wasm same-tab gap
/// and giving s3 reactivity that no external watcher provides.
#[action]
#[derive(Component, Reflect)]
pub async fn RemoveBlob(cx: ActionContext<RemoveBlobProps>) -> Result<()> {
	let store = cx
		.caller
		.with_state::<AncestorQuery<&BlobStore>, _>(|entity, query| {
			query.get(entity).cloned()
		})
		.await??;
	store.remove(&cx.input.path).await?;
	cx.caller
		.world()
		.trigger(BlobEvent::new(store, cx.input.path, BlobEventKind::Removed))
		.await;
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	async fn removes_existing_blob() {
		let store = BlobStore::temp();
		let path = fwd_path!("file.txt");
		store.insert(&path, "hello").await.unwrap();
		store.exists(&path).await.unwrap().xpect_true();
		store.remove(&path).await.unwrap();
		store.exists(&path).await.unwrap().xpect_false();
	}
}
