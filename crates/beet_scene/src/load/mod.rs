//! Loading a package and linking what it uses: a runtime runs from records
//! alone.
//!
//! A runtime is given a scoped [`Pds`](beet_net::prelude::Pds) and a package
//! name and nothing else. [`PackageLoader`] reads the package record of a
//! branch from the package's space with the patches its author keeps on it,
//! or a release from the public repo, the same code for both, and verifies
//! it; [`LinkedPackage`] lands it on the
//! tree's root, and every [`Instance`] beneath binds to its scene by path
//! through the package's [`FileIndex`]. A load set is fetched in one round trip,
//! its requirement checked before any body is, through a [`BlobCache`] that
//! never invalidates, since a cid names its content.
//!
//! ```mermaid
//! flowchart TD
//!     pds[a scoped Pds and a package name] --> read[the package record or release, verified]
//!     read --> tree[its tree of folders, each checked against its cid]
//!     tree --> require[the entry's load set: its requirement checked]
//!     require --> fetch[every scene and blob not held, fetched in parallel through the cache]
//!     fetch --> hold[each scene held as a prefab, by path and cid]
//!     hold --> activate[the entry activated onto its root]
//!     activate --> link[each Instance bound by path, a lazy one loading its own set]
//!     link --> ready[Ready]
//! ```
//!
//! Scenes stay held for the next reader up to [`SceneMemory`], past which those
//! asked for longest ago are let go and loaded again when next read.
//!
//! [`SceneMemory`]: crate::prelude::SceneMemory
//! [`BlobCache`]: beet_net::prelude::BlobCache
#[cfg(feature = "records")]
mod account_identities;
#[cfg(feature = "records")]
mod account_tables;
mod compiled_entries;
#[cfg(feature = "records")]
mod device_tables;
mod draft_documents;
#[cfg(feature = "records")]
mod home_sync;
mod linked_package;
mod package_loader;
#[cfg(feature = "json")]
mod package_moves;
mod package_space;
#[cfg(feature = "records")]
mod package_space_store;
mod package_watch;
mod patched_scenes;
#[cfg(feature = "records")]
mod runtime_follower;
mod scene_edits;
mod scene_set;
#[cfg(all(feature = "compile", feature = "std"))]
mod served_packages;
#[cfg(feature = "records")]
mod session_bringer;
mod user_request;
#[cfg(feature = "records")]
pub(crate) use account_identities::*;
#[cfg(feature = "records")]
pub use account_tables::*;
pub use compiled_entries::*;
#[cfg(feature = "records")]
pub(crate) use device_tables::*;
pub use draft_documents::*;
#[cfg(feature = "records")]
pub use home_sync::*;
pub use linked_package::*;
pub use package_loader::*;
#[cfg(feature = "json")]
pub use package_moves::*;
pub use package_space::*;
#[cfg(feature = "records")]
pub use package_space_store::*;
pub use package_watch::*;
pub(crate) use patched_scenes::*;
#[cfg(feature = "records")]
pub use runtime_follower::*;
pub use scene_edits::*;
pub(crate) use scene_set::*;
#[cfg(all(feature = "compile", feature = "std"))]
pub use served_packages::*;
#[cfg(feature = "records")]
pub(crate) use session_bringer::*;
pub use user_request::*;
