//! [`AnimatedSvgRenderer`], a tree's picture answered as `image/svg+xml`.
use super::*;
use crate::prelude::*;
use beet_net::prelude::*;

/// Answers `image/svg+xml`, a tree's outermost `<svg>` written as an
/// [`AnimatedSvg`] playing the timeline the site above it was baked into
/// ([`BakedTimeline`]), in the scheme the request pins (`--color-scheme`) and
/// the form it chooses (`--svg-animation`, [`SvgAnimationParams`]). So
/// `beet render --accept=image/svg+xml` writes a picture's animated svg,
/// and a served route answers the same to a client accepting it. A tree with
/// no `<svg>` is refused with `406`.
#[derive(Debug, Default, Clone)]
pub struct AnimatedSvgRenderer;

impl DocRenderer for AnimatedSvgRenderer {
	fn media_types(&self) -> Vec<MediaType> { vec![MediaType::Svg] }

	fn render(
		&mut self,
		cx: &mut RenderContext,
	) -> Result<MediaBytes, RenderError> {
		let Some(mut picture) = TimelinePicture::in_tree(cx.world, cx.entity)?
		else {
			return Err(BevyError::from(HttpError::new(
				StatusCode::NOT_ACCEPTABLE,
				"the page holds no `<svg>` to write as `image/svg+xml`",
			))
			.into());
		};
		if let Some(scheme) = ColorSchemeParams::of(cx.request) {
			picture = picture.with_scheme(scheme);
		}
		let svg = AnimatedSvg::of(picture)
			.with_animation(SvgAnimationParams::of(cx.request)?)
			.write(cx.world)?;
		MediaBytes::new_string(MediaType::Svg, svg).xok()
	}
}

impl Installer for AnimatedSvgRenderer {
	fn install(self, app: &mut App) { DocRenderers::register_on(app, self); }
}
