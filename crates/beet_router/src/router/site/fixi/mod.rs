//! The browser half of server islands: [fixi](https://github.com/bigskysoftware/fixi),
//! a vendored hypermedia library, and beet's adapter around it.
//!
//! ## The vendored fixi
//!
//! - **Version:** 0.9.4 ([`IslandScript::VERSION`]), which upstream calls
//!   experimental.
//! - **Source:** the tagged release's file,
//!   <https://raw.githubusercontent.com/bigskysoftware/fixi/refs/tags/0.9.4/fixi.js>
//!   ([`IslandScript::SOURCE`]), fetched 2026-11-30, 3,473 bytes, vendored
//!   unchanged as `fixi.js`: no fork, npm, build step or CDN.
//! - **Reference:** <https://github.com/bigskysoftware/fixi/blob/0.9.4/README.md>.
//! - **Digest:** SHA-256
//!   `acfb84e7c6c2c8cad9dfba386c1c97e1ea60040d5b01e4f2969ed3c4e5d587dd`,
//!   served with the subresource integrity [`IslandScript::INTEGRITY`]. The
//!   README's CDN snippet names a different digest, so the pin is computed
//!   from the fetched bytes, never copied from it.
//! - **License:** Zero-Clause BSD, its text and attribution in `LICENSE`
//!   beside it.
//!
//! The `vendors_the_pinned_bytes` test holds the file to the pinned digest
//! and length. Updating it means fetching the new tag's file unchanged,
//! hashing those bytes for the new pin, bumping [`IslandScript::VERSION`]
//! and [`IslandScript::SOURCE`] with this list and `LICENSE`, and
//! rechecking the adapter (`island_adapter.js`) against the new release's
//! events and attributes.

// `IslandControl`: a managed control's fixi options and their one emitter
mod island_control;
// `IslandScript`: the vendored fixi and beet's adapter around it
mod island_script;
pub use island_control::*;
pub use island_script::*;
