//! The browsers' extension apis, and the providers over them.

#[cfg(feature = "debugger")]
mod debugger;
mod extension_api;
mod extension_page;
mod extension_tabs;
mod extension_watch;

#[cfg(feature = "debugger")]
pub(crate) use debugger::*;
pub(crate) use extension_api::*;
pub use extension_page::*;
pub use extension_tabs::*;
use extension_watch::*;
