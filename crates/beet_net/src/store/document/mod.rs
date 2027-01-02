//! Documents: one tree of paths, reached alike whatever backs each folder of
//! it, see [`DocStore`].
//!
//! - [`DocStore`], what everything reads and writes documents through: `get`,
//!   `list`, `find` by an index, `set`, `remove`, `edit` and an atomic
//!   `apply`, each answering a [`LoadedDocument`]
//! - [`DocProvider`], what backs a folder of one: [`TableDocStore`] over any
//!   table store, a row a document, and [`PackageDocStore`] over what a
//!   package compiled to
//! - [`UnreadDocument`], the one of a list that does not read, which refuses
//!   the whole of it
//! - [`DocFolder`], an entry's word for which store backs a folder, and
//!   [`DocStoreQuery`], the documents an entity's package has
//! - [`FolderBackup`], a folder kept in its package's space every so often,
//!   and [`BackupVerbs`], an operator's verbs over it
//! - [`BackupReaders`], who would read that backup, held to who the folder
//!   says reads it
//! - [`DocIndexes`], the indexes a component asks of the folders holding it
//! - [`DocBlobs`], where a component too large for its row goes
//! - [`DocRequest`], the one question every read and write asks, of who may
//!   do what to which document
//! - [`DocSeed`], what the package authors beneath a folder with a store of
//!   its own, copied there once
//!
//! A folder with a store of its own ([`DocStore::with_folder`]) is reached
//! through its parent's, so a caller gives a path and never learns what backs
//! it. What a table store cannot do is a [`Capability`] it lacks, refused by
//! name where a caller needs it. What a package compiled to is only read, and
//! found by no index: a folder written to as the package runs is given a store
//! of its own.
#[cfg(feature = "std")]
mod backup_readers;
mod doc_blobs;
#[cfg(feature = "std")]
mod doc_folder;
#[cfg(feature = "std")]
mod doc_index;
mod doc_key;
mod doc_provider;
mod doc_readers;
mod doc_request;
mod doc_seed;
mod doc_store;
#[cfg(test)]
pub(crate) mod doc_test;
#[cfg(all(feature = "std", feature = "sqlite"))]
mod folder_backup;
#[cfg(feature = "dag_cbor")]
mod package_doc_store;
mod table_doc_store;
mod unread_document;
#[cfg(feature = "std")]
pub use backup_readers::*;
pub use doc_blobs::*;
#[cfg(feature = "std")]
pub use doc_folder::*;
#[cfg(feature = "std")]
pub use doc_index::*;
pub(crate) use doc_key::*;
pub use doc_provider::*;
pub use doc_readers::*;
pub use doc_request::*;
pub use doc_seed::*;
pub use doc_store::*;
#[cfg(all(feature = "std", feature = "sqlite"))]
pub use folder_backup::*;
#[cfg(feature = "dag_cbor")]
pub use package_doc_store::*;
pub use table_doc_store::*;
pub use unread_document::*;
