//! The layout engine every surface shares, a terminal's cells or a display's
//! pixels, sized by each root's [`SurfaceMetrics`].
//!
//! Each root runs four phases in the [`PostParseTree`] schedule:
//! - **Prepare**: inserts [`IntrinsicSize`] and [`LayoutRect`] on new nodes
//! - **Measure** (post-order): computes [`IntrinsicSize`] for each node
//! - **Layout** (pre-order): assigns a [`LayoutRect`] to each node
//! - **Paint**: each surface draws the laid-out tree its own way, the
//!   [`DoubleBuffer`] in cells and the `PixelBuffer` in pixels, in the
//!   order and clips this module resolves ([`paint_order`])
//!
//! [`SurfaceHit`] finds the element under a point from the same rects.
// the metrics and contexts every surface lays out with
use super::surface::*;
// the terminal's images, which the engine measures as boxes
use super::charcell::CellBounds;
mod box_model;
mod caret;
mod decorate;
mod flex;
mod font;
mod grid;
mod hit;
mod inline;
mod layout;
mod layout_plugin;
mod measure;
mod own_text;
mod paint_context;
mod prepare;
mod query;
// a text diagram's art fits the columns layout gives it
#[cfg(feature = "mermaid")]
mod reflow;
// it reads the claims, which `serde` reads a binding by
#[cfg(feature = "serde")]
mod scroll_into_view;
mod scrollbar;
mod stacking;
mod surface_changes;
mod table;
mod text;
/// Terminal text measurement helpers.
pub mod text_ext;

pub(crate) use box_model::*;
pub(crate) use caret::*;
pub use decorate::*;
pub(crate) use flex::*;
pub use font::FontScale;
pub(crate) use font::*;
pub(crate) use grid::*;
pub use hit::SurfaceHit;
pub use inline::InlineRects;
pub(crate) use inline::*;
pub use layout::LayoutRect;
pub(crate) use layout::*;
pub use layout_plugin::*;
pub use measure::IntrinsicAspect;
pub use measure::IntrinsicSize;
pub(crate) use measure::*;
pub(crate) use own_text::*;
pub use paint_context::Clip;
pub(crate) use paint_context::*;
pub(crate) use prepare::*;
pub(crate) use query::*;
#[cfg(feature = "mermaid")]
pub(crate) use reflow::*;
#[cfg(feature = "serde")]
pub use scroll_into_view::*;
pub(crate) use scrollbar::*;
pub(crate) use stacking::*;
pub(crate) use surface_changes::*;
pub(crate) use table::*;
pub(crate) use text::*;
pub(crate) use text_ext::char_widths;
pub(crate) use text_ext::unicode_width;
pub(crate) use text_ext::unicode_width_after;
