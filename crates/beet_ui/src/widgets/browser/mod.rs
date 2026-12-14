//! Web-target widgets: the ones that emit a `<style>` or `<script>` element for
//! a browser and are inert elsewhere.
//!
//! [`Preflight`]/[`Reset`] normalize browser defaults, [`Stylesheet`] bakes the
//! active rule set into the document, [`ColorSchemeScript`] applies the
//! user's color scheme before first paint, and [`ThemeData`] hands the logo
//! designer's script the theme's palettes.
mod browser_reset;
mod color_scheme;
#[cfg(feature = "style")]
mod stylesheet;
#[cfg(feature = "style")]
mod theme_data;

pub use browser_reset::*;
pub use color_scheme::*;
#[cfg(feature = "style")]
pub use stylesheet::*;
#[cfg(feature = "style")]
pub use theme_data::*;
