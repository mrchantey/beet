#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]
extern crate alloc;

beet_core::test_main!();

mod ease;
mod fraction;
mod paint;
mod shape;
mod svg;
mod timeline;
mod vector_plugin;

/// The beet_vector prelude.
pub mod prelude {
	pub use crate::ease::*;
	pub use crate::fraction::*;
	pub use crate::paint::*;
	pub use crate::shape::*;
	pub use crate::svg::PathData;
	pub use crate::svg::SvgValue;
	pub use crate::timeline::*;
	pub use crate::vector_plugin::*;
	pub(crate) use beet_core::prelude::*;
}
