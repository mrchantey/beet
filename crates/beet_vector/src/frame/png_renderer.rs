//! [`PngRenderer`], a tree's picture answered as `image/png`.
use crate::prelude::*;
use beet_net::prelude::*;
use core::time::Duration;

/// The params a png render reads, on every scene route so `--help` lists
/// them: one frame, or a sheet of them.
#[derive(Debug, Default, Clone, Reflect)]
pub struct TimelineFrameParams {
	/// The instant a png frame shows, unit suffixed, ie `--time=1.2s`;
	/// repeated, a sheet of frames at each; unset, `0s`.
	pub time: Vec<Duration>,
	/// A sheet of png frames this far apart through the timeline, ie
	/// `--interval=250ms`.
	pub interval: Option<Duration>,
	/// The width of a png frame in pixels; unset, 1280, or 480 on a sheet.
	pub width: Option<u32>,
	/// The height of a png frame in pixels; unset, as its picture's aspect
	/// makes it.
	pub height: Option<u32>,
	/// How many png frames a sheet's row holds; unset, 4.
	pub columns: Option<u32>,
}

impl TimelineFrameParams {
	/// The sheet these params ask for, `None` for one frame: several times,
	/// or a frame each `interval` through `duration`.
	pub fn sheet(&self, duration: Duration) -> Option<TimelineFrameSheet> {
		let sheet = match (self.time.as_slice(), self.interval) {
			([_, _, ..], _) => {
				TimelineFrameSheet::new(self.time.iter().copied())
			}
			(_, Some(interval)) => {
				TimelineFrameSheet::every(interval, duration)
			}
			_ => return None,
		};
		self.columns
			.map_or(sheet.clone(), |columns| sheet.with_columns(columns))
			.xsome()
	}

	/// The instant one frame shows.
	pub fn time(&self) -> Duration {
		self.time.first().copied().unwrap_or_default()
	}

	/// How large each frame is drawn, `default_width` wide where neither
	/// side is set.
	pub fn fit(&self, default_width: u32) -> RasterFit {
		match (self.width, self.height) {
			(Some(width), Some(height)) => {
				RasterFit::Within(UVec2::new(width, height))
			}
			(None, Some(height)) => RasterFit::Height(height),
			(width, None) => RasterFit::Width(width.unwrap_or(default_width)),
		}
	}
}

/// Answers `image/png`, a tree's outermost `<svg>` drawn by
/// [`TimelineRenderer`]: one timeline frame, or a sheet of them where the
/// request asks for several ([`TimelineFrameParams`]), in the scheme it
/// pins (`--color-scheme`). Its instants are of the timeline the site
/// above the picture was baked into ([`BakedTimeline`]), and with none every
/// frame is the picture as it is. So `beet render --accept=image/png` draws a
/// picture, and a served route answers the same frame to a client accepting
/// `image/png`. A tree with no `<svg>` is refused with `406`.
#[derive(Debug, Default, Clone)]
pub struct PngRenderer;

impl DocRenderer for PngRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Png] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		let params = cx.request.parse_params::<TimelineFrameParams>()?;
		let Some(mut picture) = TimelinePicture::in_tree(cx.world, cx.entity)?
		else {
			return Err(BevyError::from(HttpError::new(
				StatusCode::NOT_ACCEPTABLE,
				"the page holds no `<svg>` to draw as `image/png`",
			))
			.into());
		};
		if let Some(scheme) = ColorSchemeParams::of(cx.request) {
			picture = picture.with_scheme(scheme);
		}
		let sheet = params.sheet(picture.duration());
		let width = match sheet {
			Some(_) => TimelineFrameSheet::WIDTH,
			None => TimelineRenderer::WIDTH,
		};
		let renderer =
			TimelineRenderer::of(picture).with_fit(params.fit(width));
		let raster = match sheet {
			Some(sheet) => renderer.sheet(cx.world, &sheet)?,
			None => renderer.frame(cx.world, params.time())?,
		};
		MediaBytes::new(MediaType::Png, raster.to_png()?).xok()
	}
}

impl Installer for PngRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}
