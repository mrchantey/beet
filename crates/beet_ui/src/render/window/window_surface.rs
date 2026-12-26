use super::*;
use beet_core::prelude::*;
use bevy::render::ExtractSchedule;
use bevy::render::RenderApp;
use bevy::render::camera::extract_cameras;
use bevy::window::Window;

/// The single plugin a page in a window adds: a live page of pixels
/// ([`PixelSurfacePlugin`]), its input the messages a window writes, shown on
/// the screen.
///
/// It presents every [`PixelBuffer`] beside a [`SurfacePresenter`], one on a
/// [`Window`] kept the window's size and scale.
///
/// Added after the render stack ([`SurfaceRenderPlugins`], or bevy's
/// `DefaultPlugins`); without one nothing is presented.
#[derive(Default)]
pub struct WindowSurfacePlugin;

impl Plugin for WindowSurfacePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			PixelSurfacePlugin,
			bevy::clipboard::ClipboardPlugin,
		)>()
			.add_message::<bevy::window::WindowOccluded>()
			.add_message::<bevy::window::WindowFocused>()
			.register_type::<SurfacePainter>()
			.add_systems(
				PreUpdate,
				(
					fit_window_surfaces,
					SurfacePainter::choose,
					// a paste is a view's to take as any key is
					paste_into_windows.before(crate::view::ViewInputSet),
				),
			);
		if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
			render_app.add_systems(
				ExtractSchedule,
				SurfacePresenter::activate_extracted
					.before(extract_cameras)
					.ambiguous_with_all(),
			);
			PixelTexture::install(render_app);
		}
		GpuPaint::install(app);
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

/// Present where the runtime opens windows, an event loop owning the process:
/// inserted by the runtime that adds one beside [`WindowSurfacePlugin`]. Without
/// it a spawned [`Window`] is shown nowhere.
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

/// A page presented on an image, what a window shows but for its swapchain, so
/// no display is needed but a gpu adapter is, a software one doing.
#[cfg(all(test, feature = "template", feature = "raster"))]
mod test {
	use crate::prelude::*;
	use crate::style::properties::*;
	use crate::style::*;
	use beet_core::prelude::*;
	use bevy::asset::RenderAssetUsages;
	use bevy::camera::RenderTarget;
	use bevy::image::Image;
	use bevy::math::IRect;
	use bevy::math::IVec2;
	use bevy::math::URect;
	use bevy::math::UVec2;
	use bevy::render::render_resource::TextureFormat;
	use bevy::render::render_resource::TextureUsages;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::render::view::screenshot::ScreenshotCaptured;

	/// The size of the page.
	const SIZE: UVec2 = UVec2::new(320, 200);

	/// Marks the button whose text a case changes.
	#[derive(Component)]
	struct Counter;

	fn page() -> impl Bundle {
		rsx! {
			<main>
				<h1>"Presented"</h1>
				<p>"A page of text long enough to wrap onto a second line at this width."</p>
				<button {Counter}>"counted 0"</button>
			</main>
		}
	}

	/// What each primitive a page paints meets the edge of another with: borders
	/// whole, uneven and seen through, rounded and square, boxes stacked and
	/// clipped by a scroll container, a drawing, and a picture at its size,
	/// larger and smaller.
	fn gallery() -> impl Bundle {
		let picture = PixelFrame::new(
			UVec2::new(16, 16),
			(0..256u32)
				.flat_map(|index| {
					[index as u8, 90, 255 - index as u8, 128 + index as u8 / 2]
				})
				.collect(),
		)
		.unwrap();
		let frames = [16., 40., 7.].map(|size| {
			let picture = picture.clone();
			rsx! {
				<img {picture} {inline_class![
					(Width, Length::Px(size)),
					(Height, Length::Px(size)),
				]}/>
			}
		});
		rsx! {
			<main>
				<h1>"Gallery"</h1>
				<button class="btn-outlined">"Rounded"</button>
				<div {inline_class![
					(PositionProp, Position::Absolute),
					(InsetTop, Length::Px(70.)),
					(InsetLeft, Length::Px(90.)),
					(ZIndexProp, 1),
					(BackgroundColor, Color::srgba(0.1, 0.7, 0.3, 0.6)),
				]}>"Stacked"</div>
				<blockquote>"One edge"</blockquote>
				<div {inline_class![
					(BorderWidth, Length::Px(5.)),
					(BorderColorProp, Color::srgba(0.1, 0.2, 0.9, 0.5)),
					(BackgroundColor, Color::srgba(0.9, 0.2, 0.1, 0.3)),
				]}>"Seen through"</div>
				<svg viewBox="0 0 100 50">
					<circle cx="25" cy="25" r="20" fill="#d04020"/>
					<path d="M50 5 L95 45 L50 45 Z" fill="none" stroke="#2040d0" stroke-width="3"/>
				</svg>
				{frames.to_vec()}
				<ul {inline_class![
					(MaxHeight, Length::Rem(4.)),
					(OverflowYProp, Overflow::Auto),
				]}>
					<li>"first"</li><li>"second"</li><li>"third"</li><li>"fourth"</li>
				</ul>
			</main>
		}
	}

	/// `page` presented by `painter` on an image `size` large at `scale`,
	/// stepped until shown.
	fn presented(
		page: impl Bundle,
		painter: SurfacePainter,
		size: UVec2,
		scale: f32,
	) -> (App, Entity, Handle<Image>) {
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
				painter,
				RenderTarget::Image(image.clone().into()),
				SurfaceRef::self_referential(),
				page,
			))
			.id();
		step_until(&mut app, |app| frame_count(app, surface) > 0);
		(app, surface, image)
	}

	#[track_caller]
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

	/// The image as the gpu holds it, in straight rgba, asked for as late in
	/// an update as a task may, when every page of it is painted.
	fn read_back(app: &mut App, image: &Handle<Image>) -> Vec<u8> {
		let captured = Store::<Option<Vec<u8>>>::default();
		let mut asked = Some(image.clone());
		app.add_systems(Last, move |mut commands: Commands| {
			let Some(image) = asked.take() else { return };
			commands.spawn(Screenshot::image(image)).observe(
				move |ev: On<ScreenshotCaptured>| {
					captured.set(Some(
						ev.image
							.clone()
							.try_into_dynamic()
							.unwrap()
							.to_rgba8()
							.into_raw(),
					));
				},
			);
		});
		step_until(app, |_| captured.get().is_some());
		captured.get().unwrap()
	}

	/// The boxes about each rounded corner a surface painted, where alone two
	/// painters may cover a pixel differently.
	fn corners(app: &App, surface: Entity) -> Vec<IRect> {
		let around = |rect: IRect, radii: [f32; 4]| {
			let limit = rect.size().min_element() / 2;
			[
				(rect.min, IVec2::new(1, 1)),
				(IVec2::new(rect.max.x, rect.min.y), IVec2::new(-1, 1)),
				(rect.max, IVec2::new(-1, -1)),
				(IVec2::new(rect.min.x, rect.max.y), IVec2::new(1, -1)),
			]
			.into_iter()
			.zip(radii)
			.filter(|(_, radius)| *radius > 0.)
			.map(move |((corner, inward), radius)| {
				let radius = (radius as i32).min(limit) + 1;
				IRect::from_corners(corner, corner + inward * radius)
			})
			.collect::<Vec<_>>()
		};
		app.world()
			.get::<PixelBuffer>(surface)
			.unwrap()
			.painted()
			.unwrap()
			.paints()
			.flat_map(|paint| match paint.primitive {
				Primitive::Rect { rect, radii, .. } => around(rect, radii),
				Primitive::Ring {
					outer, outer_radii, ..
				} => around(outer, outer_radii),
				_ => Vec::new(),
			})
			.collect()
	}

	fn painted(app: &App, surface: Entity) -> Vec<u8> {
		app.world().get::<PixelBuffer>(surface).unwrap().to_rgba()
	}

	/// A surface at rest is shown no frame, whoever paints it, and each change
	/// shows one: text, then the pixels of a picture written in place.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn window_shows_only_what_changed() {
		for painter in [SurfacePainter::Raster, SurfacePainter::Gpu] {
			let picture =
				PixelFrame::filled(UVec2::splat(24), [200, 0, 0, 255]);
			let (mut app, surface, image) = presented(
				rsx! { <div><img {picture}/>{page()}</div> },
				painter,
				SIZE,
				1.,
			);
			let before = frame_count(&app, surface);
			for _ in 0..10 {
				app.update();
			}
			frame_count(&app, surface).xpect_eq(before);

			let shows_change = |app: &mut App, count: u64| {
				step_until(app, |app| frame_count(app, surface) >= count);
				app.update();
				frame_count(app, surface).xpect_eq(count);
				let shown = read_back(app, &image);
				// a screenshot is a frame of its own
				shown
					.iter()
					.zip(painted(app, surface))
					.map(|(shown, painted)| shown.abs_diff(painted))
					.max()
					.unwrap()
					.xpect_less_or_equal_to(2);
				frame_count(app, surface)
			};
			let button = app
				.world_mut()
				.query_filtered::<&Children, With<Counter>>()
				.single(app.world())
				.unwrap()[0];
			app.world_mut()
				.entity_mut(button)
				.insert(Value::from("counted 1"));
			let count = shows_change(&mut app, before + 1);

			app.world_mut()
				.query::<&mut PixelFrame>()
				.single_mut(app.world_mut())
				.unwrap()
				.copy_from(
					URect::new(4, 5, 9, 12),
					&[0, 90, 200, 255].repeat(35),
				)
				.unwrap();
			shows_change(&mut app, count + 1);
		}
	}

	/// A gpu paints the list as the rasterizer does: within two levels of a
	/// channel everywhere, at every straight edge, clip and glyph, but for the
	/// antialiasing of a rounded corner.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_paints_as_the_rasterizer() {
		for scale in [1., 2.] {
			let size = (UVec2::new(320, 560).as_vec2() * scale).as_uvec2();
			let [rastered, painted] =
				[SurfacePainter::Raster, SurfacePainter::Gpu].map(|painter| {
					let (mut app, surface, image) =
						presented(gallery(), painter, size, scale);
					app.world()
						.get::<PixelBuffer>(surface)
						.unwrap()
						.is_rastered()
						.xpect_eq(painter == SurfacePainter::Raster);
					let shown = read_back(&mut app, &image);
					(shown, corners(&app, surface))
				});
			let (corners, rastered, painted) =
				(rastered.1, rastered.0, painted.0);
			let width = size.x as usize;
			let apart = rastered
				.chunks_exact(4)
				.zip(painted.chunks_exact(4))
				.enumerate()
				.map(|(index, (left, right))| {
					let apart = left
						.iter()
						.zip(right)
						.map(|(left, right)| left.abs_diff(*right))
						.max()
						.unwrap();
					let position = IVec2::new(
						(index % width) as i32,
						(index / width) as i32,
					);
					(position, apart)
				})
				.filter(|(position, apart)| {
					*apart > 2
						&& !corners.iter().any(|corner| {
							position.cmpge(corner.min).all()
								&& position.cmplt(corner.max).all()
						})
				})
				.collect::<Vec<_>>();
			let raster =
				|pixels: &[u8]| Raster::from_rgba(size, pixels).unwrap();
			let (rastered, painted) = (raster(&rastered), raster(&painted));
			let agreement = rastered.agreement(&painted).unwrap();
			apart.xpect_empty();
			agreement.agrees_as_shapes().xpect_true();
		}
	}
}
