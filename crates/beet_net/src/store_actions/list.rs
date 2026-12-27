use crate::prelude::*;
use beet_core::prelude::*;

/// The props for listing blobs in a store subfolder.
#[derive(Debug, Clone, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ListBlobsProps {
	/// Subfolder path to list relative to the store root.
	pub path: FwdPath,
}

/// List all blobs in the given subfolder of the nearest ancestor [`BlobStore`].
///
/// Outputs a [`Vec<FwdPath>`] of blob paths relative to the given subfolder.
#[action]
#[derive(Component, Reflect)]
pub async fn ListBlobs(
	cx: ActionContext<ListBlobsProps>,
) -> Result<Vec<FwdPath>> {
	let store = cx
		.caller
		.with_state::<AncestorQuery<&BlobStore>, _>(|entity, query| {
			query.get(entity).cloned()
		})
		.await??;
	let sub = store.with_subfolder(cx.input.path);
	// gracefully return empty list if the store folder doesn't exist yet
	match sub.store_exists().await {
		Ok(true) => sub.list().await,
		_ => Ok(vec![]),
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	async fn lists_empty_subfolder() {
		let store = BlobStore::temp();
		let result = store
			.with_subfolder(fwd_path!("empty"))
			.list()
			.await
			.unwrap();
		result.xpect_eq(vec![]);
	}

	#[beet_core::test]
	async fn lists_blobs_in_subfolder() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("subfolder/a.txt"), "aaa")
			.await
			.unwrap();
		store
			.insert(&fwd_path!("subfolder/b.txt"), "bbb")
			.await
			.unwrap();
		store
			.insert(&fwd_path!("other/c.txt"), "ccc")
			.await
			.unwrap();

		let mut result = store
			.with_subfolder(fwd_path!("subfolder"))
			.list()
			.await
			.unwrap();
		result.sort();
		result.xpect_eq(vec![fwd_path!("a.txt"), fwd_path!("b.txt")]);
	}
}
