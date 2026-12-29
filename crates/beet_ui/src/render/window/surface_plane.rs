use super::plane_input::drive_planes;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::camera::Camera;
use bevy::camera::Projection;
use bevy::camera::RenderTarget;
use bevy::camera::primitives::Aabb;
use bevy::camera::visibility::Visibility;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;
use bevy::image::Image;
use bevy::math::UVec2;
use bevy::math::Vec2;
use bevy::math::Vec3;
use bevy::mesh::Mesh;
use bevy::mesh::Mesh3d;
use bevy::pbr::MeshMaterial3d;
use bevy::pbr::StandardMaterial;
use bevy::render::render_resource::TextureFormat;
use bevy::shape::Ray3d;
use bevy::shape::Rectangle;

/// A surface on a flat rectangle in a 3D scene, its page the plane's children,
/// placed, turned and scaled by its `Transform` and facing its `+Z`.
///
/// ```bsx
/// <SurfacePlane {Transform{translation:{x:0., y:1., z:0.}}}>
/// 	<button>Press me</button>
/// </SurfacePlane>
/// ```
///
/// It is a surface as a [`Window`](bevy::window::Window) is one: laid out and
/// painted when its page changes, whatever the scene does, and its focus, its
/// leases and its scrolling its own. Its user is whoever is at a window the
/// scene is shown in, and so whoever runs the package. What they do there is
/// the plane's while their pointer is on it, or while it was the last thing
/// they pressed for a key ([`SurfacePlanePlugin`]).
///
/// Its picture is unlit, opaque and seen from the front alone. The scene's
/// camera tonemaps it as all it draws, so `Tonemapping::None` there keeps the
/// page's own colors.
#[derive(Debug, Clone, Copy, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(
	Transform,
	Visibility,
	Pointer,
	Keyboard,
	SurfaceCaller = SurfaceCaller(Caller::Package),
	SurfacePresenter,
	// a plane's picture is drawn before any scene showing it
	Camera = Camera { is_active: false, order: isize::MIN, ..default() },
)]
#[component(on_add = Self::hold_own_page)]
pub struct SurfacePlane {
	/// The size of the page, in css px.
	pub size: UVec2,
	/// Device pixels to the css px, raised for a plane seen from close by.
	pub scale: f32,
	/// Css px to a unit of the scene, before the plane's own transform.
	pub px_per_unit: f32,
}

impl Default for SurfacePlane {
	fn default() -> Self {
		Self {
			size: UVec2::new(800, 600),
			scale: 1.,
			px_per_unit: 200.,
		}
	}
}

/// Shows each [`SurfacePlane`] and hands it what its user does at a window of
/// the scene.
///
/// A plane is one more driver of a surface. Bevy's picking finds the nearest
/// mesh under a window's pointer, and where that is a plane, the point on it is
/// written as the plane's own [`CursorMoved`](bevy::window::CursorMoved), and a
/// button or a wheel there taken from the window and written as the plane's.
/// Everything past that is what any surface's input goes through.
///
/// - **A nearer mesh covers it**, unless its `Pickable` lets a pointer through.
/// - **A drag** is the plane's until its last button is up, its point past an
///   edge found on the plane's endless extent. One begun off every plane stays
///   the scene's.
/// - **A key** is the last pressed plane's, and the window's again once what is
///   pressed is no plane. What was held down as that changed is let go where it
///   was, its modifiers alone held on.
///
/// Added after the render stack of a scene, ie bevy's `DefaultPlugins`. Without
/// one, planes take input and nothing shows them.
#[derive(Default)]
pub struct SurfacePlanePlugin;

impl Plugin for SurfacePlanePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<WindowSurfacePlugin>()
			.register_type::<SurfacePlane>()
			.add_message::<bevy::window::CursorLeft>()
			.add_systems(
				PreUpdate,
				(
					fit_planes.before(SurfacePainter::choose),
					drive_planes
						.in_set(DriverInputSet)
						// a paste on a plane is asked for by the key it is handed
						.before(paste_into_windows),
				)
					.chain(),
			);
	}
}

impl SurfacePlane {
	/// Hook: the plane's children are its page.
	fn hold_own_page(mut world: DeferredWorld, cx: HookContext) {
		world
			.commands()
			.entity(cx.entity)
			.insert_if_new(SurfaceRef(cx.entity));
	}

	/// Where a point of the page, in css px from its top left, is on the plane,
	/// before its transform.
	pub fn point_at(&self, position: Vec2) -> Vec3 {
		let from_center =
			(position - self.size.as_vec2() / 2.) / self.px_per_unit;
		Vec3::new(from_center.x, -from_center.y, 0.)
	}

	/// The point of the page `ray` meets, in css px from its top left, on the
	/// plane's endless extent and so past an edge as well. `None` where it
	/// meets none, ie behind who looks along it.
	pub fn position_on(
		&self,
		transform: &GlobalTransform,
		ray: Ray3d,
	) -> Option<Vec2> {
		// the ray as the plane sees it, so any scale or turn is its transform's
		let plane_from_world = transform.affine().inverse();
		let origin = plane_from_world.transform_point3(ray.origin);
		let direction = plane_from_world.transform_vector3(*ray.direction);
		let distance = -origin.z / direction.z;
		let point = (origin + direction * distance).truncate();
		(distance > 0. && point.is_finite()).then(|| {
			Vec2::new(point.x, -point.y) * self.px_per_unit
				+ self.size.as_vec2() / 2.
		})
	}

	/// `position` held to the pixels the page has, for a point found on the
	/// plane's mesh, whose far edges are a hair past the last of them.
	pub(super) fn hold_on_page(&self, position: Vec2) -> Vec2 {
		position.clamp(
			Vec2::ZERO,
			self.size.as_vec2() - Vec2::splat(0.5 / self.scale),
		)
	}
}

/// System: a plane's surface takes its size and scale, and its mesh and its
/// picture theirs, all at once, so a point found on the one is that point of
/// the others.
fn fit_planes(
	mut commands: Commands,
	mut planes: Populated<
		(
			Entity,
			&SurfacePlane,
			Option<&mut PixelBuffer>,
			&mut Projection,
		),
		Changed<SurfacePlane>,
	>,
	mut meshes: ResMut<Assets<Mesh>>,
	mut images: ResMut<Assets<Image>>,
	// a world with no renderer has none
	mut materials: Option<ResMut<Assets<StandardMaterial>>>,
) -> Result {
	for (entity, plane, buffer, mut projection) in planes.iter_mut() {
		let SurfacePlane {
			size,
			scale,
			px_per_unit,
		} = *plane;
		let pixels = (size.as_vec2() * scale).round();
		let extent = size.as_vec2() / px_per_unit;
		if !(pixels.min_element() >= 1. && extent.min_element() > 0.)
			|| !extent.is_finite()
			|| !pixels.is_finite()
		{
			bevybail!(
				"a SurfacePlane has a size, a scale and px per unit above zero, not {plane:?}"
			);
		}
		let pixels = pixels.as_uvec2();
		let mut entity = commands.entity(entity);
		// the picture it has is kept for a page at rest, which never paints it
		// again, and the buffer itself for whoever paints it
		let is_new_size = match buffer {
			Some(mut buffer) => {
				let is_new_size = buffer.size() != pixels;
				buffer.resize(pixels);
				is_new_size
			}
			None => {
				// ahead of the metrics, which would have its text in cells
				entity.insert(PixelBuffer::new(pixels, PixelFormat::Bgra8888));
				true
			}
		};
		entity.insert((
			PixelBuffer::metrics(scale),
			Mesh3d(meshes.add(Rectangle::from_size(extent))),
			Aabb::from_min_max(
				(-extent / 2.).extend(0.),
				(extent / 2.).extend(0.),
			),
		));
		if !is_new_size {
			continue;
		}
		let image = images.add(Image::new_target_texture(
			pixels.x,
			pixels.y,
			TextureFormat::Bgra8UnormSrgb,
			None,
		));
		entity.insert(RenderTarget::Image(image.clone().into()));
		// bevy measures a camera's new target as its projection changes
		projection.set_changed();
		if let Some(materials) = &mut materials {
			entity.insert(MeshMaterial3d(materials.add(StandardMaterial {
				base_color_texture: Some(image),
				unlit: true,
				..default()
			})));
		}
	}
	OK
}

/// A plane drawn in a scene on an image, so no display is needed but a gpu
/// adapter is, a software one doing. What is done on one is `plane_input`'s to
/// test, with neither.
#[cfg(all(
	test,
	feature = "template",
	feature = "scene",
	feature = "testing",
	feature = "raster"
))]
mod test {
	use super::*;
	use crate::style::Display;
	use crate::style::Length;
	use bevy::camera::Camera3d;
	use bevy::core_pipeline::tonemapping::Tonemapping;
	use bevy::math::Quat;
	use bevy::render::render_resource::TextureUsages;
	use bevy::render::view::Msaa;
	use bevy::render::view::screenshot::Screenshot;
	use bevy::render::view::screenshot::ScreenshotCaptured;

	const SIZE: UVec2 = UVec2::new(400, 300);

	struct Scene {
		app: App,
		camera: Entity,
		image: Handle<Image>,
	}

	impl SurfaceBench for Scene {
		fn app(&mut self) -> &mut App { &mut self.app }
	}

	impl Scene {
		fn new() -> Self {
			let mut app = App::new();
			app.add_plugins((
				MinimalPlugins,
				SurfaceRenderPlugins,
				bevy::light::LightPlugin,
				bevy::pbr::PbrPlugin::default(),
				SurfacePlanePlugin,
				BsxDefaultsPlugin,
			));
			app.finish();
			app.cleanup();
			let mut image = Image::new_target_texture(
				SIZE.x,
				SIZE.y,
				TextureFormat::Bgra8UnormSrgb,
				None,
			);
			image.texture_descriptor.usage |= TextureUsages::COPY_SRC;
			let image =
				app.world_mut().resource_mut::<Assets<Image>>().add(image);
			let camera = app
				.world_mut()
				.spawn((
					Camera3d::default(),
					Msaa::Off,
					Tonemapping::None,
					RenderTarget::Image(image.clone().into()),
					Transform::from_xyz(0., 0., 3.),
				))
				.id();
			Self { app, camera, image }
		}

		/// The scene as it is drawn, in rgba.
		#[track_caller]
		fn picture(&mut self) -> Raster {
			let captured = Store::<Option<Vec<u8>>>::default();
			let image = self.image.clone();
			self.world().spawn(Screenshot::image(image)).observe(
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
			for _ in 0..200 {
				self.app.update();
				if let Some(pixels) = captured.get() {
					return Raster::from_rgba(SIZE, &pixels).unwrap();
				}
			}
			panic!("never captured");
		}

		/// The pixel of the scene where `position` of the page on `plane` is.
		fn place_of(&mut self, plane: Entity, position: Vec2) -> UVec2 {
			let camera = self.camera;
			let world = self.world();
			let point = world
				.get::<GlobalTransform>(plane)
				.unwrap()
				.transform_point(
					world
						.get::<SurfacePlane>(plane)
						.unwrap()
						.point_at(position),
				);
			let camera = world.entity(camera);
			camera
				.get::<Camera>()
				.unwrap()
				.world_to_viewport(
					camera.get::<GlobalTransform>().unwrap(),
					point,
				)
				.unwrap()
				.as_uvec2()
		}

		/// Asserts the scene shows each corner of the page as the plane
		/// painted it, no two of them alike.
		#[track_caller]
		fn shows(&mut self, plane: Entity) {
			self.settle();
			let SurfacePlane { size, scale, .. } =
				*self.world().get::<SurfacePlane>(plane).unwrap();
			let painted = self.picture_of(plane);
			let shown = self.picture();
			let size = size.as_vec2();
			let mut seen = HashSet::<[u8; 4]>::default();
			for along in [(0.1, 0.1), (0.9, 0.1), (0.1, 0.9), (0.9, 0.9)] {
				let position = size * Vec2::from(along);
				let pixel = (position * scale).as_uvec2();
				let place = self.place_of(plane, position);
				let painted = painted.pixel(pixel.x, pixel.y);
				let shown = shown.pixel(place.x, place.y);
				let agrees = painted
					.iter()
					.zip(shown)
					.all(|(painted, shown)| painted.abs_diff(shown) <= 2);
				assert!(agrees, "{along:?}: {shown:?} is not {painted:?}");
				seen.insert(painted);
			}
			seen.len().xpect_eq(4);
		}
	}

	/// Four boxes of a color each, the first `first`.
	fn quarters(first: Color) -> impl Bundle {
		let quarter = |color: Color| {
			rsx! {
				<div {inline_class![
					(style::properties::Width, Length::Percent(50.)),
					(style::properties::Height, Length::ViewportHeight(50.)),
					(style::properties::BackgroundColor, color),
				]}/>
			}
		};
		let row =
			|| inline_class![(style::properties::DisplayProp, Display::Flex)];
		rsx! {
			<main>
				<div {row()}>
					{quarter(first)}
					{quarter(Color::srgb(0.1, 0.6, 0.2))}
				</div>
				<div {row()}>
					{quarter(Color::srgb(0.2, 0.3, 0.9))}
					{quarter(Color::srgb(0.9, 0.9, 0.1))}
				</div>
			</main>
		}
	}

	/// A plane shows its page's own colors where its transform puts them,
	/// whoever paints it, and still does once turned, resized, rescaled and made
	/// larger in the scene.
	#[beet_core::test]
	#[ignore = "needs a gpu adapter: `just test-window`"]
	fn a_plane_shows_its_page() {
		for painter in [SurfacePainter::Cpu, SurfacePainter::Gpu] {
			let mut scene = Scene::new();
			let plane = scene
				.world()
				.spawn((
					SurfacePlane {
						size: UVec2::new(200, 100),
						scale: 1.,
						px_per_unit: 100.,
					},
					painter,
					Transform::from_rotation(Quat::from_rotation_y(0.6)),
				))
				.id();
			let page = scene
				.world()
				.spawn((ChildOf(plane), quarters(Color::srgb(0.8, 0.1, 0.1))))
				.id();
			scene.shows(plane);

			// the page alone, the plane where it was
			scene.world().entity_mut(page).despawn();
			scene
				.world()
				.spawn((ChildOf(plane), quarters(Color::srgb(0.8, 0.1, 0.7))));
			scene.shows(plane);

			scene.world().entity_mut(plane).insert((
				SurfacePlane {
					size: UVec2::new(160, 120),
					scale: 2.,
					px_per_unit: 80.,
				},
				Transform::from_rotation(Quat::from_rotation_x(-0.5))
					.with_scale(Vec3::new(1.2, 0.8, 1.)),
			));
			scene.shows(plane);

			// larger in the scene alone, its page at rest
			scene
				.world()
				.get_mut::<SurfacePlane>(plane)
				.unwrap()
				.px_per_unit = 100.;
			scene.shows(plane);
		}
	}
}
