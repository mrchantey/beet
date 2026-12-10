#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]
extern crate alloc;

beet_core::test_main!();

mod ease;
mod fraction;
mod timeline;

/// The beet_vector prelude.
pub mod prelude {
	pub use crate::ease::*;
	pub use crate::fraction::*;
	pub use crate::timeline::*;
	pub(crate) use beet_core::prelude::*;
}
