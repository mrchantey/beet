//! The vocabulary a package is compiled in: what an author declares, what the
//! compiler hoists, and the components beet's records are made of.
//!
//! A package is a directory whose entry document declares [`Package`]; a
//! *branch* is its files ([`Files`], keyed by path), and compiling one turns
//! each document into a scene and writes a package record pointing at them.
//! The records themselves (branch, package, release, scene, home) are here
//! too, so a store reading a package off a PDS needs no toolchain; the
//! compiler and the loader are `beet_scene`'s. This is what every plugin
//! declares with, so a leaf crate contributes to a record without linking the
//! toolchain:
//!
//! - [`SceneMeta`], type data a component carries to contribute to the
//!   record beside its scene, seeing one document; [`PackageMeta`], to the
//!   package record, seeing the whole branch
//! - [`Package`] and its children [`Export`], [`Dependency`], [`Import`] and
//!   [`Runtime`], hoisted into [`Exports`], [`Dependencies`] and
//!   [`ExportRuntimes`], a dependency pinned by its [`ResolvedDependency`]
//!   and read through the [`ExportedNames`] its exports give
//! - the scene meta the compiler writes, [`Imports`] and [`DocumentSchema`],
//!   hoisted from a document's field components ([`U8Field`], [`GroupField`],
//!   ..) (and [`RequireCfg`]'s union), and the use
//!   site's [`LoadRoot`] and [`Preload`]
//! - the package meta, [`Branch`], [`SourceBranch`], [`EntryDocument`],
//!   [`Files`], [`Scenes`], [`LoadSets`] and [`Edits`]
//! - the record family, [`BranchRecord`], [`PackageRecord`],
//!   [`ReleaseRecord`], [`SceneRecord`], [`EntityRecord`] and [`HomeRecord`]
//! - [`PackageIgnore`], what an entry's package listing leaves out
//! - [`Home`], an account's home package by name
//! - the names, [`PackageName`], [`BranchName`], [`RuntimeName`], [`PackageKey`] and
//!   [`PackageAddress`], versions being beet's one [`Version`] and
//!   [`VersionReq`]
mod branch;
mod field_fold;
mod home;
mod names;
#[allow(clippy::module_inception)]
mod package;
mod package_ignore;
mod records;
mod scene_meta;
mod scenes;
pub use branch::*;
pub use home::*;
pub use names::*;
pub use package::*;
pub use package_ignore::*;
pub use records::*;
pub use scene_meta::*;
pub use scenes::*;
