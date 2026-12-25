//! Typed shapes, each geometry about its own origin over a `bevy::shape`
//! primitive, lowered to the svg element it is most like.
//!
//! - **The component is the truth.** A shape requires its `Element` and its
//!   [`ShapeWriter`], and every attribute it writes is an entity marked
//!   [`Derived`], rewritten only where its value changes, as the shape, its
//!   [`Transform`] or what places it changes. [`ShapeBounds`] holds where it
//!   was last placed, for a group's bounds and an editor's selection.
//! - **Its transform** is written after its placement, as css's `transform`
//!   applies after layout: `translate(placed + translation)`, then
//!   `rotate(angle) scale(scale)` where the turn is about Z, else the
//!   `matrix` of its projection, the top left 2×2 of the rotation times the
//!   scale with no perspective, so a turn about Y squashes a shape to a line
//!   at a quarter turn and mirrors it past one. Z translation and scale are
//!   ignored.
//! - **Its place** is [`ShapePlacement`], resolved through the cascade as the
//!   shape is written, so a page and a terminal draw it alike. A placement
//!   moves the untransformed bounds, so a tweened scale or turn never does.
//! - **Its looks** are the style system's, `fill`, `stroke` and the rest
//!   declared beside every other property, so a rule, a class, a `$token:`
//!   and a color scheme reach a shape as they reach a div, and
//!   [`Fill`](beet_ui::style::Fill), [`Stroke`](beet_ui::style::Stroke) and
//!   [`Opacity`](beet_ui::style::Opacity) are inline declarations. A shape
//!   declaring no fill is black and one declaring no stroke has none, as in
//!   svg.
//! - **A shape of your own** implements [`SvgShape`], requires its element
//!   and `ShapeWriter::of::<Self>()`, hooks [`ShapeWriter::on_change`] on
//!   insert, and installs by type with [`SvgShape::install_shape`].
mod placement;
mod shapes;
mod svg_shape;
pub use placement::*;
pub use shapes::*;
pub use svg_shape::*;
#[cfg(test)]
pub(crate) mod shape_test_ext;
