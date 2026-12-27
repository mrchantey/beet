use super::*;
use beet_core::prelude::*;
use bevy::app::PluginGroupBuilder;

/// The part of bevy's render stack a [`SurfacePresenter`] needs: a renderer,
/// its assets and shaders, cameras and the camera driven graph, the ui pipeline
/// a gpu paints a page's list with, then [`WindowSurfacePlugin`]. No scene, no
/// sprite, and none of `bevy_ui`'s own plugins, its layout, focus or picking.
///
/// Added beside a runner and the time and task pool plugins every app has, ie
/// [`MinimalPlugins`], and before any plugin reading what it adds. Without an
/// event loop a window is one the runtime gives a handle itself, ie one on a
/// machine's own screen, and any other surface is presented on an image.
pub struct SurfaceRenderPlugins;

impl PluginGroup for SurfaceRenderPlugins {
	fn build(self) -> PluginGroupBuilder {
		PluginGroupBuilder::start::<Self>()
			.add(bevy::transform::TransformPlugin)
			.add(bevy::input::InputPlugin)
			// a window is a page's surface, opened by what shows the page and
			// never by the plugin, and its closing is the runtime's to answer
			.add(bevy::window::WindowPlugin {
				primary_window: None,
				exit_condition: bevy::window::ExitCondition::DontExit,
				..default()
			})
			.add(AssetPlugin::default())
			.add(bevy::render::RenderPlugin::default())
			.add(bevy::image::ImagePlugin::default())
			.add(bevy::mesh::MeshPlugin)
			.add(bevy::camera::CameraPlugin)
			.add(bevy::core_pipeline::CorePipelinePlugin)
			// the pipeline a gpu paints a page's list with, and none of
			// `bevy_ui`'s own plugin
			.add(bevy::image::TextureAtlasPlugin)
			.add(bevy::ui_render::UiRenderPlugin)
			.add(WindowSurfacePlugin)
	}
}
