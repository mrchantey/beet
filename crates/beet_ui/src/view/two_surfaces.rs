//! [`TwoSurfaces`]: the bench every kind of view is tested on.
use crate::prelude::*;
use crate::render::test_host::TestHost;
use crate::style::material::MaterialStylePlugin;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;

/// One world with a terminal and a panel of pixels, each a surface of its own
/// with whoever runs the package at it.
pub(crate) struct TwoSurfaces {
	pub host: TestHost,
	/// The panel.
	pub panel: Entity,
}

impl TwoSurfaces {
	/// A terminal and a panel of these sizes, in cells and in pixels.
	pub fn new(terminal: UVec2, panel: UVec2) -> Self {
		let mut host = TestHost::sized(terminal);
		host.app
			.install_types::<(PixelPlugin, MaterialStylePlugin)>();
		let world = host.app.world_mut();
		world
			.entity_mut(host.host)
			.insert(SurfaceCaller(Caller::Package));
		let panel = world
			.spawn((
				PixelBuffer::new(panel, PixelFormat::Rgb888),
				crate::prelude::Pointer::default(),
				SurfaceRef::self_referential(),
				SurfaceCaller(Caller::Package),
			))
			.id();
		Self { host, panel }
	}

	pub fn world(&mut self) -> &mut World { self.host.app.world_mut() }

	/// Spawns `markup` as a page tied to its surface by `place`.
	pub fn spawn_page(&mut self, place: impl Bundle, markup: &str) -> Entity {
		let world = self.world();
		let body = BsxParser::body(world, markup).unwrap();
		let page = world.spawn(place).id();
		world.entity_mut(page).insert_template(body).unwrap();
		page
	}

	/// The first `T` of `surface`.
	pub fn find<T: Component>(&mut self, surface: Entity) -> Option<Entity> {
		self.find_where::<T>(surface, |_| true)
	}

	/// The first `T` of `surface` satisfying `predicate`.
	pub fn find_where<T: Component>(
		&mut self,
		surface: Entity,
		predicate: impl Fn(&T) -> bool,
	) -> Option<Entity> {
		self.world()
			.with_state::<(Query<(Entity, &T)>, SurfaceQuery), _>(
				|(entities, surfaces)| {
					entities
						.iter()
						.find(|(entity, value)| {
							predicate(value)
								&& surfaces.matches(*entity, surface)
						})
						.map(|(entity, _)| entity)
				},
			)
	}

	/// The view holding the lease of `subject`.
	pub fn holder_of(&mut self, subject: Entity) -> Option<Entity> {
		self.world()
			.get::<LeaseHolder>(subject)
			.map(LeaseHolder::view)
	}

	/// Moves the pointer of `surface` to `position`, in its own units.
	pub fn move_to(&mut self, surface: Entity, position: impl Into<Vec2>) {
		self.world().with_state::<PointerWriter, _>(|mut writer| {
			writer.moved(surface, position.into());
		});
	}

	/// Writes an edge of the left button of `surface`.
	pub fn button(&mut self, surface: Entity, state: ButtonState) {
		self.world().with_state::<PointerWriter, _>(|mut writer| {
			writer.button(surface, MouseButton::Left, state);
		});
	}

	/// Writes an edge of a key of `surface`, `text` what it types.
	pub fn key(
		&mut self,
		surface: Entity,
		key_code: KeyCode,
		logical_key: Key,
		text: &str,
		state: ButtonState,
	) {
		self.world().write_message(KeyboardInput {
			key_code,
			logical_key,
			state,
			text: (!text.is_empty()).then(|| text.into()),
			repeat: false,
			window: surface,
		});
	}

	/// The panel as a picture.
	pub fn picture(&mut self) -> Raster {
		let panel = self.panel;
		let buffer = self.world().get::<PixelBuffer>(panel).unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
	}
}
