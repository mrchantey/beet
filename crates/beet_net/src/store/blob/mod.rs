//! Blobs: bytes at paths, see [`BlobStore`]. A blob store holds bytes and a
//! table store rows, and neither implies the other: each is declared.
// no_std core: the BlobStore handle, provider trait, in-memory store, and the
// reactive/handle wrappers. The concrete backends below are std-only.
mod blob;
mod blob_event;
mod blob_provider;
mod blob_source;
mod blob_store;
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
mod file_digests;
mod known_blob_refs;
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
mod own_writes;
// the store-agnostic mirror, over the provider trait's `list_stats`.
mod blob_sync;
// two blob stores compared object for object, read only
mod blob_verify;
mod in_memory_blob_store;
// a device's editable replica of an upstream store: pure composition, so it
// rides the core.
mod store_path;
mod store_replica;
// a store counting the operations made on it, for tests bounding work by calls
#[cfg(any(test, feature = "testing"))]
mod counting_blob_store;
pub use blob::*;
pub use blob_event::*;
pub use blob_provider::*;
pub use blob_source::*;
pub use blob_store::*;
pub use blob_sync::*;
pub use blob_verify::*;
#[cfg(any(test, feature = "testing"))]
pub use counting_blob_store::*;
pub use known_blob_refs::*;
// the suite every provider passes, a board's among them
#[cfg(any(test, feature = "testing", feature = "testing_embedded"))]
pub mod store_test;
pub use in_memory_blob_store::*;
pub use store_path::*;
pub use store_replica::*;

// the http-served store: its listing endpoint answers json.
#[cfg(all(feature = "std", feature = "json"))]
mod http_store;
#[cfg(all(feature = "std", feature = "json"))]
pub use http_store::*;
// several objects of a folder in one body, the store protocol's folder
// `PUT`
#[cfg(feature = "json")]
mod store_batch;
#[cfg(feature = "json")]
pub use store_batch::*;
// a local `wrangler dev`'s R2 bucket, through its json explorer api.
#[cfg(all(feature = "std", feature = "json"))]
mod r2_local_store;
#[cfg(all(feature = "std", feature = "json"))]
pub use r2_local_store::*;
// one sync between any two stores, by uri or by declaration.
#[cfg(feature = "std")]
mod store_sync;
#[cfg(feature = "std")]
pub use store_sync::*;
// the `WatchDir` registration component (any `std` target) and the notify-based
// directory watcher backing it. The watcher itself is native+fs only for now (deno
// directory watching is unimplemented), so a wasm `FsStore` works without live
// reload; the `WatchDir` component is inert there. A future wasm watcher slots into
// this same seam (see `StorePlugin`).
#[cfg(feature = "std")]
mod fs_blob_watchers;
#[cfg(feature = "std")]
mod fs_store;
#[cfg(feature = "std")]
pub use fs_blob_watchers::*;
#[cfg(feature = "std")]
pub use fs_store::*;
// how every opener of a beet IndexedDB database opens it, on every target so
// a server can hand the service worker its JS form
#[cfg(feature = "std")]
mod indexed_db_protocol;
#[cfg(feature = "std")]
pub use indexed_db_protocol::*;
// the browser stores: each declared on every target so an entry naming one
// loads anywhere, its backend in a browser alone, over the `std` store surface
// (`BlobEventBus`, the send_wrapper/async-channel bridge, and the base64 blob
// encoding).
#[cfg(all(target_arch = "wasm32", feature = "std"))]
mod indexed_db_backend;
#[cfg(feature = "std")]
mod indexed_db_store;
#[cfg(all(target_arch = "wasm32", feature = "std"))]
mod local_storage_backend;
#[cfg(feature = "std")]
mod local_storage_store;
#[cfg(feature = "std")]
pub use indexed_db_store::*;
#[cfg(all(target_arch = "wasm32", feature = "std"))]
pub(crate) use local_storage_backend::*;
#[cfg(feature = "std")]
pub use local_storage_store::*;
// the Worker binding an R2 bucket is read through, inert but in a Worker
mod r2_binding;
pub use r2_binding::*;
// a Worker's store over that binding, declared natively too, its backend in a
// Worker alone
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
mod r2_workers_backend;
#[cfg(any(
	all(target_arch = "wasm32", feature = "cloudflare"),
	all(not(target_arch = "wasm32"), feature = "std")
))]
mod r2_workers_store;
#[cfg(any(
	all(target_arch = "wasm32", feature = "cloudflare"),
	all(not(target_arch = "wasm32"), feature = "std")
))]
pub use r2_workers_store::*;
// a bucket answering S3's protocol, for tests of the store below
#[cfg(all(feature = "aws", any(test, feature = "testing")))]
mod mock_s3;
#[cfg(all(feature = "aws", any(test, feature = "testing")))]
pub use mock_s3::*;
#[cfg(feature = "aws")]
mod s3_store;
#[cfg(feature = "aws")]
pub use s3_store::*;
#[cfg(feature = "sqlite")]
mod sqlite_blob_store;
#[cfg(feature = "sqlite")]
pub use sqlite_blob_store::*;
