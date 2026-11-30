#![doc = include_str!("../README.md")]
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;

beet_core::test_main!();

pub mod body;
#[cfg(feature = "compile")]
pub mod compile;
pub mod formats;
mod instance;
mod literal;
mod load;
#[cfg(feature = "json")]
mod scene_blob;
mod scene_plugin;

/// Exports the most commonly used items.
pub mod prelude {
	pub use crate::body::*;
	#[cfg(feature = "compile")]
	pub use crate::compile::*;
	pub use crate::formats::*;
	pub use crate::instance::*;
	pub use crate::literal::*;
	pub use crate::load::*;
	#[cfg(feature = "json")]
	pub use crate::scene_blob::*;
	pub use crate::scene_plugin::*;
}
