//! beet_ui's integration tests, one binary.
beet_core::test_main!();

#[cfg(feature = "scene")]
mod bsx;
#[cfg(all(feature = "scene", feature = "json"))]
mod schema;
#[cfg(feature = "template")]
mod template;
#[cfg(feature = "template")]
mod widgets;
