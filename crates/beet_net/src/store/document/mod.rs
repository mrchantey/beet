//! Documents: one tree of paths read and written alike whatever backs each
//! folder of it, see [`DocStore`].
//!
//! - [`DocStore`], what everything reads and writes documents through: `get`,
//!   `list`, `find` by an index, `set`, `remove`, `edit` and an atomic
//!   `apply`, each answering a [`LoadedDocument`]
//! - [`DocProvider`], what backs a folder of one: [`TableDocStore`] over any
//!   table store, a row a document
//! - [`DocBlobs`], where a component too large for its row goes
//! - [`DocRequest`], the one question every read and write asks, of who may
//!   do what to which document
//!
//! A folder with a store of its own ([`DocStore::with_folder`]) is reached
//! through its parent's, so a caller gives a path and never learns what backs
//! it. What a backing cannot do is a [`Capability`] it lacks, refused by name
//! where a caller needs it.
mod doc_blobs;
mod doc_key;
mod doc_provider;
mod doc_request;
mod doc_store;
#[cfg(test)]
pub(crate) mod doc_test;
mod table_doc_store;
pub use doc_blobs::*;
pub(crate) use doc_key::*;
pub use doc_provider::*;
pub use doc_request::*;
pub use doc_store::*;
pub use table_doc_store::*;
