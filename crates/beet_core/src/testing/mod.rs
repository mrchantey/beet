//! Testing utilities for beet crates.
//!
//! This module provides a cross-platform test runner and matchers for writing tests.
//!
//! # Features
//!
//! - **Test matchers**: Type-specific matchers like `xpect_eq`, `xpect_close`, `xpect_contains`, etc.
//! - **Test runner**: Cross-platform test runner with wasm support and pretty output
//! - **Async tests**: Full support for async test functions via `#[beet_core::test]`
//! - **Per-test timeouts**: Configure timeouts at the test level
//! - **Snapshot testing**: Compare test output against saved snapshots
//!
//! # Usage
//!
//! ## Basic Tests
//!
//! ```rust,ignore
//! use beet_core::prelude::*;
//!
//! #[beet_core::test]
//! fn it_passes() {
//!     // regular assertions work as expected
//!     assert!(1 + 1 == 2);
//!     // type-specific matchers are also available
//!     "foobar".xpect_contains("foo");
//! }
//! ```
//!
//! ## Async Tests
//!
//! ```rust,ignore
//! #[beet_core::test]
//! async fn async_test() {
//!     beet_core::time_ext::sleep_millis(10).await;
//!     assert_eq!(2 + 2, 4);
//! }
//! ```
//!
//! ## Per-Test Timeouts
//!
//! Individual tests can specify custom timeout values:
//!
//! ```rust,ignore
//! #[beet_core::test(timeout_ms = 100)]
//! async fn quick_test() {
//!     // this test will timeout after 100ms instead of the default 5000ms
//!     beet_core::time_ext::sleep_millis(10).await;
//! }
//! ```
//!
//! ## Setup
//!
//! To use the test runner in your crate:
//!
//! 1. Add `beet_core` with the `testing` feature in `dev-dependencies`:
//!    ```toml
//!    [dev-dependencies]
//!    beet_core = { workspace = true, features = ["testing"] }
//!    ```
//!
//! 2. Set `harness = false` for the lib and every integration test target
//!    in `Cargo.toml`, e.g.:
//!    ```toml
//!    [lib]
//!    harness = false
//!    ```
//!
//! 3. Add the runner entry point once per lib / test target:
//!    ```rust,ignore
//!    beet_core::test_main!();
//!    ```
//!
//! 4. Import the prelude and write `#[beet_core::test]` tests:
//!    ```rust,ignore
//!    use beet_core::prelude::*;
//!    ```
//!
//! For a binary, keep what is worth testing in a `lib` target with a thin `main`
//! over it: the runner attaches to a target whose `harness` is `false`, which a
//! `lib` sets above, so a test beside `fn main` in a `[[bin]]` would need the
//! same set on that target.
//!
//! A crate using this runner also runs Beet's own registered test cases, so its
//! suite reports more cases than the crate itself wrote.
//!
//! ## Property Tests
//!
//! A property test states a rule that holds for every input and lets the
//! runner make up hundreds to break it, cutting the first failure down to the
//! simplest input that still fails. Enable the `property` feature, then call
//! [`check`](property::check) inside an ordinary test, naming the type of the
//! input it makes up:
//!
//! ```rust,ignore
//! #[beet_core::test]
//! fn a_char_count_never_exceeds_the_byte_count() -> Result<(), String> {
//!     check(|text: &String| {
//!         // a rule that holds for every string; it may assert or panic
//!         (text.chars().count() <= text.len()).xpect_true();
//!     })
//! }
//! ```
//!
//! Any [`Arbitrary`](property::Arbitrary) type can be the input: the leaf
//! types (bools, integers, floats, [`char`] over the whole of Unicode,
//! strings, options, vectors, small tuples) are provided. A landing uses a
//! fixed seed, so it never flakes; the night sets `BEET_PROPTEST_SEED=random`
//! and prints the seed and the simplest failing input it finds, which then
//! becomes a test of its own. `BEET_PROPTEST_CASES` sets how many inputs each
//! rule is checked against.
//!
//! To check a rule over a type of your own, implement
//! [`Arbitrary`](property::Arbitrary) for it, building it from the leaves and
//! offering simpler versions to [`shrink`](property::Arbitrary::shrink) so a
//! failure cuts down to a small case. A newtype keeps the impl local:
//!
//! ```rust,ignore
//! #[derive(Clone, Debug)]
//! struct Name(String);
//! impl Arbitrary for Name {
//!     fn arbitrary(source: &mut PropGen) -> Self {
//!         Self(String::arbitrary(source))
//!     }
//!     fn shrink(&self) -> Vec<Self> {
//!         self.0.shrink().into_iter().map(Self).collect()
//!     }
//! }
//! ```

mod matchers;
pub use matchers::*;
mod runner;
mod utils;
pub use runner::*;
pub use utils::*;

/// Property tests plug in here, beside the runner rather than inside it.
#[cfg(feature = "property")]
mod property;
#[cfg(feature = "property")]
pub use property::*;

// Re-export of [`alloc`] under `testing`, so the `#[crate::test]` macro can
// name the runner fn's `String` error type as `..testing::_alloc::string::String`.
// The macro already reaches everything else through `..testing::*`, and that is
// the only path that resolves uniformly: integration tests `use
// beet_core::testing;` (so `crate::testing::*` works) but have no bare `alloc`
// in scope, and `std::string::String` is absent on the no_std device.
#[doc(hidden)]
pub use crate::_alloc;

// Test registration is per-platform: native/wasm collect via `inventory`'s
// life-before-main constructors, but those never run on bare metal, so the
// embedded build registers into a `linkme` distributed slice instead. Both are
// driven by the same `submit!` the `#[crate::test]` macro emits; the macro
// is selected here by feature so the test author's usage is identical.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use inventory::submit as _inventory_submit;

/// linkme's distributed-slice attribute, re-exported so the `submit!` macro can
/// reference it by `$crate` path without the test author depending on linkme.
///
/// linkme's link sections do not resolve on wasm32, so the embedded registration
/// path compiles out there and `testing` (inventory) is the only runner. See
/// [`BEET_TESTS`](crate::testing::BEET_TESTS).
#[cfg(all(feature = "testing_embedded", not(target_arch = "wasm32")))]
#[doc(hidden)]
pub use linkme::distributed_slice;

/// Registers a [`BeetTestCase`] via `inventory` (native/wasm).
///
/// The leading ident (the unique static name linkme needs) is unused here.
#[cfg(feature = "testing")]
#[macro_export]
#[doc(hidden)]
macro_rules! __beet_testing_submit {
	($name:ident, $case:expr $(,)?) => {
		$crate::testing::_inventory_submit! { $case }
	};
}

/// Registers a [`BeetTestCase`] into the [`BEET_TESTS`] `linkme` slice (embedded).
#[cfg(all(
	feature = "testing_embedded",
	not(feature = "testing"),
	not(target_arch = "wasm32")
))]
#[macro_export]
#[doc(hidden)]
macro_rules! __beet_testing_submit {
	($name:ident, $case:expr $(,)?) => {
		// The static name is derived from the (snake_case) test fn ident, so it
		// trips `non_upper_case_globals`; the name is an internal linkme handle.
		#[allow(non_upper_case_globals)]
		#[$crate::testing::distributed_slice($crate::testing::BEET_TESTS)]
		static $name: $crate::testing::BeetTestCase = $case;
	};
}

/// The `#[beet_core::test]` registration entry, switched per-platform above.
#[doc(hidden)]
pub use crate::__beet_testing_submit as submit;
