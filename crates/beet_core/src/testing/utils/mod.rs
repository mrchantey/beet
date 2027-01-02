//! Testing utility types and functions.

/// Pretty formatting for libtest output (nightly `custom_test_frameworks`).
#[cfg(feature = "custom_test_frameworks")]
pub mod run_libtest_pretty;
mod test_desc_ext;
/// Helpers for creating and manipulating test descriptors.
pub mod test_ext;
mod test_fut;
#[cfg(feature = "std")]
mod test_shell;
pub use test_desc_ext::*;
pub use test_fut::*;
#[cfg(feature = "std")]
pub use test_shell::*;
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
mod held_elsewhere;
#[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
pub use held_elsewhere::*;
/// What a test logs, read back by it.
#[cfg(all(feature = "std", feature = "testing"))]
mod logged_lines;
#[cfg(all(feature = "std", feature = "testing"))]
pub use logged_lines::*;
/// Errors a test expects raised through a world's error handler.
#[cfg(all(feature = "std", feature = "testing"))]
mod raised_errors;
#[cfg(all(feature = "std", feature = "testing"))]
pub use raised_errors::*;
/// Panic handling utilities.
pub mod panic_ext;
/// Utilities for testing panics across file boundaries.
pub mod panic_in_other_file;
/// Pretty diff formatting for snapshot comparisons.
pub mod pretty_diff;
