//! Typed shapes, each geometry about its own origin over a `bevy::shape`
//! primitive, a component whose svg element is derived from it, placed by
//! its [`Transform`] and the style system ([`ShapePlacement`]) and styled by
//! the style system as any element is.
mod placement;
mod shapes;
mod svg_shape;
pub use placement::*;
pub use shapes::*;
pub use svg_shape::*;
#[cfg(test)]
mod test_ext;
