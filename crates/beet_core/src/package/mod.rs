//! The vocabulary a package is compiled in: what an author declares, what the
//! compiler hoists, and the components beet's records are made of.
//!
//! A package is a folder whose entry document declares [`Package`]; a
//! *branch* is its files, a tree of [`FolderRecord`]s, and compiling one
//! turns each document into a scene and writes a package record naming a tree
//! of its own, each document's scene beside its file.
//! The records themselves (branch, package, release, scene, home) are here
//! too, so a store reading a package off a PDS needs no toolchain; the
//! compiler and the loader are `beet_scene`'s. This is what every plugin
//! declares with, so a leaf crate contributes to a record without linking the
//! toolchain:
//!
//! - [`SceneMeta`], type data a component carries to contribute to the
//!   record beside its scene, seeing one document; [`PackageMeta`], to the
//!   package record, seeing the whole branch and each dependency's record
//!   ([`DependencyDocument`])
//! - [`Package`] and its children [`Export`], [`Dependency`], [`Import`] and
//!   [`Runtime`], hoisted into [`Exports`], [`Dependencies`] and
//!   [`ExportRuntimes`], a dependency pinned by its [`ResolvedDependency`]
//!   and read through the [`ExportedNames`] its exports give
//! - what a package runs as: [`EntryRuntimes`], the runtime its entry runs
//!   on per [`Platform`], a page's [`BootPolicy`], hoisted as
//!   [`RuntimeNeed`] from the types that declare [`NeedsRuntime`], and the
//!   store a tab keeps its user's records in, [`EntryUserStore`]
//! - the scene meta the compiler writes, [`Imports`] and what an instance
//!   may pass, [`DocumentSchema`], hoisted from a document's field components
//!   ([`U8Field`], [`GroupField`], ..), and [`Slots`], from its
//!   [`SlotTarget`]s (and [`RequireCfg`]'s union), and the instance
//!   site's [`LoadRoot`] and [`Preload`]
//! - the package meta, [`Branch`], [`SourceBranch`], [`SourceCommit`], [`EntryDocument`],
//!   [`RootFolder`], [`EntryRuntimes`], [`EntryUserStore`] and [`TypeSchemas`], what a binary must reflect alike to read the scenes
//! - a fact depending on everything a document renders, [`RenderFold`], ie
//!   the params a page reads
//! - the shapes a package names by def id, [`SchemaDefs`]: each it offers
//!   others, a [`SchemaDef`], and each it reads of a published lexicon
//! - the tree of a package's files, [`FolderRecord`], one folder or a part
//!   of a large one, keyed by content, a [`Folder`] whole, and the
//!   [`FileIndex`] a reader keeps of the tree by path
//! - the record family, [`BranchRecord`], [`PackageRecord`],
//!   [`ReleaseRecord`], [`SceneRecord`], [`EntityRecord`] and [`HomeRecord`],
//!   and [`PatchRecord`], one stored edit to a scene, a branch's copied
//!   onto its package record as [`KeptPatches`]
//! - a document as a store keeps one, [`DocumentRecord`], its largest
//!   components [`Spilled`] to blobs, and as code reads it,
//!   [`LoadedDocument`]
//! - [`PackageIgnore`], what an entry's package listing leaves out, and
//!   [`DerivedFolders`], the folders its derivations write into
//!   ([`DerivedOutput`]), which every listing holds however the
//!   workspace's `.gitignore` leaves them out,
//!   and the [`MissingDerivedFiles`] a compile found named but not made yet,
//!   and the [`CompileWarnings`] it compiled anyway
//! - [`PackageDrafts`], whether a release holds the documents its author is
//!   still writing
//! - [`AutomergeFiles`], the structured files its branch holds as Automerge
//!   documents, which merge
//! - [`Collection`], named state the entry declares, hoisted as
//!   [`Collections`] with each collection's [`Grants`], its seed and its
//!   lexicon, or the [`Permission`]s one of the user's requests; a package
//!   collection's six [`RecordVerb`]s, a change to one of its records as its client
//!   sends it ([`RecordOp`]), from a [`Caller`], and the [`GrantRefusal`] of a
//!   verb its grants do not give the caller; and a [`LabelRow`], what one
//!   declared to label another holds
//! - [`BackupRecord`], the copy of a folder kept in a store of its own
//!   ([`BackupOf`])
//! - [`Background`], why the package works for a user while their devices are
//!   off
//! - [`AuthorizationRecord`], the permissions the user authorized a
//!   package, kept in their home
//! - [`Home`], an account's home package by name
//! - [`UpstreamRecord`], the package the user's space for someone else's package
//!   follows, which names that space
//! - beet's own lexicons, [`LexiconSet::beet`], a downstream crate's typed
//!   tables among them, and [`SceneLink`], the
//!   pointer a standard site document carries to its post's scene record
//! - the names, [`PackageName`], [`BranchName`], [`RuntimeName`], [`PackageKey`] and
//!   [`PackageAddress`], versions being beet's one [`Version`] and
//!   [`VersionReq`]
// the names alone build without serde, since a store uri and the schema
// registry name a package in every build; what a record is made of needs it
#[cfg(feature = "serde")]
mod active_runtime;
#[cfg(feature = "serde")]
mod authorization;
#[cfg(feature = "serde")]
mod automerge_files;
#[cfg(feature = "serde")]
mod background;
#[cfg(feature = "serde")]
mod backup;
#[cfg(feature = "serde")]
mod branch;
#[cfg(feature = "serde")]
mod collection;
#[cfg(feature = "serde")]
mod compile_warnings;
#[cfg(feature = "serde")]
mod derived_folders;
#[cfg(feature = "serde")]
mod document;
#[cfg(feature = "serde")]
mod entry_user_store;
#[cfg(feature = "serde")]
mod field_fold;
#[cfg(feature = "serde")]
mod folder;
#[cfg(feature = "serde")]
mod home;
#[cfg(feature = "serde")]
mod kept_patches;
#[cfg(feature = "serde")]
mod label_row;
#[cfg(feature = "serde")]
mod lexicons;
#[cfg(feature = "serde")]
mod moved;
mod names;
#[cfg(feature = "serde")]
#[allow(clippy::module_inception)]
mod package;
mod package_copy;
#[cfg(feature = "serde")]
mod package_drafts;
#[cfg(feature = "serde")]
mod package_ignore;
mod package_member;
mod paint_fields;
#[cfg(feature = "serde")]
mod patch;
#[cfg(feature = "serde")]
mod permission;
#[cfg(feature = "serde")]
mod record_verb;
#[cfg(feature = "serde")]
mod records;
#[cfg(feature = "serde")]
mod render_fold;
#[cfg(feature = "serde")]
mod runtime;
#[cfg(feature = "serde")]
mod scene_meta;
#[cfg(feature = "serde")]
mod scenes;
#[cfg(feature = "serde")]
mod schema_def;
#[cfg(feature = "serde")]
mod slots;
#[cfg(feature = "serde")]
mod type_schemas;
#[cfg(feature = "serde")]
mod upstream;
#[cfg(feature = "serde")]
pub use active_runtime::*;
#[cfg(feature = "serde")]
pub use authorization::*;
#[cfg(feature = "serde")]
pub use automerge_files::*;
#[cfg(feature = "serde")]
pub use background::*;
#[cfg(feature = "serde")]
pub use backup::*;
#[cfg(feature = "serde")]
pub use branch::*;
#[cfg(feature = "serde")]
pub use collection::*;
#[cfg(feature = "serde")]
pub use compile_warnings::*;
#[cfg(feature = "serde")]
pub use derived_folders::*;
#[cfg(feature = "serde")]
pub use document::*;
#[cfg(feature = "serde")]
pub use entry_user_store::*;
#[cfg(feature = "serde")]
pub use folder::*;
#[cfg(feature = "serde")]
pub use home::*;
#[cfg(feature = "serde")]
pub use kept_patches::*;
#[cfg(feature = "serde")]
pub use label_row::*;
#[cfg(feature = "serde")]
pub use moved::*;
pub use names::*;
#[cfg(feature = "serde")]
pub use package::*;
pub use package_copy::*;
#[cfg(feature = "serde")]
pub use package_drafts::*;
#[cfg(feature = "serde")]
pub use package_ignore::*;
pub use package_member::*;
pub use paint_fields::*;
#[cfg(feature = "serde")]
pub use patch::*;
#[cfg(feature = "serde")]
pub use permission::*;
#[cfg(feature = "serde")]
pub use record_verb::*;
#[cfg(feature = "serde")]
pub use records::*;
#[cfg(feature = "serde")]
pub use render_fold::*;
#[cfg(feature = "serde")]
pub use runtime::*;
#[cfg(feature = "serde")]
pub use scene_meta::*;
#[cfg(feature = "serde")]
pub use scenes::*;
#[cfg(feature = "serde")]
pub use schema_def::*;
#[cfg(feature = "serde")]
pub use slots::*;
#[cfg(feature = "serde")]
pub use type_schemas::*;
#[cfg(feature = "serde")]
pub use upstream::*;
