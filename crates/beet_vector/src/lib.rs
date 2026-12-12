#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]
extern crate alloc;

beet_core::test_main!();

#[cfg(feature = "ui")]
mod shape;
#[cfg(feature = "raster")]
mod still;
mod svg;
mod timeline;
mod vector_plugin;

/// The beet_vector prelude.
pub mod prelude {
	#[cfg(feature = "ui")]
	pub use crate::shape::*;
	#[cfg(feature = "raster")]
	pub use crate::still::*;
	pub use crate::svg::PathData;
	pub use crate::svg::SvgValue;
	pub use crate::timeline::*;
	pub use crate::vector_plugin::*;
	pub(crate) use beet_core::prelude::*;
	#[cfg(feature = "ui")]
	pub(crate) use beet_ui::prelude::*;
}
