#[allow(unused)]
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "pixel")]
use beet_net::prelude::*;

/// The pixel target's own render params, which every scene route takes
/// through its render params, read by [`PixelRenderer`].
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
pub struct PixelParams {
	/// The width a pixel render lays out at, in pixels,
	/// `--pixel-width=135`; unset, 480.
	pub pixel_width: Option<u32>,
	/// The height of a pixel render in pixels, `--pixel-height=240`; unset,
	/// as tall as the page.
	pub pixel_height: Option<u32>,
	/// The pixels a css px is worth, `--pixel-scale=2` the picture a screen of
	/// that scale factor shows; unset, one.
	pub pixel_scale: Option<f32>,
}

#[cfg(feature = "pixel")]
impl PixelParams {
	/// The width a render lays out at where the request sets none.
	pub const DEFAULT_WIDTH: u32 = 480;

	/// Paint the tree rooted at `entity` into a [`PixelBuffer`] the size
	/// `request` asks, as tall as its content where it sets no height.
	///
	/// Styles were resolved when the tree was parsed, so this re-runs the
	/// [`PostParseTree`] schedule to lay out and paint the freshly inserted
	/// buffer, a no-op in a world with no [`PixelPlugin`], leaving it blank.
	pub fn paint(
		world: &mut World,
		entity: Entity,
		request: &RequestParts,
	) -> Result<PixelBuffer> {
		let params = request.parse_params::<Self>()?;
		let width = params.pixel_width.unwrap_or(Self::DEFAULT_WIDTH).max(1);
		let metrics = PixelBuffer::metrics(params.pixel_scale.unwrap_or(1.));
		let format = PixelFormat::Rgb888;
		match params.pixel_height {
			Some(height) => {
				world.entity_mut(entity).insert((
					PixelBuffer::new(UVec2::new(width, height.max(1)), format),
					metrics,
				));
			}
			// laid out unbounded first, then painted as tall as it measured
			None => {
				world
					.entity_mut(entity)
					.insert((PixelBuffer::unbounded(width, format), metrics));
				let _ = world.try_run_schedule(PostParseTree);
				let height = world
					.get::<IntrinsicSize>(entity)
					.map_or(1, |size| size.0.y.max(1));
				world
					.get_mut::<PixelBuffer>(entity)
					.ok_or_else(|| {
						bevyhow!("the pixel buffer was removed mid paint")
					})?
					.resize(UVec2::new(width, height));
			}
		}
		let _ = world.try_run_schedule(PostParseTree);
		world
			.entity_mut(entity)
			.take::<PixelBuffer>()
			.ok_or_else(|| bevyhow!("the pixel buffer was removed mid paint"))
	}
}

/// Renders an entity tree as a png of a pixel surface
/// ([`MediaType::PixelPng`]): laid out and painted as a panel paints it, its
/// text in a bitmap face, so the same page at the same
/// [`pixel_width`](PixelParams::pixel_width) is the same picture on every
/// machine. The picture of a page on a screen with no browser.
///
/// The world needs a [`PixelPlugin`], as the [`CharcellRenderer`]'s needs a
/// [`CharcellPlugin`].
#[cfg(all(feature = "pixel", feature = "raster"))]
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PixelRenderer;

#[cfg(all(feature = "pixel", feature = "raster"))]
impl DocRenderer for PixelRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::PixelPng] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		cx.check_accepts(&[MediaType::PixelPng])?;
		let buffer = PixelParams::paint(cx.world, cx.entity, cx.request)?;
		let png =
			Raster::from_rgba(buffer.size(), &buffer.to_rgba())?.to_png()?;
		MediaBytes::new(MediaType::PixelPng, png).xok()
	}
}

#[cfg(all(feature = "pixel", feature = "raster"))]
impl Installer for PixelRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}
