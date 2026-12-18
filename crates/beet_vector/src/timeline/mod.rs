//! [`BakedTimeline`], the timeline a site was baked into, and a picture
//! shown at its instants.
mod baked_timeline;
pub use baked_timeline::*;
#[cfg(any(feature = "raster", feature = "animated_svg"))]
mod timeline_picture;
#[cfg(any(feature = "raster", feature = "animated_svg"))]
pub(crate) use timeline_picture::*;
