#![doc = include_str!("../README.md")]
#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
// The lib itself always uses the stable `inventory` runner (`[lib]
// harness = false`). The libtest / `custom_test_frameworks` path is only
// exercised by `tests/test_test.rs`. See
// `crates/beet_core/src/testing/runner/test_desc.rs`.
#![cfg_attr(
	feature = "nightly",
	feature(unboxed_closures, async_fn_track_caller)
)]
// `extern crate test` (the libtest conversion shims) requires the unstable
// `test` feature, on both test and non-test builds.
#![cfg_attr(feature = "custom_test_frameworks", feature(test))]
// allow name collision until exit_ok stablized
#![allow(unstable_name_collisions)]

// Beet's wasm target is `wasm32-unknown-unknown`, and only that: the browser,
// the deno test runner and Cloudflare Workers all run it. `wasm32-wasip1`/`p2`
// share the architecture but not the host model — they sit on a POSIX-ish OS,
// where every `target_arch = "wasm32"` cfg across the workspace (several hundred
// of them) assumes there is none beneath. Rather than qualify each one with
// `target_os = "unknown"`, the invariant is asserted once, here: within beet,
// `target_arch = "wasm32"` *means* `wasm32-unknown-unknown`. Every beet crate
// depends on beet_core, so this reaches all of them.
#[cfg(all(target_arch = "wasm32", not(target_os = "unknown")))]
compile_error!(
	"beet supports the `wasm32-unknown-unknown` target only; `wasm32-wasi*` is \
not supported. Beet's wasm cfgs assume no host OS beneath the module, which a \
wasi target does not satisfy."
);

extern crate alloc;

#[cfg(feature = "std")]
extern crate std;

/// Re-export of [`alloc`] for use in macros across std/no_std boundaries.
#[doc(hidden)]
pub extern crate alloc as _alloc;

// the macros name this crate `beet_core`, here as anywhere
extern crate self as beet_core;

#[cfg(feature = "custom_test_frameworks")]
extern crate test;

// declared only to enable getrandom 0.3's `wasm_js` backend, see Cargo.toml:
// mark it used for the unused dependency lint
#[cfg(target_arch = "wasm32")]
use getrandom_03 as _;

pub use utils::async_ext;
pub use utils::time_ext;

// Re-export the cross_log backend at crate root so `$crate::` in macros resolves it.
// The platform checks live inside these functions (in beet_core where `std` is a
// declared feature), avoiding unexpected_cfgs warnings in downstream crates.
pub use utils::cross_log::CrossLog;

#[cfg(feature = "std")]
pub mod arena;
pub mod atproto;
mod bevy_extensions;
pub mod bevy_utils;
pub mod bootstrap;
#[cfg(feature = "bsx")]
mod bsx;
mod crate_check;
#[cfg(feature = "bevy_curve")]
mod curve;
pub mod extensions;
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
pub mod fs;
pub mod package;
mod path;
#[cfg(feature = "std")]
mod path_utils;
// `SecretRoll` is plain data every build describing a stack needs; the
// document and its declaration behind it ride `vault`
pub mod secrets;
pub mod template;
#[cfg(feature = "vault")]
pub mod vault;
// the escape sequences and `term_style` (colors) are no_std, so every build has
// them; the io/tty control parts stay std-gated inside the module.
pub mod terminal;
#[cfg(any(feature = "testing", feature = "testing_embedded"))]
pub mod testing;
#[cfg(feature = "tokens")]
pub mod tokens_utils;
pub mod types;
pub mod utils;

#[cfg(target_arch = "wasm32")]
pub mod web_utils;
// Re-export for ergonomic `#[crate::test]` and `#[beet_core::main]` usage
pub use beet_core_macros::beet_main as main;
pub use beet_core_macros::beet_test as test;
pub use beet_core_macros::*;
#[cfg(all(target_arch = "wasm32", feature = "std"))]
pub use web_utils::js_runtime;

#[cfg(feature = "custom_test_frameworks")]
pub use crate::testing::libtest_runner;
#[cfg(feature = "testing")]
pub use crate::testing::test_main;
#[cfg(feature = "testing")]
pub use crate::testing::test_runner;

/// Entry point for a `harness = false` test target / lib.
///
/// Expands to a `#[cfg(test)] fn main` that runs every `#[beet_core::test]`
/// registered via [`inventory`]. Place once per lib and integration test.
///
/// Always defined (independent of the `testing` feature) so non-test builds
/// of downstream crates can still resolve the macro; the generated `fn main`
/// is `#[cfg(test)]`-gated, and dev-dependencies enable `testing` for tests.
#[macro_export]
macro_rules! test_main {
	() => {
		#[cfg(test)]
		fn main() { $crate::testing::test_main(env!("CARGO_CRATE_NAME")); }
		// the `wasm_bindgen` attr expansion references both crate names in the
		// caller's scope; alias them so callers need no direct dependency
		#[cfg(all(test, target_arch = "wasm32"))]
		#[allow(unused_imports)]
		use $crate::exports::wasm_bindgen;
		#[cfg(all(test, target_arch = "wasm32"))]
		#[allow(unused_imports)]
		use $crate::exports::wasm_bindgen_futures;
		/// The wasm host contract: the same exported-async-start shape a runtime
		/// binary boots through, under the `test_` prefix since the lib under
		/// test may export a `start` of its own. Hosts (deno.ts, browser.js)
		/// probe this before `start`; `main` above is a no-op on wasm.
		#[cfg(all(test, target_arch = "wasm32"))]
		#[$crate::exports::wasm_bindgen::prelude::wasm_bindgen]
		pub async fn test_start() -> i32 {
			$crate::testing::test_start(env!("CARGO_CRATE_NAME")).await
		}
	};
}

// beet_core's own `cargo test --lib` entry point (`[lib] harness = false`).
// The lib always uses the inventory runner; the libtest path is only for
// `tests/test_test.rs`.
#[cfg(all(test, feature = "testing"))]
fn main() { crate::testing::test_main(env!("CARGO_CRATE_NAME")); }
/// beet_core's own wasm host contract export, see the `test_main!` macro.
#[cfg(all(test, feature = "testing", target_arch = "wasm32"))]
#[crate::exports::wasm_bindgen::prelude::wasm_bindgen]
pub async fn test_start() -> i32 {
	crate::testing::test_start(env!("CARGO_CRATE_NAME")).await
}

/// Re-exports of commonly used types and traits.
///
/// This prelude is designed to be glob-imported for convenience:
///
/// ```ignore
/// use beet_core::prelude::*;
/// ```
pub mod prelude {
	pub use crate::value;

	// Re-export alloc types so modules using `crate::prelude::*` get them
	// regardless of std/no_std. This avoids scattering `use alloc::*`
	// throughout this crate and downstream no_std crates.
	pub use alloc::boxed::Box;
	pub use alloc::format;
	pub use alloc::string::String;
	pub use alloc::string::ToString;
	pub use alloc::vec;
	pub use alloc::vec::Vec;
	pub use core::hash::BuildHasher;
	pub use core::marker::PhantomData;
	/// Shorthand for `Ok(())`
	pub const OK: Result<(), BevyError> = Ok(());
	pub use core::ops::ControlFlow;

	#[cfg(feature = "std")]
	pub use crate::arena::*;
	pub use crate::atproto::*;
	pub use crate::bevy_extensions::*;
	pub use crate::bevy_utils::*;
	pub use crate::bevybail;
	pub use crate::bevyhow;
	pub use crate::bootstrap::*;
	#[cfg(feature = "bsx")]
	pub use crate::bsx::*;
	pub use crate::cfg_if;
	pub use crate::crate_check::*;
	pub use crate::crate_registration;
	#[cfg(feature = "bevy_curve")]
	pub use crate::curve::*;
	pub use crate::extensions::*;
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	pub use crate::fs::*;
	pub use crate::package::*;
	pub use crate::path::*;
	#[cfg(feature = "std")]
	pub use crate::path_utils::*;
	pub use crate::secrets::*;
	pub use crate::subtree_template;
	pub use crate::template::*;
	pub use crate::terminal::*;
	#[cfg(any(feature = "testing", feature = "testing_embedded"))]
	pub use crate::testing::*;
	#[cfg(feature = "tokens")]
	pub use crate::tokens_utils::*;
	pub use crate::types::*;
	pub use crate::utils::*;
	#[cfg(feature = "vault")]
	pub use crate::vault::*;
	pub use either::Either;
	#[cfg(feature = "serde")]
	pub use serde::Deserialize;
	#[cfg(feature = "serde")]
	pub use serde::Serialize;
	#[cfg(feature = "serde")]
	pub use serde::de::DeserializeOwned;
	// as a metaframework we're a superset of bevy,
	// and more opinionated about kitchen sink prelude inclusions
	/// hack to fix bevy macros
	pub use bevy::ecs as bevy_ecs;
	pub use bevy::ecs::entity::MapEntities;
	pub use bevy::ecs::lifecycle::HookContext;
	pub use bevy::ecs::query::Allow;
	pub use bevy::ecs::query::QueryData;
	pub use bevy::ecs::query::QueryFilter;
	pub use bevy::ecs::reflect::ReflectMapEntities;
	pub use bevy::ecs::relationship::Relationship;
	pub use bevy::ecs::schedule::ScheduleLabel;
	pub use bevy::ecs::system::RunSystemOnce;
	pub use bevy::ecs::system::SystemParam;
	pub use bevy::ecs::traversal::Traversal;
	pub use bevy::ecs::world::DeferredWorld;
	// the schedule-loop runner, so a long-running server can pace its loop
	// (`ScheduleRunnerPlugin::run_loop`) instead of busy-spinning; not in
	// `bevy::prelude`.
	pub use bevy::app::ScheduleRunnerPlugin;
	// the blessed maps: hash for lookup (bevy's hashbrown family over the
	// fast non-crypto `FixedHasher`, in-process only, a hash that leaves the
	// process being `digest_ext::stable_u64`), B-tree when iteration order
	// must be deterministic, ie anything serialized, snapshotted or diffed
	pub use alloc::collections::BTreeMap;
	pub use alloc::collections::BTreeSet;
	pub use bevy::platform::collections::HashMap;
	pub use bevy::platform::collections::HashSet;
	pub use bevy::platform::hash::FixedHasher;
	// no_std-capable sync primitives with const initializers (`RwLock::new(None)`
	// in a `static`), unlike `async_lock`'s; the cross-platform `std::sync` stand-in.
	pub use bevy::platform::sync::RwLock;
	pub use bevy_ecs::entity_disabling::Disabled;
	// tracing's log macros are no_std, unlike bevy_log which is std-gated, so
	// re-export them directly to give downstream crates a cross-platform surface.
	pub use tracing::Level;
	pub use tracing::debug;
	pub use tracing::debug_span;
	pub use tracing::error;
	pub use tracing::error_span;
	pub use tracing::info;
	pub use tracing::info_span;
	pub use tracing::trace;
	pub use tracing::trace_span;
	pub use tracing::warn;
	pub use tracing::warn_span;

	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	pub use crate::js_runtime;

	// bevy's headless preludes, not `bevy::prelude`, whose render, text and
	// ui items (`Display`, `AlignItems`, `BackgroundColor`, `FontSize`, ..)
	// arrive whenever any crate enables those bevy features, colliding with
	// beet's own style types; a crate drawing with bevy's renderer imports
	// `bevy::prelude::*` itself.
	pub use bevy::app::prelude::*;
	#[cfg(feature = "bevy_asset")]
	pub use bevy::asset::prelude::*;
	#[cfg(feature = "bevy_color")]
	pub use bevy::color::prelude::*;
	#[cfg(feature = "bevy_curve")]
	pub use bevy::curve::prelude::*;
	pub use bevy::ecs::prelude::*;
	pub use bevy::input::prelude::*;
	#[cfg(feature = "std")]
	pub use bevy::log::prelude::*;
	pub use bevy::math::prelude::*;
	pub use bevy::platform::prelude::*;
	pub use bevy::prelude::Deref;
	pub use bevy::prelude::DerefMut;
	pub use bevy::prelude::MinimalPlugins;
	pub use bevy::reflect::prelude::*;
	pub use bevy::shape::prelude::*;
	pub use bevy::time::prelude::*;
	pub use bevy::transform::prelude::*;
	pub use bevy::utils::prelude::*;
	#[cfg(feature = "bevy_window")]
	pub use bevy::window::prelude::*;
	#[cfg(feature = "bevy_world_serialization")]
	pub use bevy::world_serialization::prelude::*;
	// no_std-capable integer-power helpers (`.squared()`/`.cubed()`); the
	// `ops` module (cross-platform `sin`/`cos`/…) already arrives via
	// `bevy::prelude`.
	pub use bevy::math::FloatPow;
	/// hack to fix bevy macros
	pub use bevy::reflect as bevy_reflect;
	pub use bevy::time::Stopwatch;

	#[cfg(feature = "bevy_color")]
	pub use bevy::color::palettes;

	#[cfg(feature = "std")]
	pub use crate::pkg_config;
	#[cfg(target_arch = "wasm32")]
	pub use crate::web_utils::*;
	pub use beet_core_macros::*;
	pub use core::time::Duration;
	pub use futures_lite::StreamExt;
	pub use smol_str::SmolStr;
	// `Instant` is no_std-capable: on std/wasm it wraps std/web_time, and on a
	// bare no_std target it reads from a clock source the embedded adapter
	// installs via `Instant::set_elapsed(...)` (see agent/plans/no_std_instant.md).
	pub use bevy::platform::time::Instant;
	// wall-clock helpers, incl. the `set_now`/`try_now` hook a no_std adapter
	// (eg an SNTP client) uses to supply time. Code that needs the std
	// `SystemTime` type imports `std::time::SystemTime` directly.
	pub use crate::time_ext;

	#[cfg(feature = "std")]
	pub use crate::abs_file;
	pub use crate::cross_log;
	pub use crate::cross_log_error;
	pub use crate::cross_log_noline;
	pub use crate::def_id;
	#[cfg(feature = "std")]
	pub use crate::dir;
	pub use crate::fwd_path;
	pub use crate::nsid;
	pub use crate::package_name;
	pub use crate::path_segment;
	pub use crate::rkey;
	pub use crate::stack_name;
	#[cfg(feature = "rand")]
	pub use rand::RngExt;
}

/// Re-exports of external crates used by beet.
///
/// These exports allow downstream crates to use the same versions of
/// dependencies without adding them to their own `Cargo.toml`.
pub mod exports {
	// the engine, re-exported so internal macros can emit
	// `beet_core::exports::bevy` and downstream crates need no direct `bevy` dep.
	pub use bevy;
	pub use heck;
	pub use itertools::Itertools;
	// original exports
	#[cfg(feature = "std")]
	pub use async_channel;
	pub use futures_lite;
	#[cfg(feature = "tokens")]
	pub use proc_macro2;
	#[cfg(feature = "tokens")]
	pub use quote;
	#[cfg(feature = "std")]
	pub use send_wrapper::SendWrapper;
	#[cfg(feature = "tokens")]
	pub use syn;

	// merged-in exports
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	pub use notify;

	#[cfg(target_arch = "wasm32")]
	pub use js_sys;
	#[cfg(target_arch = "wasm32")]
	pub use wasm_bindgen;
	#[cfg(target_arch = "wasm32")]
	pub use wasm_bindgen_futures;
	#[cfg(target_arch = "wasm32")]
	pub use web_sys;
}
