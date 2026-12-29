//! [`SurfaceBench`], a world worked as whoever is at each of its surfaces.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::keyboard::NativeKey;
use bevy::input::mouse::MouseScrollUnit;
use bevy::input::mouse::MouseWheel;
use bevy::input::touch::TouchPhase;

/// A test's [`App`] of one or more surfaces: pages are opened on each, typed
/// at, pointed at and read, a kind of view tested by nothing it shares with
/// another. A method that writes input says so and lands with the next frame,
/// and every other has [`settled`](Self::settle).
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_ui::prelude::*;
/// struct Bench(App);
///
/// impl SurfaceBench for Bench {
/// 	fn app(&mut self) -> &mut App { &mut self.0 }
/// }
///
/// let mut bench = Bench(App::new());
/// let surface = bench.world().spawn_empty().id();
/// bench.focused(surface).xpect_none();
/// ```
pub trait SurfaceBench {
	/// The app worked.
	fn app(&mut self) -> &mut App;

	fn world(&mut self) -> &mut World { self.app().world_mut() }

	/// A frame for the input, one for what it moved and one to paint it.
	fn settle(&mut self) { (0..3).for_each(|_| self.app().update()); }

	/// Spawns `markup` as a page tied to its surface by `place`, for the next
	/// frame.
	fn spawn_page(&mut self, place: impl Bundle, markup: &str) -> Entity {
		let world = self.world();
		let body = BsxParser::body(world, markup).unwrap();
		let page = world.spawn(place).id();
		world.entity_mut(page).insert_template(body).unwrap();
		page
	}

	/// Opens `markup` as a page tied to its surface by `place`.
	fn open_in(&mut self, place: impl Bundle, markup: &str) -> Entity {
		let page = self.spawn_page(place, markup);
		self.settle();
		page
	}

	/// The first `T` of `surface`.
	fn find<T: Component>(&mut self, surface: Entity) -> Option<Entity> {
		self.find_where::<T>(surface, |_| true)
	}

	/// The first `T` of `surface` satisfying `predicate`.
	fn find_where<T: Component>(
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

	/// The focused element of `surface`.
	fn focused(&mut self, surface: Entity) -> Option<Entity> {
		self.find::<Focus>(surface)
	}

	/// The view of `subject` on `surface`.
	#[track_caller]
	fn view(&mut self, surface: Entity, subject: Entity) -> Entity {
		self.find_where::<SubjectRef>(surface, |shown| {
			shown.subject() == subject
		})
		.unwrap()
	}

	/// The view holding the lease of `subject`.
	fn holder_of(&mut self, subject: Entity) -> Option<Entity> {
		self.world()
			.get::<LeaseHolder>(subject)
			.map(LeaseHolder::view)
	}

	/// Focuses the view of `subject` on `surface` and presses `Enter`, which
	/// takes its lease for the owner.
	#[track_caller]
	fn take(&mut self, surface: Entity, subject: Entity) -> Entity {
		let view = self.view(surface, subject);
		self.world().entity_mut(view).insert(Focus);
		self.settle();
		self.press(surface, KeyCode::Enter, Key::Enter, "\n");
		view
	}

	/// Writes a move of the pointer of `surface` to `position`, in its own
	/// units.
	fn move_to(&mut self, surface: Entity, position: impl Into<Vec2>) {
		self.world().with_state::<PointerWriter, _>(|mut writer| {
			writer.moved(surface, position.into());
		});
	}

	/// Writes an edge of the left button of `surface`.
	fn button(&mut self, surface: Entity, state: ButtonState) {
		self.button_of(surface, MouseButton::Left, state);
	}

	/// Writes an edge of `button` of `surface`.
	fn button_of(
		&mut self,
		surface: Entity,
		button: MouseButton,
		state: ButtonState,
	) {
		self.world().with_state::<PointerWriter, _>(|mut writer| {
			writer.button(surface, button, state);
		});
	}

	/// Writes a turn of the wheel of `surface` by `y`, toward the top where it
	/// is positive.
	fn wheel(&mut self, surface: Entity, unit: MouseScrollUnit, y: f32) {
		self.world().with_state::<PointerWriter, _>(|mut writer| {
			writer.wheel(MouseWheel {
				unit,
				x: 0.,
				y,
				phase: TouchPhase::Moved,
				window: surface,
			});
		});
	}

	/// Moves the pointer of `surface` to `position`.
	fn hover(&mut self, surface: Entity, position: impl Into<Vec2>) {
		self.move_to(surface, position);
		self.settle();
	}

	/// Moves the pointer of `surface` to `position` and presses the left
	/// button there, or releases it.
	fn point(
		&mut self,
		surface: Entity,
		position: impl Into<Vec2>,
		state: ButtonState,
	) {
		self.move_to(surface, position);
		self.button(surface, state);
		self.settle();
	}

	/// Moves the pointer of `surface` to `position` and clicks `button` there,
	/// both of its edges in one frame.
	fn click(
		&mut self,
		surface: Entity,
		position: impl Into<Vec2>,
		button: MouseButton,
	) {
		self.hover(surface, position);
		self.button_of(surface, button, ButtonState::Pressed);
		self.button_of(surface, button, ButtonState::Released);
		self.settle();
	}

	/// Writes an edge of a key of `surface`, `text` what it types.
	fn key(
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

	/// Presses and releases a key of `surface`.
	fn press(
		&mut self,
		surface: Entity,
		key_code: KeyCode,
		logical_key: Key,
		text: &str,
	) {
		for state in [ButtonState::Pressed, ButtonState::Released] {
			self.key(surface, key_code, logical_key.clone(), text, state);
		}
		self.settle();
	}

	/// Presses `key` of `surface` with each of `held` down, each an edge of its
	/// own.
	fn chord(&mut self, surface: Entity, held: &[KeyCode], key: KeyCode) {
		self.write_chord(
			surface,
			held,
			key,
			Key::Unidentified(NativeKey::Unidentified),
		);
		self.settle();
	}

	/// Writes a press of a key of `surface`, a character typing itself, with
	/// each of `held` down, each an edge of its own.
	fn write_chord(
		&mut self,
		surface: Entity,
		held: &[KeyCode],
		key_code: KeyCode,
		logical_key: Key,
	) {
		let keys = held
			.iter()
			.map(|held| {
				(*held, match held {
					KeyCode::ControlLeft => Key::Control,
					KeyCode::AltLeft => Key::Alt,
					KeyCode::ShiftLeft => Key::Shift,
					other => panic!("{other:?} is no modifier"),
				})
			})
			.chain([(key_code, logical_key)])
			.collect::<Vec<_>>();
		let pressed = keys.iter().map(|key| (key, ButtonState::Pressed));
		let released =
			keys.iter().rev().map(|key| (key, ButtonState::Released));
		for ((key_code, logical_key), state) in pressed.chain(released) {
			let text = match logical_key {
				Key::Character(text) => text.as_str(),
				_ => "",
			};
			self.key(surface, *key_code, logical_key.clone(), text, state);
		}
	}

	/// The pixels of `panel` as a picture.
	#[cfg(feature = "pixel")]
	#[track_caller]
	fn picture_of(&mut self, panel: Entity) -> Raster {
		let buffer = self.world().get::<PixelBuffer>(panel).unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
	}
}
