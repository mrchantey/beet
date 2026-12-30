#[cfg(any(doc, target_arch = "wasm32"))]
use crate::prelude::*;
use beet_core::prelude::*;

/// A store provider backed by a Cloudflare R2 bucket through the Worker runtime's
/// R2 binding.
///
/// Unlike `S3Store`, which reaches R2 over the S3-compatible HTTP API, this
/// reads through the in-isolate binding (`env.bucket(..)`), so no credentials or
/// network round-trip to the S3 endpoint are needed: the deployed Worker streams
/// the site straight from R2.
///
/// Registered natively too, so an entry loads and is checked anywhere, its store
/// landing in a Worker alone.
///
/// ## Large files
/// A file is held whole to be written, up to 32 MiB, and a longer one refused
/// by name. It is read a part at a time.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(
	all(target_arch = "wasm32", feature = "cloudflare"),
	component(on_insert = BlobStore::on_insert::<Self>)
)]
pub struct R2WorkersStore {
	/// The R2 binding name, as declared in `wrangler.toml`.
	pub(super) binding: SmolStr,
	/// Optional subfolder prefix for all keys, absent from markup that
	/// names only the binding.
	#[reflect(default)]
	pub(super) subfolder: Option<FwdPath>,
}

impl R2WorkersStore {
	/// Creates a new R2-binding-backed store provider for the given binding name.
	pub fn new(binding: impl Into<SmolStr>) -> Self {
		Self {
			binding: binding.into(),
			subfolder: None,
		}
	}

	/// The store an `r2://` [`StoreUri`] names, erroring on any other kind: the
	/// binding is the uri's name, a `path_prefix` roots the store inside the
	/// bucket.
	pub fn from_uri(uri: &StoreUri) -> Result<Self> {
		let StoreUri::R2 { name, path_prefix } = uri else {
			bevybail!("store `{uri}` is not an r2:// binding");
		};
		match path_prefix {
			Some(path_prefix) => {
				Self::new(name.clone()).with_subfolder(path_prefix.clone())
			}
			None => Self::new(name.clone()),
		}
		.xok()
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}
}
