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
mod resolve;
mod scene_plugin;
pub mod timeline;

/// Exports the most commonly used items.
pub mod prelude {
	pub use crate::body::*;
	#[cfg(feature = "compile")]
	pub use crate::compile::*;
	pub use crate::formats::*;
	pub use crate::instance::*;
	pub use crate::literal::*;
	pub use crate::load::*;
	pub use crate::resolve::*;
	pub use crate::scene_plugin::*;
	pub use crate::timeline::*;
}
