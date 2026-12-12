#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]
extern crate alloc;

beet_core::test_main!();

#[cfg(feature = "raster")]
mod frame;
#[cfg(feature = "ui")]
mod shape;
mod svg;
mod timeline;
mod vector_plugin;

/// The beet_vector prelude.
pub mod prelude {
	#[cfg(feature = "raster")]
	pub use crate::frame::*;
	#[cfg(feature = "ui")]
	pub use crate::shape::*;
	pub use crate::svg::PathData;
	pub use crate::svg::SvgValue;
	pub use crate::timeline::*;
	pub use crate::vector_plugin::*;
	pub(crate) use beet_core::prelude::*;
	#[cfg(feature = "ui")]
	pub(crate) use beet_ui::prelude::*;
}
