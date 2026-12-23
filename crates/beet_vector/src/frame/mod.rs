//! Timeline frames and their sheets, a picture's eyes: the values of its
//! timeline at an instant written into its scene and the picture drawn to
//! pixels ([`TimelineRenderer`]), and `image/png` answered with them
//! ([`PngRenderer`]).
//!
//! A frame's text is set only in the faces its scope declares, each a
//! `<FontFace>` whose TrueType or OpenType file the package's store holds, so
//! a frame is the same on every machine, and text with no face, a sheet's
//! labels among it, is refused rather than drawn blank. A frame is
//! transparent, and a sheet's background its scheme's.
//!
//! A [`Raster`] is a file snapshot (`xpect_file_snapshot_as`) compared pixel
//! for pixel, and `xpect_agrees_with` checks that two drawings agree, so a
//! frame is checked against a browser's screenshot.
mod png_renderer;
mod timeline_frame_sheet;
mod timeline_renderer;
pub use png_renderer::*;
pub use timeline_frame_sheet::*;
pub use timeline_renderer::*;
#[cfg(test)]
mod test;
