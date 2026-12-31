//! Property tests: a rule checked against made-up inputs, not one example.
//!
//! A usual test gives one input and the answer expected. A property test
//! states a rule that should hold for every input and lets the runner make up
//! hundreds to break it, then cuts the one that did down to the simplest that
//! still does. So it finds what nobody thought to write.
//!
//! It plugs into the same runner as any other test: a [`check`] inside a
//! `#[beet_core::test]` body, returning its `Result`. The runner core is
//! untouched.
//!
//! - [`Arbitrary`] is a value the runner can make up and cut down. The leaf
//!   types (bools, integers, floats, [`char`] over the whole of Unicode,
//!   strings, options, vectors, small tuples) implement it here.
//! - [`PropGen`] is the seeded source they draw from, reproducible on every
//!   target.
//! - [`check`] runs a rule against many inputs, shrinks the first failure, and
//!   reports the simplest with the seed to reproduce it.
//!
//! A landing uses the same seed every run, so it is never flaky. The night
//! sets `BEET_PROPTEST_SEED=random` to try inputs a landing never would, and
//! prints the seed and the simplest failing input it finds, which then becomes
//! a test of its own.

mod arbitrary;
mod check;
mod prop_gen;
pub use arbitrary::*;
pub use check::*;
pub use prop_gen::*;
