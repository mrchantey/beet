//! [`ExampleStore`]: the stores an acceptance suite boots an on-disk example
//! from.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The stores an acceptance suite boots an on-disk example from.
///
/// An example that writes (a `<DocumentBlob>`'s state, a scene editor's edit
/// into the compiled form) writes beside its sources, so a suite over its
/// on-disk directory would read what a real session left behind and rewrite
/// it. [`seeded`](Self::seeded) copies the entry and the documents it names
/// into memory instead, keeping every case a first boot over the authored
/// files alone.
pub struct ExampleStore;

impl ExampleStore {
	/// The files at `paths` within the workspace-relative `dir`, copied off
	/// disk into an in-memory store, symlinked files
	/// (`examples/ui/runtime/beet-ui.wasm`) included.
	pub async fn seeded(dir: &str, paths: &[&str]) -> BlobStore {
		let disk = Self::disk(dir);
		let store = BlobStore::temp();
		for path in paths {
			let path = FwdPath::new(*path).unwrap();
			let bytes = disk.get(&path).await.unwrap();
			store.insert(&path, bytes).await.unwrap();
		}
		store
	}

	/// The on-disk example at the workspace-relative `dir`, served as it
	/// stands: for an entry that writes nothing beside its sources.
	pub fn disk(dir: &str) -> BlobStore {
		BlobStore::new(FsStore::new(AbsPath::new_workspace_rel(dir).unwrap()))
	}

	/// The document at `path` in `store`, read schema-free so a row schema
	/// the data names, by name or by document, defers to a wildcard, while a
	/// schema document's own declaration resolves through the intrinsic
	/// meta-schema.
	pub async fn document(store: &BlobStore, path: &str) -> TypedDocument {
		let registry = SchemaRegistry::default();
		store
			.get_document(
				SchemaResolver::default()
					.with_schemas(&registry)
					.deferring_documents(),
				&FwdPath::new(path).unwrap(),
			)
			.await
			.unwrap()
	}
}
