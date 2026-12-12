//! Timeline frames and their sheets, a picture's eyes: the values of its
//! timeline at an instant written into its scene and the picture drawn to
//! pixels, and `image/png` answered with them.
mod png_renderer;
mod timeline_frame_sheet;
mod timeline_renderer;
pub use png_renderer::*;
pub use timeline_frame_sheet::*;
pub use timeline_renderer::*;
#[cfg(test)]
mod test;
