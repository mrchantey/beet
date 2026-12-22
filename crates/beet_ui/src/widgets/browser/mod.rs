//! Web-target widgets: the ones that emit a `<style>` or `<script>` element for
//! a browser and are inert elsewhere.
//!
//! [`Preflight`]/[`Reset`] normalize browser defaults, [`Stylesheet`] bakes the
//! active rule set into the document and [`ColorSchemeScript`] applies the
//! user's color scheme before first paint.
mod browser_reset;
mod color_scheme;
#[cfg(feature = "style")]
mod stylesheet;

pub use browser_reset::*;
pub use color_scheme::*;
#[cfg(feature = "style")]
pub use stylesheet::*;
