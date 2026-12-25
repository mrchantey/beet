//! Web-target widgets: the ones that emit a `<style>` or `<script>` element for
//! a browser and are inert elsewhere.
//!
//! [`Preflight`]/[`Reset`] normalize browser defaults and [`Stylesheet`] bakes
//! the active rule set into the document.
mod browser_reset;
#[cfg(feature = "style")]
mod stylesheet;

pub use browser_reset::*;
#[cfg(feature = "style")]
pub use stylesheet::*;
