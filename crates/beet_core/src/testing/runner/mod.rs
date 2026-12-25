//! Test runner infrastructure for beet.
//!
//! This module provides a custom test runner that integrates with Bevy's
//! async runtime and provides enhanced test output formatting.

mod exit_on_suite_outcome;
mod insert_tests;
mod register_test;
mod test_desc;
pub use test_desc::*;
mod runner_args;
mod runner_stalls;
pub(crate) use runner_stalls::*;
#[cfg(feature = "testing")]
mod suite_guard;
#[cfg(feature = "testing")]
pub(crate) use suite_guard::*;
mod suite_outcome;
mod test_outcome;
mod test_plugin;
pub(crate) use exit_on_suite_outcome::*;
pub use insert_tests::*;
pub use register_test::*;
pub use runner_args::*;
pub(crate) use suite_outcome::*;
pub(crate) use test_outcome::*;
pub use test_plugin::*;
mod run_tests;
pub(self) use register_test::TestRunResult;
pub(self) use run_tests::*;
mod filter_tests;
pub(crate) use filter_tests::*;
mod logger;
pub(self) use logger::*;
/// Extensions for the test runner configuration. std-only test scaffolding
/// (`run`/`run_all` in an isolated `App`, CLI-string config) used by beet's own
/// tests.
#[cfg(all(test, feature = "std"))]
pub(crate) mod test_runner_ext;
