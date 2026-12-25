//! The build of a package's extension: a folder a browser loads.

mod extension_build;
mod extension_scripts;
#[cfg(all(test, feature = "webdriver"))]
mod guestbook_test;
mod manifest;
#[cfg(all(test, feature = "webdriver"))]
mod page_suite_test;
#[cfg(all(test, feature = "webdriver"))]
mod sign_in_test;

pub use extension_build::*;
pub use extension_scripts::*;
pub use manifest::*;
