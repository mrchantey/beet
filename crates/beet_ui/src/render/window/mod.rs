//! A pixel surface a gpu shows: a [`PixelBuffer`] beside a [`SurfacePresenter`]
//! on a [`Window`] entity, or on one whose [`RenderTarget`] is an image.
//!
//! Beet lays out, lists and paints the page as it does for any pixel surface,
//! and Bevy shows it: its render stack holds the frame in a texture, takes
//! only the rectangles a frame changed ([`PixelBuffer::damage`]) and draws it
//! one to one. No `bevy_ui` node, focus, picking or widget takes part.
//!
//! - [`WindowSurfacePlugin`] keeps a window's surface the size and scale of its
//!   window and presents each surface owed a frame
//! - [`SurfaceRenderPlugins`] is the render stack that needs and no more, so an
//!   app with those, an event loop and [`WindowPlugin`] shows pages in windows,
//!   and one without them presents offscreen
//!
//! A surface at rest costs nothing: its camera is active only while it is owed
//! a frame, so an update that changed no pixel draws nothing, and an event loop
//! that rests between updates draws none.
//!
//! [`Window`]: bevy::window::Window
//! [`WindowPlugin`]: bevy::window::WindowPlugin
//! [`RenderTarget`]: bevy::camera::RenderTarget
use super::pixel::*;
use super::surface::*;
mod surface_presenter;
pub use surface_presenter::*;
mod surface_render_plugins;
pub use surface_render_plugins::*;
mod surface_texture;
pub(crate) use surface_texture::*;
mod window_surface;
pub use window_surface::*;
