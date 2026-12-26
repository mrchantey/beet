//! The layout engine every surface shares, a terminal's cells or a panel's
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
mod decorate;
mod flex;
mod font;
mod grid;
mod hit;
mod inline;
mod layout;
mod layout_plugin;
mod measure;
// a leaf's own lines, painted in pixels and found under a pointer
#[cfg(any(
	feature = "pixel",
	all(feature = "surface_input", feature = "template")
))]
mod own_text;
mod paint_context;
mod prepare;
mod query;
// a text diagram's art fits the columns layout gives it
#[cfg(feature = "mermaid")]
mod reflow;
// the focus model lives behind `keyboard`, so scroll-into-view does too.
#[cfg(feature = "keyboard")]
mod scroll_into_view;
mod scrollbar;
mod stacking;
mod table;
mod text;
/// Terminal text measurement helpers.
pub mod text_ext;

pub(crate) use box_model::*;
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
#[cfg(any(
	feature = "pixel",
	all(feature = "surface_input", feature = "template")
))]
pub(crate) use own_text::*;
pub use paint_context::Clip;
pub(crate) use paint_context::*;
pub(crate) use prepare::*;
pub(crate) use query::*;
#[cfg(feature = "mermaid")]
pub(crate) use reflow::*;
#[cfg(feature = "keyboard")]
pub(crate) use scroll_into_view::*;
pub(crate) use scrollbar::*;
pub(crate) use stacking::*;
pub(crate) use table::*;
pub(crate) use text::*;
pub(crate) use text_ext::unicode_width;
