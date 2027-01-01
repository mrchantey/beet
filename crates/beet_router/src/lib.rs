#![doc = include_str!("../README.md")]
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;
// the macros name this crate `beet_router`, here as anywhere
extern crate self as beet_router;

beet_core::test_main!();

// the reusable stack-of-cards machinery (the HyperCard model): a `CardDeck`
// router plus its `CardStackPlugin`. Self-contained; the navigate/router core
// stays card-agnostic.
mod card_stack;
// the channel between a server and its clients, and a store watched through it
#[cfg(feature = "client_io")]
mod client_io;
// the no-code "type-checker": a post-build validation pass over the render tree.
// std-only, it needs the `beet_ui` `RuleSet`/`ElementQuery`.
#[cfg(feature = "std")]
mod diagnostics;
mod extra;
// finding, building and running an entry document: the half of a beet binary
// that is not its capabilities. Store-backed (`std`) and document-building
// (for the entry's body and the `BeetSceneRoot` a watched rebuild swaps).
#[cfg(feature = "std")]
pub mod launch;
mod navigate;
mod router;
// every scene-management module loads or saves a scene.
#[cfg(feature = "scene")]
mod scene_management;
#[cfg(feature = "std")]
mod scene_routes;
// panes opened from a runtime's own routes, and a page shown in one
#[cfg(feature = "workspace")]
mod workspace;
// the acceptance harness: one case driving every surface
#[cfg(feature = "testing")]
pub mod testing;

/// Exports the most commonly used items.
pub mod prelude {
	pub use crate::card_stack::*;
	#[cfg(feature = "client_io")]
	pub use crate::client_io::*;
	#[cfg(feature = "std")]
	pub use crate::diagnostics::*;
	pub use crate::extra::*;
	#[cfg(feature = "std")]
	pub use crate::launch::entry_build;
	#[cfg(feature = "std")]
	pub use crate::launch::*;
	pub use crate::navigate::*;
	pub use crate::router::*;
	#[cfg(feature = "scene")]
	pub use crate::scene_management::*;
	#[cfg(feature = "std")]
	pub use crate::scene_routes::*;
	#[cfg(feature = "testing")]
	pub use crate::testing::*;
	#[cfg(feature = "workspace")]
	pub use crate::workspace::*;
}
