#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

beet_core::test_main!();

mod browser_extension;
#[cfg(all(feature = "build", not(target_arch = "wasm32")))]
mod build;
#[cfg(target_arch = "wasm32")]
mod extension;
mod extension_browser;
mod extension_plugin;
#[cfg(any(test, feature = "testing"))]
mod page_suite;

/// The beet_browser prelude.
pub mod prelude {
	pub use crate::browser_extension::*;
	#[cfg(all(feature = "build", not(target_arch = "wasm32")))]
	pub use crate::build::*;
	#[cfg(target_arch = "wasm32")]
	pub use crate::extension::*;
	pub use crate::extension_browser::*;
	pub use crate::extension_plugin::*;
	#[cfg(any(test, feature = "testing"))]
	pub use crate::page_suite::*;
}
