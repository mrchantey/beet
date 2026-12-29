//! [`ImageScreen`], what a test shows a surface on with no display.
use beet_core::prelude::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::render::render_resource::TextureFormat;
use bevy::render::render_resource::TextureUsages;
use bevy::render::view::screenshot::Screenshot;
use bevy::render::view::screenshot::ScreenshotCaptured;

/// An image a gpu shows a surface on or draws a scene to, read back by a test.
pub struct ImageScreen;

impl ImageScreen {
	/// A blank image of `size`, to be a camera's target.
	pub fn image(size: UVec2) -> Image {
		let mut image = Image::new_target_texture(
			size.x,
			size.y,
			TextureFormat::Bgra8UnormSrgb,
			None,
		);
		image.asset_usage = RenderAssetUsages::RENDER_WORLD;
		image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
		image
	}

	/// Asks for the pixels `screenshot` is of, an image's or a window's, in
	/// straight rgba, `None` until a later update has them.
	pub fn capture(
		commands: &mut Commands,
		screenshot: Screenshot,
	) -> Store<Option<Vec<u8>>> {
		let captured = Store::default();
		let pixels = captured.clone();
		commands.spawn(screenshot).observe(
			move |ev: On<ScreenshotCaptured>| -> Result {
				pixels.set(Some(
					ev.image.clone().try_into_dynamic()?.to_rgba8().into_raw(),
				));
				OK
			},
		);
		captured
	}
}
