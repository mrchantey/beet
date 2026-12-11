//! The style properties, one module per domain, each declaring its
//! properties beside the values they take and the style it resolves to: the
//! property tokens a rule declares (`Width`, `FillProp`), their value types
//! (`Length`, `Paint`) and, where the terminal reads a domain whole, its
//! resolved component (`LayoutStyle`).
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
pub(crate) use token_map::token_map;
pub use typography::*;
pub use visual::*;
