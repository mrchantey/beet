#![doc = include_str!("../README.md")]
#![deny(missing_docs)]

beet_core::test_main!();

mod browser_extension;
#[cfg(all(feature = "build", not(target_arch = "wasm32")))]
mod build;
mod debugger_switch;
#[cfg(target_arch = "wasm32")]
mod extension;
mod extension_browser;
mod extension_panel;
mod extension_plugin;
mod extension_sign_in;
#[cfg(any(test, feature = "testing"))]
mod guestbook;
#[cfg(any(test, feature = "testing"))]
mod page_suite;
mod sends;
mod shared_site_table_store;
mod shared_sites;
mod site_list;
mod site_pattern;
mod site_reply;

/// The beet_browser prelude.
pub mod prelude {
	pub use crate::browser_extension::*;
	#[cfg(all(feature = "build", not(target_arch = "wasm32")))]
	pub use crate::build::*;
	pub use crate::debugger_switch::*;
	#[cfg(target_arch = "wasm32")]
	pub use crate::extension::*;
	pub use crate::extension_browser::*;
	pub use crate::extension_panel::*;
	pub use crate::extension_plugin::*;
	pub use crate::extension_sign_in::*;
	#[cfg(any(test, feature = "testing"))]
	pub use crate::guestbook::*;
	#[cfg(any(test, feature = "testing"))]
	pub use crate::page_suite::*;
	pub use crate::sends::*;
	pub use crate::shared_site_table_store::*;
	pub use crate::shared_sites::*;
	pub use crate::site_list::*;
	pub use crate::site_pattern::*;
	pub use crate::site_reply::*;
}
