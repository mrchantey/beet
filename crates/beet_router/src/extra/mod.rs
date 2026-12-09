//! Runtime-level router features built on the core routing primitives.
//!
//! Unlike the generic middleware and dispatch in [`router`](crate::router),
//! these are opinionated, ready-made building blocks: the runtime's status and
//! the analytics routes, each opted into where it is declared, and
//! [`Router::with_defaults`]'s standard middleware.

// the shared static-host serve rules (`serve_blob`) for a [`BlobStore`], used by
// the std `ServeBlobs`.
#[cfg(feature = "std")]
mod blob_store;
#[cfg(feature = "std")]
pub(crate) use blob_store::*;
// the standard blob-store agent toolset + a markup store mount, composing
// `exchange_route` with beet_net's blob-store actions.
#[cfg(feature = "std")]
mod store_toolset;
#[cfg(feature = "std")]
pub use store_toolset::*;

// std: the analytics emitters build beet_net's `AnalyticsEvent` (serde, via std);
// only the beacon route's json-body parsing needs `json`, gated inside.
#[cfg(feature = "std")]
mod analytics;
#[cfg(feature = "std")]
pub use analytics::*;

// std-only: the `/status` route, a page for a person and json for a probe,
// rendered through beet_ui.
#[cfg(feature = "std")]
mod status;
#[cfg(feature = "std")]
pub use status::*;
// the router's standard middleware, available on std and no_std
mod default_router;
