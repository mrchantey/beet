use super::*;
#[cfg(feature = "surface_input")]
use crate::prelude::DocumentUiPlugin;
#[cfg(feature = "surface_input")]
use crate::prelude::RealtimeParsePlugin;
#[cfg(feature = "surface_input")]
use crate::prelude::SurfaceInputPlugin;
use crate::style::ResolveStylesSet;
use beet_core::prelude::*;
use bevy::math::UVec2;

/// The single plugin a live page of pixels adds, wherever its pixels go, the twin
/// of a terminal's `CharcellTuiPlugin`: the pixel render pipeline
/// ([`PixelPlugin`]) with per-frame repaint ([`RealtimeParsePlugin`]), the
/// reactive document chain ([`DocumentUiPlugin`]) and what a page needs to be
/// used ([`SurfaceInputPlugin`]), driven by bevy's input messages as they come.
#[cfg(feature = "surface_input")]
#[derive(Default)]
pub struct PixelSurfacePlugin;

#[cfg(feature = "surface_input")]
impl Plugin for PixelSurfacePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			PixelPlugin,
			RealtimeParsePlugin,
			DocumentUiPlugin,
			SurfaceInputPlugin,
		)>();
	}
}

/// Pixel surfaces: the shared [`SurfaceLayoutPlugin`] with each
/// [`PixelBuffer`] synced, its `<svg>`s read into drawings and under `images`
/// its `<img>`s loaded before the layout sizes them, and painted in [`PixelRenderSet`].
#[derive(Default)]
pub struct PixelPlugin;

impl Plugin for PixelPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<SurfaceLayoutPlugin>()
			.register_type::<PixelFormat>()
			.add_systems(
				PostParseTree,
				sync_surface::<PixelBuffer>.in_set(SyncSurfaceSet),
			)
			// a drawing reads the looks the cascade gives its shapes, and
			// the layout sizes its `<svg>` by its view
			.add_systems(
				PostParseTree,
				attach_svg_drawings
					.run_if(svg_drawings_may_have_changed)
					.after(ResolveStylesSet)
					.before(SurfaceLayoutSet),
			)
			.configure_sets(
				PostParseTree,
				PixelRenderSet.after(SurfaceLayoutSet),
			)
			.add_systems(
				PostParseTree,
				paint_pixels
					.run_if(surfaces_changed.or_eager(pixels_unpainted))
					.in_set(PixelRenderSet),
			);
		#[cfg(feature = "images")]
		app.install_types::<crate::prelude::ImageElementPlugin>();
	}
}

/// [`PostParseTree`] set painting every [`PixelBuffer`], after its layout.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct PixelRenderSet;

impl SurfaceExtent for PixelBuffer {
	fn extent(&self) -> UVec2 { self.size() }
}
