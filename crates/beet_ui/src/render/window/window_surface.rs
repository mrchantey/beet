use super::*;
use crate::prelude::DocumentUiPlugin;
use crate::prelude::RealtimeParsePlugin;
use crate::prelude::SurfaceInputPlugin;
use beet_core::prelude::*;
use bevy::render::RenderApp;
use bevy::window::Window;
use bevy::window::WindowCloseRequested;

/// The single plugin a page in a window adds, the windowed twin of
/// `CharcellTuiPlugin`: the pixel render pipeline ([`PixelPlugin`]) with
/// per-frame repaint ([`RealtimeParsePlugin`]), the reactive document chain
/// ([`DocumentUiPlugin`]) and what a page needs to be used
/// ([`SurfaceInputPlugin`]), which reads the messages a window writes as they
/// are.
///
/// It presents every [`PixelBuffer`] beside a [`SurfacePresenter`], one on a
/// [`Window`] kept the window's size and scale.
///
/// The last window showing a surface being closed ends the runtime, as Ctrl+c
/// does on a terminal.
///
/// Added after the render stack ([`SurfaceRenderPlugins`], or bevy's
/// `DefaultPlugins`); without one nothing is presented.
#[derive(Default)]
pub struct WindowSurfacePlugin;

impl Plugin for WindowSurfacePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			PixelPlugin,
			RealtimeParsePlugin,
			DocumentUiPlugin,
			SurfaceInputPlugin,
		)>()
		.add_message::<bevy::window::WindowOccluded>()
		.add_message::<bevy::window::WindowFocused>()
		.add_message::<WindowCloseRequested>()
		.add_systems(PreUpdate, fit_window_surfaces)
		// after the paint, which `RealtimeParsePlugin` runs after `Update`
		.add_systems(PostUpdate, SurfacePresenter::activate)
		.add_systems(Last, exit_on_last_close);
		if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
			SurfaceTexture::install(render_app);
		}
	}

	fn finish(&self, app: &mut App) {
		// every plugin that adds one has by now
		let Some(waker) = app.world().get_resource::<FrameWaker>().cloned()
		else {
			return;
		};
		if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
			render_app.insert_resource(waker);
		}
	}
}

/// Present where the runtime opens windows, an event loop owning the process,
/// inserted with the plugin that is one. Without it a spawned [`Window`] is
/// shown nowhere.
#[derive(Debug, Default, Clone, Copy, Resource)]
pub struct OpensWindows;

/// System: a window's surface takes its physical size and its scale factor,
/// so a css px is the same size on every screen and each of its pixels is one
/// of the screen's.
fn fit_window_surfaces(
	mut surfaces: Query<
		(&Window, &mut PixelBuffer, &mut SurfaceMetrics),
		Or<(Changed<Window>, Added<PixelBuffer>)>,
	>,
) {
	for (window, mut buffer, mut metrics) in surfaces.iter_mut() {
		let size = window.physical_size();
		// a minimized window keeps the page as it was laid out
		if size.min_element() > 0 && size != buffer.size() {
			buffer.resize(size);
		}
		metrics.set_if_neq(PixelBuffer::metrics(window.scale_factor()));
	}
}

/// System: the runtime ends as the last window showing a surface is asked to
/// close.
fn exit_on_last_close(
	mut requests: MessageReader<WindowCloseRequested>,
	surfaces: Query<Entity, (With<Window>, With<SurfacePresenter>)>,
	mut exit: MessageWriter<AppExit>,
) {
	let closing = requests
		.read()
		.map(|request| request.window)
		.collect::<HashSet<_>>();
	if surfaces.iter().any(|surface| closing.contains(&surface))
		&& surfaces.iter().all(|surface| closing.contains(&surface))
	{
		exit.write(AppExit::Success);
	}
}

/// A page presented on an image, which every case here runs without a display:
/// what a window shows but for its swapchain. Each needs a gpu adapter, a
/// software one doing.
#[cfg(all(test, feature = "template", feature = "raster"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use bevy::asset::RenderAssetUsages;
	use bevy::camera::RenderTarget;
	use bevy::image::Image;
	use bevy::math::UVec2;
	use bevy::render::render_resource::TextureFormat;
	use bevy::render::render_resource::TextureUsages;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::render::view::screenshot::ScreenshotCaptured;

	/// The css px of every page here.
	const EXTENT: UVec2 = UVec2::new(320, 200);

	/// How many times the page's counter was pressed.
	#[derive(Component)]
	struct Shown;

	fn page() -> impl Bundle {
		rsx! {
			<main>
				<h1>"Presented"</h1>
				<p>"A page of text long enough to wrap onto a second line at this width."</p>
				<button {Shown}>"counted 0"</button>
			</main>
		}
	}

	/// `page` presented on an image at `scale`, stepped until shown.
	fn presented(scale: f32) -> (App, Entity, Handle<Image>) {
		let size = (EXTENT.as_vec2() * scale).as_uvec2();
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			SurfaceRenderPlugins,
			BsxDefaultsPlugin,
			material::MaterialStylePlugin::default(),
		));
		app.finish();
		app.cleanup();
		let mut image = Image::new_target_texture(
			size.x,
			size.y,
			TextureFormat::Bgra8UnormSrgb,
			None,
		);
		image.asset_usage = RenderAssetUsages::RENDER_WORLD;
		image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
		let image = app.world_mut().resource_mut::<Assets<Image>>().add(image);
		let surface = app
			.world_mut()
			.spawn((
				PixelBuffer::new(size, PixelFormat::Bgra8888),
				PixelBuffer::metrics(scale),
				SurfacePresenter::default(),
				RenderTarget::Image(image.clone().into()),
				SurfaceRef::self_referential(),
				page(),
			))
			.id();
		step_until(&mut app, |app| frame_count(app, surface) > 0);
		(app, surface, image)
	}

	fn step_until(app: &mut App, mut done: impl FnMut(&App) -> bool) {
		for _ in 0..200 {
			app.update();
			if done(app) {
				return;
			}
		}
		panic!("never presented");
	}

	fn frame_count(app: &App, surface: Entity) -> u64 {
		app.world()
			.get::<SurfacePresenter>(surface)
			.unwrap()
			.frame_count()
	}

	/// The image as the gpu holds it, in straight rgba.
	fn read_back(app: &mut App, image: &Handle<Image>) -> Vec<u8> {
		let captured = Store::<Option<Vec<u8>>>::default();
		app.world_mut()
			.spawn(Screenshot::image(image.clone()))
			.observe(move |ev: On<ScreenshotCaptured>| {
				captured.set(Some(
					ev.image
						.clone()
						.try_into_dynamic()
						.unwrap()
						.to_rgba8()
						.into_raw(),
				));
			});
		step_until(app, |_| captured.get().is_some());
		captured.get().unwrap()
	}

	fn painted(app: &App, surface: Entity) -> Vec<u8> {
		app.world().get::<PixelBuffer>(surface).unwrap().to_rgba()
	}

	/// The png renderer's own picture of the page.
	fn rendered(scale: f32) -> Vec<u8> {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			PixelPlugin,
			ParsePlugin,
			DocumentUiPlugin,
			BsxDefaultsPlugin,
			material::MaterialStylePlugin::default(),
		));
		app.update();
		let entity = app.world_mut().spawn(page()).id();
		let size = (EXTENT.as_vec2() * scale).as_uvec2();
		let request = RequestParts::get("/")
			.with_param("pixel-width", size.x.to_string())
			.with_param("pixel-height", size.y.to_string())
			.with_param("pixel-scale", scale.to_string());
		PixelParams::paint(app.world_mut(), entity, &request)
			.unwrap()
			.to_rgba()
	}

	/// The gpu shows exactly the pixels the page was painted in, which are
	/// the png renderer's, at one device pixel to the css px and at two.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn window_shows_the_page_as_rendered() {
		for scale in [1., 2.] {
			let (mut app, surface, image) = presented(scale);
			let shown = read_back(&mut app, &image);
			(shown == painted(&app, surface)).xpect_true();
			(shown == rendered(scale)).xpect_true();
			// not a blank that agrees with a blank
			shown.chunks(4).any(|pixel| pixel[0] < 128).xpect_true();
		}
	}

	/// A surface at rest is shown no frame, and a change shows one, uploading
	/// what it repainted alone.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn window_shows_only_what_changed() {
		let (mut app, surface, image) = presented(1.);
		let before = frame_count(&app, surface);
		for _ in 0..10 {
			app.update();
		}
		frame_count(&app, surface).xpect_eq(before);

		let button = app
			.world_mut()
			.query_filtered::<&Children, With<Shown>>()
			.single(app.world())
			.unwrap()[0];
		app.world_mut()
			.entity_mut(button)
			.insert(Value::from("counted 1"));
		step_until(&mut app, |app| frame_count(app, surface) > before);
		app.update();
		frame_count(&app, surface).xpect_eq(before + 1);
		let shown = read_back(&mut app, &image);
		(shown == painted(&app, surface)).xpect_true();
	}
}
