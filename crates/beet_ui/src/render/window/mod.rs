//! A pixel surface a gpu shows: a [`PixelBuffer`] beside a [`SurfacePresenter`]
//! on a [`Window`] entity, or on one whose [`RenderTarget`] is an image.
//!
//! Beet lays out and lists the page as it does for any pixel surface, and Bevy
//! shows it. A [`SurfacePainter`] says who paints the list: the gpu, in the
//! phase Bevy's ui pipeline draws, or the rasterizer, whose frame Bevy holds in a texture,
//! takes only the changed rectangles of ([`PixelBuffer::damage`]) and draws one
//! to one. No `bevy_ui` node, focus, picking or widget takes part in either.
//!
//! - [`WindowSurfacePlugin`] keeps a window's surface the size and scale of its
//!   window and presents each surface owed a frame
//! - a window, and a plane in its scene, copies to the desktop's clipboard
//!   ([`Clipboard`]), and a paste in it arrives as a terminal's does, one key
//!   holding the text
//! - [`SurfacePlane`](crate::prelude::SurfacePlane), with the `plane` feature,
//!   is a surface on a plane in a 3D scene, worked through the scene's window
//! - [`SurfaceRenderPlugins`] is the render stack that needs and no more: beside
//!   an event loop its pages are shown in windows, and without one on images or
//!   in a window the runtime gives a handle itself
//!
//! A surface at rest costs nothing: its camera is active only while it is owed
//! a frame, so an update that changed no pixel draws nothing, and an event loop
//! that rests between updates draws none.
//!
//! What a gpu must have is what Bevy's renderer asks of it, and a texture as
//! large as the surface (`max_texture_dimension_2d`, which WebGPU promises is
//! 8192 and WebGL2 only 2048). A build that opens windows on a machine with no adapter ends as the
//! renderer starts, naming it. On a software adapter the rasterizer paints and
//! the adapter only shows its bytes. A device lost while running ends the
//! runtime with an error, as Bevy's renderer answers one by default: what is
//! held here is of that device, and is never made again on another.
//!
//! [`Clipboard`]: crate::prelude::Clipboard
//! [`Window`]: bevy::window::Window
//! [`RenderTarget`]: bevy::camera::RenderTarget
use super::pixel::*;
use super::surface::*;
#[cfg(any(test, feature = "testing"))]
mod image_screen;
#[cfg(any(test, feature = "testing"))]
pub use image_screen::*;
#[cfg(feature = "plane")]
mod plane_input;
mod surface_painter;
pub use surface_painter::*;
#[cfg(feature = "plane")]
mod surface_plane;
#[cfg(feature = "plane")]
pub use surface_plane::*;
mod surface_presenter;
pub use surface_presenter::*;
mod surface_render_plugins;
pub use surface_render_plugins::*;
mod glyph_atlas;
mod gpu_paint;
pub(crate) use gpu_paint::*;
mod pixel_texture;
pub(crate) use pixel_texture::*;
mod sheet_node;
use sheet_node::*;
mod window_clipboard;
use window_clipboard::*;
mod window_surface;
pub use window_surface::*;
