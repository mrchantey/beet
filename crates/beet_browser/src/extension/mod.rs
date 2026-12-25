//! The browsers' extension apis, and the providers over them.

mod extension_api;
mod extension_page;
mod extension_tabs;
mod extension_watch;

pub(crate) use extension_api::*;
pub use extension_page::*;
pub use extension_tabs::*;
use extension_watch::*;
