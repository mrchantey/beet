#[cfg(any(doc, target_arch = "wasm32"))]
use crate::prelude::*;
use beet_core::prelude::*;

/// A store provider backed by browser IndexedDB.
///
/// Suited to large binary payloads (ie ML model weights) that exceed the
/// per-origin `localStorage` quota. Each store uses a dedicated database
/// with a single object store keyed by [`FwdPath`] strings, opened as
/// [`IndexedDbProtocol`] says: under its lock, one connection per database
/// for this runtime.
///
/// Registered natively too, so an entry loads and is checked anywhere, its store
/// landing in a browser alone.
///
/// ## Large files
/// A file is one value under its key, so it is held whole to write or read any
/// of it: one is taken up to 128 MiB, and a longer one refused by name.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(
	all(target_arch = "wasm32", feature = "std"),
	component(on_insert = BlobStore::on_insert::<Self>)
)]
pub struct IndexedDbStore {
	/// The IndexedDB database name.
	pub db_name: SmolStr,
	/// Optional subfolder prefix for all keys.
	#[reflect(default)]
	pub subfolder: Option<FwdPath>,
}

impl IndexedDbStore {
	/// Creates a new IndexedDB-backed store provider.
	pub fn new(db_name: impl Into<SmolStr>) -> Self {
		Self {
			db_name: db_name.into(),
			subfolder: None,
		}
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}
}
