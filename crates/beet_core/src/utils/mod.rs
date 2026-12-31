//! General utilities and extension traits.
//!
//! This module provides a collection of utilities used throughout the beet
//! framework, including async helpers, method chaining, and cross-platform
//! abstractions.
//!
//! # Key Types
//!
//! - [`Xtend`] - Method chaining utilities for any type
//! - [`Tree`] - Simple tree data structure
//! - [`GlobFilter`] - Glob pattern matching utilities
//! # Macros
//!
//! - [`cross_log!`](crate::cross_log) - Cross-platform raw output (not for logging, see the macro docs)

mod as_any;
/// Async utilities and future helpers.
pub mod async_ext;
mod backend_slot;
mod backoff;
mod byte_size;
mod cfg_if;
mod cli_args;
/// Coalescing trigger for async write deduplication.
mod coalescing_trigger;
pub mod cross_log;
mod debounce;
/// Two sequences compared: the items they share in order, and a unified diff.
pub mod diff_ext;
pub mod digest_ext;
/// Display formatting utilities.
pub mod display_ext;
// Cross-platform env access; no_std reads return "not found" so callers fall
// back to defaults (it does not need std like the rest of `path_utils`).
/// Automerge documents as values, created, applied on synced heads and
/// merged.
#[cfg(feature = "automerge")]
pub mod automerge_ext;
pub mod env_ext;
#[cfg(feature = "std")]
mod exclusive_keys;
mod file_span;
mod glob_filter;
/// HTML vocabulary: element kinds and character references.
pub mod html_ext;
mod into_option;
/// Composing the scripts a page carries from the files they are written in.
pub mod js_ext;
/// JSON text for any serde type, through beet's own reader and writer.
#[cfg(feature = "serde")]
pub mod json_ext;
/// JSONL, one JSON value per line, and its zstd compressed form.
#[cfg(feature = "jsonl")]
pub mod jsonl_ext;
/// Float math with no `std`, ported from `libm` as callers need it.
pub mod math_ext;
// what this process may still allocate, a file read on linux
pub mod memory_ext;
/// A string's length and its limits, in each unit one is counted in.
mod text_limit;
mod throttle;
mod type_filter;
// LazyPool is built on async_lock (std-only).
#[cfg(feature = "rand")]
mod fast_random;
/// A lock for each key.
mod keyed_locks;
#[cfg(feature = "std")]
mod lazy_pool;
mod line_col;
/// A no_std one-shot value channel.
mod once_value;
/// A deadline's clock, which counts none of another test's time.
#[cfg(feature = "std")]
mod own_clock;
#[cfg(any(feature = "std", feature = "testing_embedded"))]
mod panic_context;
/// Poll a function until it finishes or a deadline expires.
#[cfg(feature = "std")]
pub mod poll_ext;
/// Process and command execution utilities.
#[cfg(feature = "std")]
pub mod process_ext;
pub mod raster_ext;
#[cfg(feature = "rand")]
mod secure_random;
#[cfg(feature = "serde")]
pub mod serde_ext;
/// Comma separated list parsing ([`str_ext::csv`]).
pub mod str_ext;
mod svg_scanner;
pub use svg_scanner::*;
/// Stream conversion utilities for byte-to-text streaming.
#[cfg(feature = "std")]
pub mod stream_ext;
/// `FromStr` and serde through a type's `parse` and `Display`.
mod string_serde;
/// The test a thread runs code for, followed into the tasks it spawns.
#[cfg(all(feature = "std", feature = "testing"))]
mod test_scope;
pub use into_option::*;
#[cfg(feature = "std")]
pub use stream_ext::TextStream;
/// Time and duration utilities. Sleep/clock helpers are std-gated per-function;
/// [`time_ext::pretty_print_duration`] works on no_std.
pub mod time_ext;
/// Typed physical quantities ([`units::Angle`], [`units::Distance`],
/// [`units::LinearVelocity`], [`units::AngularVelocity`]) shared by the robot
/// transport and the `SetDrive` action.
pub mod units;
/// Cross-platform uuid creation ([`uuid_ext::now_v7`]); `uuid`'s own v7 clock is
/// std-only, so this derives its timestamp from [`time_ext`] instead.
#[cfg(feature = "uuid")]
pub mod uuid_ext;
#[cfg(feature = "std")]
pub use lazy_pool::*;
pub use units::*;
mod tree;
/// A named word every runtime of a browser's origin hears.
mod web_channel;
mod xtend;
pub use as_any::*;
pub use backend_slot::*;

pub use async_ext::LifetimeSendBoxedFuture;
pub use async_ext::LocalBoxedFuture;
pub use async_ext::MaybeSendBoxedFuture;
pub use async_ext::SendBoxedFuture;
pub use async_ext::SendBoxedStream;
pub use async_ext::SendSyncBoxedFuture;
pub use backoff::*;
pub use bevy::tasks::BoxedFuture;
pub use byte_size::*;
pub use cli_args::*;
pub use coalescing_trigger::*;
pub use debounce::*;
#[cfg(feature = "std")]
pub use exclusive_keys::*;
#[cfg(feature = "rand")]
pub use fast_random::*;
pub use file_span::*;
pub use glob_filter::*;
pub use keyed_locks::*;
pub use line_col::*;
pub use once_value::*;
#[cfg(feature = "std")]
pub use own_clock::*;
#[cfg(any(feature = "std", feature = "testing_embedded"))]
pub(crate) use panic_context::*;
#[cfg(feature = "rand")]
pub use secure_random::*;
pub(crate) use string_serde::string_serde;
#[cfg(all(feature = "std", feature = "testing"))]
pub use test_scope::*;
pub use text_limit::*;
pub use throttle::*;
pub use tree::*;
pub use type_filter::*;
pub use web_channel::*;
pub use xtend::*;
