use crate::commands::PackageServer;
use beet::exports::bytes::Bytes;
use beet::prelude::webdriver::*;
use beet::prelude::*;
use image::ImageFormat;
use image::Rgba;
use image::RgbaImage;
use std::io::Cursor;

/// Pages of a loaded package captured in a headless browser, and the delta
/// of two captures of one page, for `diff --png`.
pub(crate) struct PageShots;

impl PageShots {
	/// The viewport every page is captured at, in css px.
	const VIEWPORT: (u32, u32) = (1280, 800);
	/// A pixel that changed, in the delta.
	const CHANGED: Rgba<u8> = Rgba([230, 0, 80, 255]);

	/// Each of `routes` of the package loaded at `root` as a full-page png,
	/// its http server booted on an ephemeral port and stopped after.
	///
	/// ## Errors
	/// Errors where the server does not boot, or a page does not load.
	pub async fn capture(
		world: &AsyncWorld,
		root: Entity,
		routes: &[FwdPath],
	) -> Result<Vec<Bytes>> {
		let server = PackageServer::boot(world, root).await?;
		let shots = Self::shoot(&server.url, routes).await;
		server.stop().await;
		shots
	}

	/// One browser session over `routes` of the server at `url`.
	async fn shoot(url: &str, routes: &[FwdPath]) -> Result<Vec<Bytes>> {
		let page = DrivenPage::new().await?;
		page.set_viewport(Self::VIEWPORT.0, Self::VIEWPORT.1)
			.await?;
		let mut shots = Vec::with_capacity(routes.len());
		for route in routes {
			page.navigate(&format!("{url}{}", route.with_leading_slash()))
				.await?;
			shots.push(
				page.screenshot_with_options(&ScreenshotOptions::full_page())
					.await?,
			);
		}
		page.kill().await?;
		shots.xok()
	}

	/// The delta of two pngs of one page as a png as large as the larger:
	/// each pixel that changed in [`CHANGED`](Self::CHANGED), each kept
	/// faded toward white so the changes stand out.
	///
	/// ## Errors
	/// Errors where either does not decode as an image.
	pub fn delta(before: &[u8], after: &[u8]) -> Result<Bytes> {
		let (before, after) = (
			image::load_from_memory(before)?.to_rgba8(),
			image::load_from_memory(after)?.to_rgba8(),
		);
		let pixel = |image: &RgbaImage, x: u32, y: u32| {
			image
				.get_pixel_checked(x, y)
				.copied()
				.unwrap_or(Rgba([0; 4]))
		};
		let delta = RgbaImage::from_fn(
			before.width().max(after.width()),
			before.height().max(after.height()),
			|x, y| {
				let (from, to) = (pixel(&before, x, y), pixel(&after, x, y));
				match from == to {
					true => {
						let [red, green, blue, _] = to.0;
						let luma = (red as u32 * 3
							+ green as u32 * 6 + blue as u32)
							/ 10;
						let faded = (191 + luma / 4) as u8;
						Rgba([faded, faded, faded, 255])
					}
					false => Self::CHANGED,
				}
			},
		);
		let mut png = Vec::new();
		delta.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)?;
		Bytes::from(png).xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn png(pixels: &[[u8; 4]]) -> Vec<u8> {
		let image = RgbaImage::from_fn(pixels.len() as u32, 1, |x, _| {
			Rgba(pixels[x as usize])
		});
		let mut png = Vec::new();
		image
			.write_to(&mut Cursor::new(&mut png), ImageFormat::Png)
			.unwrap();
		png
	}

	/// A changed pixel is marked, a kept one faded, and the delta is as
	/// large as the larger capture.
	#[beet::test]
	fn marks_each_changed_pixel() {
		let delta = PageShots::delta(
			&png(&[[0, 0, 0, 255], [10, 10, 10, 255]]),
			&png(&[[0, 0, 0, 255], [200, 10, 10, 255], [0, 0, 0, 255]]),
		)
		.unwrap();
		let delta = image::load_from_memory(&delta).unwrap().to_rgba8();
		delta.width().xpect_eq(3);
		(*delta.get_pixel(0, 0)).xpect_eq(Rgba([191, 191, 191, 255]));
		(*delta.get_pixel(1, 0)).xpect_eq(PageShots::CHANGED);
		(*delta.get_pixel(2, 0)).xpect_eq(PageShots::CHANGED);
	}
}
