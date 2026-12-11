//! An svg element's looks: its [`Paint`], how its inside is filled and its
//! outline stroked, declared as any property is and written by [`Fill`] and [`Stroke`].
mod looks;
mod paint;
pub use looks::*;
pub use paint::*;
