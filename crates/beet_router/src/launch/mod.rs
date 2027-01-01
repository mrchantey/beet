//! Making a binary a beet runtime: find an entry document, build it, and let the
//! loaded tree run itself.
//!
//! Split from the capabilities a binary links, which is the other half and is
//! the binary's own business. [`entry_build`] is the target-agnostic core
//! (resolve a store, read its sources, build them into a root); [`LaunchPlugin`]
//! is the `Startup` system that drives it for a running runtime, and
//! [`FetchWorld`] the world a fetch host builds once and drives a request at
//! a time, and [`PackageRepo`] the repo a runtime booted from records
//! publishes to the tabs its pages boot. [`ServeHandles`] loads another
//! account's home package the same way, at `/@<handle>`, and `CopyServer` serves
//! each copy somebody makes of a package it offers. A binary composes
//! this with its chosen capability plugins.
#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
mod copy_server;
#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
pub use copy_server::*;
pub mod entry_build;
pub use entry_build::EntryLink;
pub use entry_build::EntrySource;
pub use entry_build::NoEntryFound;
pub use entry_build::ResolvedEntry;
#[cfg(feature = "std")]
mod fetch_world;
#[cfg(all(any(test, feature = "testing"), feature = "compile"))]
pub use entry_build::test_package;
#[cfg(feature = "std")]
pub use fetch_world::*;
mod launch_app;
pub use launch_app::*;
mod launch_plugin;
#[cfg(all(test, feature = "compile", not(target_arch = "wasm32")))]
pub(crate) mod test_server;
pub use launch_plugin::*;
mod package_repo;
pub use package_repo::*;
mod serve_handles;
pub use serve_handles::*;
mod welcome;
pub use welcome::*;
