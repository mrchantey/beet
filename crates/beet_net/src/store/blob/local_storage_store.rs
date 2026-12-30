#[cfg(any(doc, target_arch = "wasm32"))]
use crate::prelude::*;
use beet_core::prelude::*;

/// A store provider backed by browser localStorage.
///
/// Uses `store:<store_name>:<path>` as the localStorage key prefix.
///
/// Registered natively too, so an entry loads and is checked anywhere, its store
/// landing in a browser alone.
///
/// ## Large files
/// A file is one string under its key, so it is held whole to write or read any
/// of it: one is taken up to 3 MiB, and a longer one refused by name.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(
	all(target_arch = "wasm32", feature = "std"),
	component(on_insert = BlobStore::on_insert::<Self>)
)]
pub struct LocalStorageStore {
	/// The store name used as part of the localStorage key prefix.
	pub(super) store_name: SmolStr,
	/// Optional subfolder prefix for all keys.
	#[reflect(default)]
	pub(super) subfolder: Option<FwdPath>,
}

impl LocalStorageStore {
	/// Creates a new localStorage-backed store provider for the given store.
	pub fn new(store_name: impl Into<SmolStr>) -> Self {
		Self {
			store_name: store_name.into(),
			subfolder: None,
		}
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}
}
