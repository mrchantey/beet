//! The style properties a rule declares (`Width`, `FillProp`), one module
//! per domain, reached by this module's name since the set is beet's own
//! choice of css: `style::properties::FontSize`, or
//! `use beet_ui::style::properties::*` to opt into all of them. The values
//! they take live in [`style`](crate::style) itself.
//!
//! Inheritance mirrors css: layout and box properties (padding, margin,
//! width and height, borders, shadow, gap, outline, display, flex, transform)
//! are not inherited, text properties (color, font, line height, letter
//! spacing, text align, white space, list style, visibility) are. The
//! exception is the text decoration trio: css does not inherit it but
//! paints it through in-flow descendants, which the terminal models as
//! inheritance so an underline reaches nested spans.
mod color;
mod diagram;
mod geometry;
mod layout;
mod motion;
mod position;
mod svg;
mod text;
#[cfg(feature = "css")]
mod token_map;
mod typography;
mod visual;
pub use color::*;
pub use diagram::*;
pub use geometry::*;
pub use layout::*;
pub use motion::*;
pub use position::*;
pub use svg::*;
pub use text::*;
#[cfg(feature = "css")]
pub(crate) use token_map::token_map;
pub use typography::*;
pub use visual::*;
