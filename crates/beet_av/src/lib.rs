#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]
extern crate alloc;

beet_core::test_main!();

#[cfg(feature = "action")]
mod action;
mod backend;
mod device;
mod process;
pub mod signal_ext;

/// The beet_av prelude.
pub mod prelude {
	#[cfg(feature = "action")]
	pub use crate::action::*;
	#[cfg(any(feature = "cpal", feature = "media_devices"))]
	pub use crate::backend::*;
	pub use crate::device::*;
	pub use crate::process::*;
	pub use crate::signal_ext;
	pub(crate) use beet_core::prelude::*;
}
