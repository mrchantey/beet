//! An svg element's looks: its [`Paint`], how its inside is filled and its
//! outline stroked, and the anchor of its text, declared as any property is
//! and written by [`Fill`] and [`Stroke`].
mod looks;
mod paint;
pub(super) use looks::token_map as looks_token_map;
pub use looks::*;
pub use paint::*;
