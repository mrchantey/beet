//! A surface of pixels, a panel or a picture, laid out by the one layout
//! engine the terminal shares ([`SurfaceMetrics::pixel`]) and painted
//! through zeno's path coverage, composited into the surface's own
//! [`PixelFormat`].
//!
//! Each frame the paint lists the primitives every box draws
//! ([`DisplayList`]), compares the list with the last frame's, and repaints
//! only the rectangles that changed, leaving them on the [`PixelBuffer`] as
//! the damage a panel flushes.
// the metrics and layout every surface shares
use super::layout::*;
use super::surface::*;
mod cell_sheet;
pub use cell_sheet::*;
mod display_list;
pub use display_list::*;
mod pixel_buffer;
pub use pixel_buffer::*;
mod pixel_paint;
pub(crate) use pixel_paint::*;
mod pixel_plugin;
pub use pixel_plugin::*;
mod rasterize;
pub(crate) use rasterize::*;
mod surface_costs;
pub use surface_costs::*;
mod svg_drawing;
pub use svg_drawing::*;
#[cfg(all(test, feature = "raster", feature = "testing"))]
mod test;
