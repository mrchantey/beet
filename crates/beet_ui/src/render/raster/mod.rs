//! Pictures as pixels.
//!
//! An `<svg>` in a world is written as a rasterizer reads it by
//! [`SvgRasterMarkup`], its looks from the cascade and every paint plain
//! hex, then drawn by [`SvgRasterizer`] (the `raster` feature) into a
//! [`Raster`] at the size a [`RasterFit`] asks: the one raster path of the
//! terminal, the social cards, the icon set and a timeline frame. A picture's
//! text is set in the faces its scope declares ([`ScopeFonts`]). Two rasters of one
//! scene drawn by two renderers, or a picture and its encode, are compared by
//! [`Agreement`], whose metrics forgive the edges renderers draw apart and
//! the edges an encode smears, and a raster is kept as a
//! png snapshot compared pixel for pixel, `resvg` repeating itself exactly.
#[cfg(feature = "images")]
mod image_loader;
#[cfg(feature = "images")]
pub use image_loader::*;
mod svg_markup;
pub use svg_markup::*;
#[cfg(feature = "raster")]
mod raster;
#[cfg(feature = "raster")]
pub use raster::*;
#[cfg(feature = "raster")]
mod scope_fonts;
#[cfg(feature = "raster")]
pub use scope_fonts::*;
#[cfg(feature = "raster")]
mod svg_rasterizer;
#[cfg(feature = "raster")]
pub use svg_rasterizer::*;
