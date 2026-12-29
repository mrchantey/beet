use super::*;
use beet_core::prelude::*;
use bevy::render::ExtractSchedule;
use bevy::render::Render;
use bevy::render::RenderApp;
use bevy::render::RenderSystems;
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
			.add_message::<bevy::window::WindowResized>()
			.register_required_components::<Window, crate::prelude::Keyboard>()
			.register_type::<SurfacePainter>()
			.add_systems(
				PreUpdate,
				(
					fit_window_surfaces,
					SurfacePainter::choose,
					// a paste is a view's to take as any key is
					paste_into_windows
						.in_set(crate::prelude::DriverInputSet),
				),
			);
		if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
			render_app
				.add_systems(
					ExtractSchedule,
					SurfacePresenter::activate_before_extract
						.before(extract_cameras)
						.ambiguous_with_all(),
				)
				.add_systems(
					Render,
					PresentedFrames::wake_where_owed
						.in_set(RenderSystems::Cleanup),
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
	use crate::render::window::gpu_paint::FaceAtlases;
	use crate::style::properties::*;
	use crate::style::*;
	use beet_core::prelude::*;
	use bevy::asset::AssetId;
	use bevy::asset::RenderAssetUsages;
	use bevy::camera::Camera;
	use bevy::camera::RenderTarget;
	use bevy::ecs::entity::EntityHash;
	use bevy::image::Image;
	use bevy::math::IVec2;
	use bevy::math::URect;
	use bevy::math::UVec2;
	use bevy::render::RenderApp;
	use bevy::render::render_asset::RenderAssets;
	use bevy::render::render_phase::ViewSortedRenderPhases;
	use bevy::render::render_resource::TextureFormat;
	use bevy::render::render_resource::TextureUsages;
	use bevy::render::renderer::RenderDevice;
	use bevy::render::texture::GpuImage;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::render::view::screenshot::ScreenshotCaptured;
	use bevy::shader::Shader;
	use bevy::ui_render::TransparentUi;
	use bevy::window::WindowResized;
	use core::hash::BuildHasher;

	/// The size of the page.
	const SIZE: UVec2 = UVec2::new(320, 200);

	/// Marks the button whose text a case changes.
	#[derive(Component)]
	struct Counter;

	/// Marks the element a case scrolls.
	#[derive(Component)]
	struct Scroller;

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

	/// Where a surface showed other than what the rasterizer paints.
	fn differences(app: &App, surface: Entity, shown: &[u8]) -> Vec<IVec2> {
		app.world()
			.get::<PixelBuffer>(surface)
			.unwrap()
			.xmap(|buffer| SurfacePainter::differences(buffer, shown))
	}

	/// The textures a gpu paints from, by id.
	fn paint_textures(app: &App) -> HashSet<AssetId<Image>> {
		app.sub_app(RenderApp)
			.world()
			.resource::<RenderAssets<GpuImage>>()
			.iter()
			.filter(|(_, image)| {
				image.texture_descriptor.label == Some("surface_paint")
			})
			.map(|(id, _)| id)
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
		for painter in [SurfacePainter::Cpu, SurfacePainter::Gpu] {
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
				match painter {
					SurfacePainter::Gpu => {
						differences(app, surface, &shown).xpect_empty();
					}
					_ => {
						(shown == painted(app, surface)).xpect_true();
					}
				}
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
	/// channel at every straight edge, clip and glyph, and at a rounded corner
	/// as closely as two pictures of one shape agree.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_paints_as_the_rasterizer() {
		for scale in [1., 2.] {
			let size = (UVec2::new(320, 560).as_vec2() * scale).as_uvec2();
			let (mut app, surface, image) =
				presented(gallery(), SurfacePainter::Gpu, size, scale);
			let buffer = app.world().get::<PixelBuffer>(surface).unwrap();
			buffer.is_rastered().xpect_false();
			let shown = read_back(&mut app, &image);
			differences(&app, surface, &shown).xpect_empty();
			let raster =
				|pixels: &[u8]| Raster::from_rgba(size, pixels).unwrap();
			raster(&shown).xpect_agrees_with(&raster(&painted(&app, surface)));
		}
	}

	/// A grid `size` large of what a terminal's cells hold: each kind of line,
	/// a background and an ink seen through, a wide glyph, one with a mark over
	/// it, one hidden, a selection and a cursor.
	fn cells(size: UVec2) -> CellGrid {
		let color = |index: u32| {
			let shade = |step: u32| (index * step % 256) as u8;
			Color::srgba_u8(shade(37), shade(91), shade(53), 255 - shade(29))
		};
		let line = |index: u32| DecorationLine {
			underline: index % 5 == 0,
			overline: index % 7 == 0,
			line_through: index % 11 == 0,
		};
		let mut buffer = Buffer::new(size);
		for index in 0..size.element_product() {
			let position = UVec2::new(index % size.x, index / size.x);
			let symbol = match index % 13 {
				// each half of a wide glyph, the second left to the first
				3 if position.x + 1 < size.x => "中",
				4 if position.x > 0 => continue,
				6 => "e\u{301}",
				8 => " ",
				_ => "g",
			};
			let style = VisualStyle {
				foreground: (index % 3 > 0).then(|| color(index)),
				background: (index % 4 > 0).then(|| color(index + 7)),
				decoration_color: (index % 2 > 0).then(|| color(index + 3)),
				decoration_line: line(index),
				visibility: match index % 17 {
					16 => Visibility::Hidden,
					_ => Visibility::Visible,
				},
				..default()
			};
			buffer.set(position, Cell::new(symbol, style, Entity::PLACEHOLDER));
		}
		CellGrid::from_buffer(buffer)
			.with_selection(Some((UVec2::new(5, 1), UVec2::new(3, 2))))
			.with_cursor(Some(UVec2::new(1, 3)))
	}

	/// Shows `grid` in the box marked [`Scroller`], answering its subject.
	fn show_cells(app: &mut App, grid: CellGrid) -> Entity {
		let subject = app.world_mut().spawn(grid).id();
		let view = app
			.world_mut()
			.query_filtered::<Entity, With<Scroller>>()
			.single(app.world())
			.unwrap();
		app.world_mut()
			.entity_mut(view)
			.insert(<SubjectRef as Relationship>::from(subject));
		subject
	}

	/// A page with `grid` shown in the box marked [`Scroller`], clipped by the
	/// box around it and overlapped by another, as [`presented`] by a gpu.
	fn presented_cells(
		grid: CellGrid,
		scale: f32,
	) -> (App, Entity, Handle<Image>, Entity) {
		let page = rsx! {
			<main>
				<p>"Above"</p>
				<div {inline_class![
					(MaxHeight, Length::Px(130.)),
					(OverflowYProp, Overflow::Auto),
				]}><div {Scroller}/></div>
				<div {inline_class![
					(PositionProp, Position::Absolute),
					(InsetTop, Length::Px(60.)),
					(InsetLeft, Length::Px(40.)),
					(ZIndexProp, 1),
					(BackgroundColor, Color::srgba(0.1, 0.7, 0.3, 0.6)),
				]}>"Over the cells"</div>
			</main>
		};
		let size = (SIZE.as_vec2() * scale).as_uvec2();
		let (mut app, surface, image) =
			presented(page, SurfacePainter::Gpu, size, scale);
		let subject = show_cells(&mut app, grid);
		(app, surface, image, subject)
	}

	/// A gpu draws a grid's cells as the rasterizer does, at their place among
	/// the page's boxes, and again as each changes: its cursor, a row of glyphs
	/// not drawn before, its size, and nothing left on it.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_paints_cells_as_the_rasterizer() {
		for scale in [1., 2.] {
			let size = UVec2::new(29, 9);
			let (mut app, surface, image, subject) =
				presented_cells(cells(size), scale);
			let written = {
				let mut grid = cells(size);
				for (column, ch) in ('一'..).take(14).enumerate() {
					let position = UVec2::new(column as u32 * 2, 2);
					let style = VisualStyle::default();
					grid.buffer_mut().set(
						position,
						Cell::new(ch.to_string(), style, Entity::PLACEHOLDER),
					);
				}
				grid
			};
			for grid in [
				None,
				Some(cells(size).with_cursor(Some(UVec2::new(4, 0)))),
				Some(written),
				Some(cells(UVec2::new(12, 4))),
				Some(cells(UVec2::new(31, 6))),
				Some(CellGrid::new(size)),
			] {
				let count = frame_count(&app, surface);
				if let Some(grid) = grid {
					app.world_mut().entity_mut(subject).insert(grid);
				}
				step_until(&mut app, |app| frame_count(app, surface) > count);
				let shown = read_back(&mut app, &image);
				differences(&app, surface, &shown).xpect_empty();
			}
		}
	}

	/// A terminal's grid scrolled a line at a time, its cursor shown and
	/// hidden, is drawn by a gpu as the rasterizer paints it.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_scrolls_cells_as_the_rasterizer() {
		for size in [UVec2::new(80, 24), UVec2::new(160, 50)] {
			let whole = cells(size + UVec2::new(0, 4));
			let scrolled = |line: u32| {
				let mut grid = CellGrid::new(size);
				let from =
					whole.buffer().cells()[(line * size.x) as usize..].iter();
				for (index, cell) in (0..size.element_product()).zip(from) {
					let position = UVec2::new(index % size.x, index / size.x);
					grid.buffer_mut().set(position, cell.clone());
				}
				grid.with_cursor((line % 2 > 0).then_some(size - UVec2::ONE))
			};
			let (mut app, surface, image) = presented(
				rsx! { <div {Scroller}/> },
				SurfacePainter::Gpu,
				size * BitmapFace::Fixed10x20.cell_size(),
				1.,
			);
			let subject = show_cells(&mut app, scrolled(0));
			for line in 1..5 {
				let count = frame_count(&app, surface);
				step_until(&mut app, |app| frame_count(app, surface) > count);
				let shown = read_back(&mut app, &image);
				differences(&app, surface, &shown).xpect_empty();
				app.world_mut().entity_mut(subject).insert(scrolled(line));
			}
		}
	}

	/// `count` characters the face draws, from the `first`th, each two columns
	/// wide, in a grid 29 columns wide.
	fn wide_cells(first: usize, count: usize) -> CellGrid {
		const ACROSS: usize = 14;
		let rows = count.div_ceil(ACROSS) as u32;
		let mut grid = CellGrid::new(UVec2::new(29, rows));
		let glyph = |symbol: &str| BitmapFace::Fixed10x20.glyph(symbol, 2);
		let drawn = ('一'..)
			.map(String::from)
			.filter(|symbol| glyph(symbol) != glyph("🦀"));
		for (index, symbol) in drawn.skip(first).take(count).enumerate() {
			let position = UVec2::new(
				(index % ACROSS) as u32 * 2,
				(index / ACROSS) as u32,
			);
			let style = VisualStyle::default();
			let cell = Cell::new(symbol, style, Entity::PLACEHOLDER);
			grid.buffer_mut().set(position, cell);
		}
		grid
	}

	/// The pixels high the texture of the page's one face is.
	fn face_height(app: &App) -> u32 {
		app.sub_app(RenderApp)
			.world()
			.resource::<RenderAssets<GpuImage>>()
			.iter()
			.map(|(_, image)| image.texture_descriptor.clone())
			.filter(|texture| texture.label == Some("surface_paint"))
			.map(|texture| texture.size.height)
			.max()
			.unwrap()
	}

	/// A grid whose glyphs grow the texture of its face is drawn from the new
	/// one, the cells that did not change with the rest.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_grows_the_texture_beneath_cells() {
		let grid = wide_cells(0, 56);
		let (mut app, surface, image, subject) = presented_cells(grid, 1.);
		let count = frame_count(&app, surface);
		step_until(&mut app, |app| frame_count(app, surface) > count);
		let before = face_height(&app);
		// the first row as it was
		let count = frame_count(&app, surface);
		app.world_mut()
			.entity_mut(subject)
			.insert(wide_cells(0, 224));
		step_until(&mut app, |app| frame_count(app, surface) > count);
		face_height(&app).xpect_greater_than(before);
		let shown = read_back(&mut app, &image);
		differences(&app, surface, &shown).xpect_empty();
	}

	/// Once the texture of a face has no room left another is begun, which a
	/// line or a grid is drawn wholly from, and the one before is dropped.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_replaces_a_full_texture() {
		let (mut app, surface, image, subject) =
			presented_cells(wide_cells(0, 14), 1.);
		// two lines of glyphs, 204 wide ones
		app.sub_app_mut(RenderApp)
			.insert_resource(FaceAtlases::new(40));
		let mut textures = HashSet::new();
		for step in 0..4 {
			let count = frame_count(&app, surface);
			// half of them those of the grid before
			app.world_mut()
				.entity_mut(subject)
				.insert(wide_cells(step * 70, 140));
			step_until(&mut app, |app| frame_count(app, surface) > count);
			let shown = read_back(&mut app, &image);
			differences(&app, surface, &shown).xpect_empty();
			textures.extend(paint_textures(&app));
		}
		textures.len().xpect_greater_than(3);
		// that from before the resource was replaced, the current one and the
		// one the page's text was read from as it was begun
		paint_textures(&app).len().xpect_less_or_equal_to(3);

		// more than any texture has room for is drawn short of some, and what
		// follows whole
		for count in [420, 14] {
			let frames = frame_count(&app, surface);
			app.world_mut()
				.entity_mut(subject)
				.insert(wide_cells(0, count));
			step_until(&mut app, |app| frame_count(app, surface) > frames);
		}
		let shown = read_back(&mut app, &image);
		differences(&app, surface, &shown).xpect_empty();
	}

	/// A grid with more rows than a texture is drawn from those of it shown,
	/// wherever it is scrolled to.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_paints_part_of_a_larger_grid() {
		let (mut app, surface, image, subject) =
			presented_cells(CellGrid::new(UVec2::ONE), 1.);
		let rows = 1 + app
			.world()
			.resource::<RenderDevice>()
			.limits()
			.max_texture_dimension_2d;
		app.world_mut()
			.entity_mut(subject)
			.insert(cells(UVec2::new(8, rows)));
		let count = frame_count(&app, surface);
		step_until(&mut app, |app| frame_count(app, surface) > count);
		let shown = read_back(&mut app, &image);
		differences(&app, surface, &shown).xpect_empty();

		let scroller = app
			.world_mut()
			.query_filtered::<&ChildOf, With<Scroller>>()
			.single(app.world())
			.unwrap()
			.parent();
		let count = frame_count(&app, surface);
		app.world_mut().entity_mut(scroller).insert(ScrollPosition {
			offset: IVec2::new(0, 2009),
			..default()
		});
		step_until(&mut app, |app| frame_count(app, surface) > count);
		let shown = read_back(&mut app, &image);
		differences(&app, surface, &shown).xpect_empty();
	}

	/// The texture of a face grows for glyphs not drawn before, wide, accented
	/// and lacking, without losing the ones it held or becoming another.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_grows_the_texture_of_a_face() {
		let page =
			rsx! { <main><p>"still"</p><p {Scroller}>"plain"</p></main> };
		let (mut app, surface, image) =
			presented(page, SurfacePainter::Gpu, SIZE, 1.);
		let textures = paint_textures(&app);
		textures.len().xpect_eq(1);
		let text = app
			.world_mut()
			.query_filtered::<&Children, With<Scroller>>()
			.single(app.world())
			.unwrap()[0];
		let count = frame_count(&app, surface);
		let words = "e\u{301} ┌─┐ ⣿⠛ 🦀 "
			.chars()
			.chain(('一'..).take(90))
			.collect::<String>();
		app.world_mut()
			.entity_mut(text)
			.insert(Value::from(words.as_str()));
		step_until(&mut app, |app| frame_count(app, surface) > count);
		let shown = read_back(&mut app, &image);
		differences(&app, surface, &shown).xpect_empty();
		paint_textures(&app).xpect_eq(textures);
	}

	/// A drawing and a scaled picture are drawn from the textures they had
	/// wherever they scroll to, and a surface leaves none of them behind.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_keeps_only_the_textures_shown() {
		let picture = PixelFrame::filled(UVec2::splat(8), [200, 0, 0, 255]);
		let page = rsx! {
			<div {Scroller} {inline_class![
				(MaxHeight, Length::Px(120.)),
				(OverflowYProp, Overflow::Auto),
			]}>
				<svg viewBox="0 0 90 30"><circle cx="25.3" cy="15.4" r="12.7" fill="#d04020"/></svg>
				<img {picture} {inline_class![
					(Width, Length::Px(20.)),
					(Height, Length::Px(20.)),
				]}/>
				<p>"first"</p><p>"second"</p><p>"third"</p><p>"fourth"</p>
			</div>
		};
		let (mut app, surface, image) =
			presented(page, SurfacePainter::Gpu, SIZE, 1.);
		let textures = paint_textures(&app);
		// the face, the drawing and the picture
		textures.len().xpect_eq(3);
		let scroller = app
			.world_mut()
			.query_filtered::<Entity, With<Scroller>>()
			.single(app.world())
			.unwrap();
		let count = frame_count(&app, surface);
		app.world_mut().entity_mut(scroller).insert(ScrollPosition {
			offset: IVec2::new(0, 7),
			..default()
		});
		step_until(&mut app, |app| frame_count(app, surface) > count);
		let shown = read_back(&mut app, &image);
		differences(&app, surface, &shown).xpect_empty();
		paint_textures(&app).xpect_eq(textures);

		app.world_mut().entity_mut(surface).despawn();
		app.update();
		app.update();
		// the face alone, which every surface shares
		paint_textures(&app).len().xpect_eq(1);
	}

	/// A window taking its size after the page was painted at it is shown the
	/// page again, its camera having only then the size to draw it at.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_window_is_shown_a_frame_as_it_takes_its_size() {
		for painter in [SurfacePainter::Cpu, SurfacePainter::Gpu] {
			let (mut app, surface, _) = presented(page(), painter, SIZE, 1.);
			for _ in 0..10 {
				app.update();
			}
			let before = frame_count(&app, surface);
			app.world_mut().write_message(WindowResized {
				window: surface,
				width: SIZE.x as f32,
				height: SIZE.y as f32,
			});
			for _ in 0..10 {
				app.update();
			}
			frame_count(&app, surface).xpect_eq(before + 1);
		}
	}

	/// Bevy's hash tells apart every node of a surface it queues, where nodes
	/// sharing one are queued in the square of their count.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_queues_each_node_by_a_hash_of_its_own() {
		let (app, ..) = presented(page(), SurfacePainter::Gpu, SIZE, 1.);
		let hashes = app
			.sub_app(RenderApp)
			.world()
			.resource::<ViewSortedRenderPhases<TransparentUi>>()
			.values()
			.flat_map(|phase| phase.items.keys())
			.map(|key| EntityHash.hash_one(key))
			.collect::<Vec<_>>();
		hashes.len().xpect_greater_than(3);
		hashes
			.iter()
			.collect::<HashSet<_>>()
			.len()
			.xpect_eq(hashes.len());
	}

	/// A frame drawn while the pipeline's shader is not loaded shows nothing,
	/// so it is owed until one is drawn with it.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_gpu_owes_a_frame_drawn_without_its_shader() {
		let (mut app, surface, image) =
			presented(page(), SurfacePainter::Gpu, SIZE, 1.);
		let mut shaders = app.world_mut().resource_mut::<Assets<Shader>>();
		let id = shaders
			.iter()
			.find(|(_, shader)| shader.path.ends_with("bevy_ui_render/ui.wesl"))
			.map(|(id, _)| id)
			.unwrap();
		let shader = shaders.remove(id).unwrap();
		let count = frame_count(&app, surface);
		let button = app
			.world_mut()
			.query_filtered::<&Children, With<Counter>>()
			.single(app.world())
			.unwrap()[0];
		app.world_mut()
			.entity_mut(button)
			.insert(Value::from("counted 1"));
		for _ in 0..5 {
			app.update();
		}
		frame_count(&app, surface).xpect_eq(count);

		app.world_mut()
			.resource_mut::<Assets<Shader>>()
			.insert(id, shader)
			.unwrap();
		step_until(&mut app, |app| frame_count(app, surface) > count);
		let shown = read_back(&mut app, &image);
		differences(&app, surface, &shown).xpect_empty();
	}

	/// A surface no longer shown is painted for whatever else shows it, and
	/// shown again as if for the first time, at rest or not.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn is_shown_again() {
		let size = UVec2::new(200, 100);
		for painter in [SurfacePainter::Cpu, SurfacePainter::Gpu] {
			let (mut app, surface, image) =
				presented(page(), painter, size, 1.);
			for _ in 0..2 {
				SurfacePresenter::remove_from(
					&mut app.world_mut().entity_mut(surface),
				);
				app.update();
				app.update();
				let entity = app.world().entity(surface);
				entity.contains::<Camera>().xpect_false();
				let buffer = entity.get::<PixelBuffer>().unwrap();
				buffer.is_rastered().xpect_true();
				buffer.bytes().is_empty().xpect_false();
				app.world_mut().entity_mut(surface).insert((
					SurfacePresenter::default(),
					painter,
					RenderTarget::Image(image.clone().into()),
				));
				step_until(&mut app, |app| frame_count(app, surface) > 0);
				let shown = read_back(&mut app, &image);
				differences(&app, surface, &shown).xpect_empty();
			}
		}
	}

	/// The first frames asked for are shown of a page at rest, and no more.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn shows_its_first_frames_at_rest() {
		for painter in [SurfacePainter::Cpu, SurfacePainter::Gpu] {
			let (mut app, surface, image) =
				presented(page(), painter, UVec2::new(200, 100), 1.);
			SurfacePresenter::remove_from(
				&mut app.world_mut().entity_mut(surface),
			);
			app.update();
			app.world_mut().entity_mut(surface).insert((
				SurfacePresenter::with_first_frames(4),
				painter,
				RenderTarget::Image(image.into()),
			));
			step_until(&mut app, |app| frame_count(app, surface) >= 4);
			for _ in 0..10 {
				app.update();
			}
			frame_count(&app, surface).xpect_eq(4);
		}
	}
}
