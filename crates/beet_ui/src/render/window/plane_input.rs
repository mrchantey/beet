//! The driver of each [`SurfacePlane`]: what a window of its scene heard,
//! handed to the plane it was done on.
use super::SurfacePlane;
use crate::input::SurfaceModifiers;
use crate::input::message_ext;
use beet_core::prelude::*;
use bevy::camera::Camera;
use bevy::camera::Camera3d;
use bevy::camera::RenderTarget;
use bevy::camera::visibility::RenderLayers;
use bevy::ecs::message::MessageCursor;
use bevy::ecs::system::SystemParam;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseButtonInput;
use bevy::input::mouse::MouseWheel;
use bevy::math::Vec2;
use bevy::picking::Pickable;
use bevy::picking::mesh_picking::ray_cast::MeshRayCast;
use bevy::picking::mesh_picking::ray_cast::MeshRayCastSettings;
use bevy::shape::Ray3d;
use bevy::window::CursorLeft;
use bevy::window::CursorMoved;
use bevy::window::PrimaryWindow;
use bevy::window::WindowEvent;
use bevy::window::WindowRef;

/// System: hands each plane what was done on it, in the order it was. A
/// button, a wheel and a key are written again as the plane's in the place of
/// the window's, so whoever counts them counts one, where a move is the
/// window's as well as the plane's.
///
/// Each frame starts by finding where each pointer now is, since a plane, its
/// camera or what covers it may have moved under one at rest.
pub(super) fn drive_planes(
	mut streams: InputStreams,
	mut caster: PlaneCaster,
	mut inputs: Local<HashMap<Entity, WindowInput>>,
	entities: Query<Entity>,
) {
	let unread =
		message_ext::unread(&streams.events, &mut streams.event_cursor);
	if caster.planes.is_empty() {
		inputs.clear();
		return streams.skip();
	}
	let mut handed = Handed::default();
	inputs.retain(|window, _| entities.contains(*window));
	for (window, input) in inputs.iter_mut() {
		input.forget_closed(*window, &caster, &mut handed);
		input.point(*window, &mut caster, &mut handed);
	}

	for event in unread.iter().cloned() {
		match event {
			WindowEvent::CursorMoved(moved) => {
				let window = moved.window;
				let input = inputs.entry(window).or_default();
				input.cursor = Some(moved.position);
				handed.events.push(moved.into());
				input.point(window, &mut caster, &mut handed);
			}
			WindowEvent::CursorLeft(left) => {
				let window = left.window;
				let input = inputs.entry(window).or_default();
				input.cursor = None;
				handed.events.push(left.into());
				input.point(window, &mut caster, &mut handed);
			}
			WindowEvent::MouseButtonInput(button) => {
				inputs.entry(button.window).or_default().turn_button(
					button,
					&mut caster,
					&mut handed,
				);
			}
			WindowEvent::MouseWheel(wheel) => {
				let plane = inputs.entry(wheel.window).or_default().pointed();
				handed.wheel(wheel, plane);
			}
			WindowEvent::KeyboardInput(key) => {
				let left =
					inputs.entry(key.window).or_default().turn_key(key.clone());
				handed.key(HandedKey::Heard { key, left });
			}
			event => handed.events.push(event),
		}
	}
	streams.hand(&unread, handed, &mut inputs);
}

/// The streams a window's input comes in: each message in the one keeping
/// their order, and in that of its own kind.
#[derive(SystemParam)]
pub(super) struct InputStreams<'w, 's> {
	events: ResMut<'w, Messages<WindowEvent>>,
	event_cursor: Local<'s, MessageCursor<WindowEvent>>,
	buttons: ResMut<'w, Messages<MouseButtonInput>>,
	button_cursor: Local<'s, MessageCursor<MouseButtonInput>>,
	wheels: ResMut<'w, Messages<MouseWheel>>,
	wheel_cursor: Local<'s, MessageCursor<MouseWheel>>,
	keys: ResMut<'w, Messages<KeyboardInput>>,
	key_cursor: Local<'s, MessageCursor<KeyboardInput>>,
	moves: ResMut<'w, Messages<CursorMoved>>,
	exits: ResMut<'w, Messages<CursorLeft>>,
}

impl InputStreams<'_, '_> {
	/// Leaves every message so far to whoever else reads it.
	fn skip(&mut self) {
		*self.event_cursor = self.events.get_cursor_current();
		*self.button_cursor = self.buttons.get_cursor_current();
		*self.wheel_cursor = self.wheels.get_cursor_current();
		*self.key_cursor = self.keys.get_cursor_current();
	}

	/// Puts what was `handed` on in the place of the `unread` events, and the
	/// same in the stream of each kind.
	fn hand(
		&mut self,
		unread: &[WindowEvent],
		handed: Handed,
		inputs: &mut HashMap<Entity, WindowInput>,
	) {
		let Handed {
			events,
			moves,
			exits,
			mut buttons,
			mut wheels,
			mut keys,
		} = handed;
		message_ext::replace(
			&mut self.events,
			&mut self.event_cursor,
			unread,
			events,
		);
		self.moves.write_batch(moves);
		self.exits.write_batch(exits);
		message_ext::rewrite(
			&mut self.buttons,
			&mut self.button_cursor,
			|button| {
				let plane = take_handed(&mut buttons, &button);
				[MouseButtonInput {
					window: plane.unwrap_or(button.window),
					..button
				}]
			},
		);
		message_ext::rewrite(
			&mut self.wheels,
			&mut self.wheel_cursor,
			|wheel| {
				let plane = take_handed(&mut wheels, &wheel);
				[MouseWheel {
					window: plane.unwrap_or(wheel.window),
					..wheel
				}]
			},
		);

		// what is let go of and held on as the keys change hands comes between
		// the keys around it
		let unread = message_ext::unread(&self.keys, &mut self.key_cursor);
		let mut left = Vec::with_capacity(unread.len());
		for heard in unread.iter() {
			let place = keys.iter().position(
				|step| matches!(step, HandedKey::Heard { key, .. } if key == heard),
			);
			match place {
				Some(place) => left.extend(
					keys.drain(..=place).filter_map(HandedKey::into_left),
				),
				// written to this stream alone, ie by a driver of keys only
				None => left.extend(
					inputs
						.entry(heard.window)
						.or_default()
						.turn_key(heard.clone()),
				),
			}
		}
		left.extend(keys.into_iter().filter_map(HandedKey::into_left));
		message_ext::replace(
			&mut self.keys,
			&mut self.key_cursor,
			&unread,
			left,
		);
	}
}

/// Takes the plane the first of `handed` equal to `input` went to.
fn take_handed<T: PartialEq>(
	handed: &mut Vec<(T, Entity)>,
	input: &T,
) -> Option<Entity> {
	handed
		.iter()
		.position(|(taken, _)| taken == input)
		.map(|index| handed.remove(index).1)
}

/// What a frame's input became, to be put in the place of what it was.
#[derive(Default)]
struct Handed {
	events: Vec<WindowEvent>,
	/// The planes' own, which no window's are taken for.
	moves: Vec<CursorMoved>,
	exits: Vec<CursorLeft>,
	/// Each button handed on as it was heard, and the plane it went to.
	buttons: Vec<(MouseButtonInput, Entity)>,
	wheels: Vec<(MouseWheel, Entity)>,
	keys: Vec<HandedKey>,
}

/// A key in the order it goes on in.
enum HandedKey {
	/// One a window heard, and what is left of it.
	Heard {
		key: KeyboardInput,
		left: Option<KeyboardInput>,
	},
	/// One written as the keys changed hands.
	Written(KeyboardInput),
}

impl HandedKey {
	fn into_left(self) -> Option<KeyboardInput> {
		match self {
			Self::Heard { left, .. } => left,
			Self::Written(key) => Some(key),
		}
	}
}

impl Handed {
	/// The pointer went from one point of a plane to another, off one or onto
	/// one.
	fn point(&mut self, before: Option<PlanePoint>, after: Option<PlanePoint>) {
		if let Some(before) = before
			&& after.is_none_or(|after| after.plane != before.plane)
		{
			let left = CursorLeft {
				window: before.plane,
			};
			self.events.push(left.clone().into());
			self.exits.push(left);
		}
		if let Some(after) = after
			&& before.is_none_or(|before| {
				(before.plane, before.position) != (after.plane, after.position)
			}) {
			let moved = CursorMoved {
				window: after.plane,
				position: after.position,
				delta: None,
			};
			self.events.push(moved.clone().into());
			self.moves.push(moved);
		}
	}

	fn button(&mut self, button: MouseButtonInput, plane: Option<Entity>) {
		let window = plane.unwrap_or(button.window);
		self.events
			.push(MouseButtonInput { window, ..button }.into());
		self.buttons.extend(plane.map(|plane| (button, plane)));
	}

	fn wheel(&mut self, wheel: MouseWheel, plane: Option<Entity>) {
		let window = plane.unwrap_or(wheel.window);
		self.events.push(MouseWheel { window, ..wheel }.into());
		self.wheels.extend(plane.map(|plane| (wheel, plane)));
	}

	fn key(&mut self, key: HandedKey) {
		let left = match &key {
			HandedKey::Heard { left, .. } => left.clone(),
			HandedKey::Written(key) => Some(key.clone()),
		};
		self.events.extend(left.map(WindowEvent::from));
		self.keys.push(key);
	}
}

/// What the user at one window is doing.
#[derive(Default)]
pub(super) struct WindowInput {
	/// Where the pointer is in the window, `None` while off it.
	cursor: Option<Vec2>,
	/// Where the pointer last was on a plane, `None` while on none.
	over: Option<PlanePoint>,
	/// What the buttons held down began on.
	drag: Option<Drag>,
	/// The plane last pressed, whose the keys are.
	keyed: Option<Entity>,
	/// Each key held down, as it was heard.
	held: Vec<KeyboardInput>,
	/// The keys held down still that were let go of where they were pressed.
	let_go: HashSet<KeyCode>,
}

/// The buttons held down, all of them the first's.
struct Drag {
	/// Where on a plane it began, `None` for one of the scene's own.
	from: Option<PlanePoint>,
	buttons: HashSet<MouseButton>,
}

impl WindowInput {
	/// The plane the pointer is working.
	fn pointed(&self) -> Option<Entity> {
		match &self.drag {
			Some(drag) => drag.from,
			None => self.over,
		}
		.map(|point| point.plane)
	}

	/// Forgets each plane that closed, its keys the window's again.
	fn forget_closed(
		&mut self,
		window: Entity,
		caster: &PlaneCaster,
		handed: &mut Handed,
	) {
		let is_open = |point: &PlanePoint| caster.planes.contains(point.plane);
		self.over = self.over.filter(is_open);
		if let Some(drag) = &mut self.drag {
			drag.from = drag.from.filter(is_open);
		}
		if self
			.keyed
			.is_some_and(|plane| !caster.planes.contains(plane))
		{
			self.give_keys(window, None, handed);
		}
	}

	/// Finds the pointer among the planes, telling them where it went.
	fn point(
		&mut self,
		window: Entity,
		caster: &mut PlaneCaster,
		handed: &mut Handed,
	) {
		let over = match (&self.drag, self.cursor) {
			(Some(Drag { from: None, .. }), _) | (None, None) => None,
			// a drag gone where no point of its plane is stays where it was
			(
				Some(Drag {
					from: Some(from), ..
				}),
				cursor,
			) => cursor
				.and_then(|cursor| caster.point_along(from, cursor))
				.or(self.over),
			(None, Some(cursor)) => caster.point_under(window, cursor),
		};
		handed.point(self.over, over);
		self.over = over;
	}

	fn turn_button(
		&mut self,
		button: MouseButtonInput,
		caster: &mut PlaneCaster,
		handed: &mut Handed,
	) {
		let window = button.window;
		if button.state == ButtonState::Pressed {
			if self.drag.is_none() {
				let plane = self.over.map(|point| point.plane);
				self.give_keys(window, plane, handed);
			}
			self.drag
				.get_or_insert_with(|| Drag {
					from: self.over,
					buttons: default(),
				})
				.buttons
				.insert(button.button);
			return handed.button(button, self.pointed());
		}
		// one held since before there was a plane is the window's
		let plane = self.drag.as_ref().and(self.pointed());
		handed.button(button, plane);
		if let Some(drag) = &mut self.drag {
			drag.buttons.remove(&button.button);
			if drag.buttons.is_empty() {
				self.drag = None;
				self.point(window, caster, handed);
			}
		}
	}

	/// What `key` is once handed to the plane last pressed, nothing for one
	/// let go of already.
	fn turn_key(&mut self, key: KeyboardInput) -> Option<KeyboardInput> {
		let is_pressed = key.state == ButtonState::Pressed;
		// pressed anew, so its release was heard by nobody
		if is_pressed && !key.repeat {
			self.let_go.remove(&key.key_code);
		}
		if self.let_go.contains(&key.key_code) {
			if !is_pressed {
				self.let_go.remove(&key.key_code);
			}
			return None;
		}
		self.held.retain(|held| held.key_code != key.key_code);
		if is_pressed {
			self.held.push(key.clone());
		}
		KeyboardInput {
			window: self.keyed.unwrap_or(key.window),
			..key
		}
		.xmap(Some)
	}

	/// Gives the keys of `window` to `plane`, or to the window itself: what is
	/// held down is let go of where it was, and its modifiers held on.
	fn give_keys(
		&mut self,
		window: Entity,
		plane: Option<Entity>,
		handed: &mut Handed,
	) {
		if self.keyed == plane {
			return;
		}
		let before = self.keyed.unwrap_or(window);
		let after = plane.unwrap_or(window);
		self.keyed = plane;
		for key in &self.held {
			handed.key(HandedKey::Written(KeyboardInput {
				state: ButtonState::Released,
				text: None,
				repeat: false,
				window: before,
				..key.clone()
			}));
		}
		for key in core::mem::take(&mut self.held) {
			if SurfaceModifiers::is_modifier(&key) {
				handed.key(HandedKey::Written(KeyboardInput {
					repeat: false,
					window: after,
					..key.clone()
				}));
				self.held.push(key);
			} else {
				self.let_go.insert(key.key_code);
			}
		}
	}
}

/// A point of a plane, and the camera it was found through.
#[derive(Debug, Clone, Copy)]
struct PlanePoint {
	camera: Entity,
	plane: Entity,
	/// In css px from the page's top left, as a window gives its own.
	position: Vec2,
}

/// Finds the plane under a window's pointer.
#[derive(SystemParam)]
pub(super) struct PlaneCaster<'w, 's> {
	planes: Query<'w, 's, (&'static SurfacePlane, &'static GlobalTransform)>,
	cameras: Query<
		'w,
		's,
		(
			Entity,
			&'static Camera,
			&'static RenderTarget,
			&'static GlobalTransform,
			Option<&'static RenderLayers>,
		),
		With<Camera3d>,
	>,
	primary_window: Query<'w, 's, Entity, With<PrimaryWindow>>,
	pickables: Query<'w, 's, &'static Pickable>,
	layers: Query<'w, 's, &'static RenderLayers>,
	ray_cast: MeshRayCast<'w, 's>,
}

impl PlaneCaster<'_, '_> {
	/// The point of a plane under `cursor` of `window`, `None` where there is
	/// no plane or something is before it. Of several cameras the one shown
	/// over the others is asked first.
	fn point_under(
		&mut self,
		window: Entity,
		cursor: Vec2,
	) -> Option<PlanePoint> {
		let primary = self.primary_window.single().ok();
		let mut cameras = self
			.cameras
			.iter()
			.filter(|(_, camera, target, ..)| {
				let is_shown_there = match target {
					RenderTarget::Window(WindowRef::Primary) => {
						primary == Some(window)
					}
					RenderTarget::Window(WindowRef::Entity(shown)) => {
						*shown == window
					}
					_ => false,
				};
				is_shown_there
					&& camera.is_active
					&& camera
						.logical_viewport_rect()
						.is_some_and(|rect| rect.contains(cursor))
			})
			.filter_map(|(entity, camera, _, transform, layers)| {
				let ray = camera.viewport_to_world(transform, cursor).ok()?;
				let layers = layers.cloned().unwrap_or_default();
				Some((camera.order, entity, ray, layers))
			})
			.collect::<Vec<_>>();
		cameras.sort_by_key(|(order, ..)| core::cmp::Reverse(*order));
		cameras
			.into_iter()
			.find_map(|(_, camera, ray, layers)| {
				self.nearest(ray, &layers).map(|mesh| (camera, ray, mesh))
			})
			.and_then(|(camera, ray, mesh)| {
				let (plane, transform) = self.planes.get(mesh).ok()?;
				let position = plane.position_on(transform, ray)?;
				Some(PlanePoint {
					camera,
					plane: mesh,
					position: plane.hold_on_page(position),
				})
			})
	}

	/// The nearest mesh along `ray` that lets no pointer through.
	fn nearest(&mut self, ray: Ray3d, layers: &RenderLayers) -> Option<Entity> {
		let blocks = |entity: Entity| {
			self.pickables
				.get(entity)
				.map_or(true, |pickable| pickable.should_block_lower)
		};
		let is_drawn = |entity: Entity| {
			layers.intersects(
				&self.layers.get(entity).cloned().unwrap_or_default(),
			)
		};
		let settings = MeshRayCastSettings::default()
			.with_filter(&is_drawn)
			.with_early_exit_test(&blocks);
		self.ray_cast
			.cast_ray(ray, &settings)
			.iter()
			.map(|(entity, _)| *entity)
			.find(|entity| blocks(*entity))
	}

	/// The point of the plane `from` is on that is under `cursor`, wherever on
	/// its endless extent, through the camera it was found by.
	fn point_along(
		&self,
		from: &PlanePoint,
		cursor: Vec2,
	) -> Option<PlanePoint> {
		let (_, camera, _, camera_transform, _) =
			self.cameras.get(from.camera).ok()?;
		let ray = camera.viewport_to_world(camera_transform, cursor).ok()?;
		let (plane, transform) = self.planes.get(from.plane).ok()?;
		Some(PlanePoint {
			position: plane.position_on(transform, ray)?,
			..*from
		})
	}
}

/// Planes in a scene no gpu shows, pointed at through a window no desktop
/// opened: everything but the picture.
#[cfg(all(
	test,
	feature = "template",
	feature = "scene",
	feature = "views",
	feature = "testing"
))]
mod test {
	use super::*;
	use crate::prelude::*;
	use bevy::input::keyboard::Key;
	use bevy::math::Quat;
	use bevy::math::UVec2;
	use bevy::math::Vec3;
	use bevy::mesh::Mesh;
	use bevy::mesh::Mesh3d;
	use bevy::render::RenderPlugin;
	use bevy::render::settings::RenderCreation;
	use bevy::render::settings::WgpuSettings;
	use bevy::shape::Cuboid;
	use bevy::window::Window;
	use bevy::window::WindowResolution;

	const WINDOW: UVec2 = UVec2::new(800, 600);

	/// A page that is one view of the echo, and one of the pattern.
	const ECHO: &str = r#"<EchoView {View{subject:"echo"}}/>"#;
	const PATTERN: &str = r#"<PatternView {View{subject:"pattern"}}/>"#;

	/// A window of a scene, its camera four units back from the origin.
	struct SceneWindow {
		app: App,
		window: Entity,
		camera: Entity,
	}

	/// Every message of the streams a window's input comes in, in order, but
	/// for the moves.
	#[derive(Default, Resource)]
	struct Written {
		buttons: Vec<(Entity, ButtonState)>,
		wheels: Vec<Entity>,
		keys: Vec<(Entity, KeyCode, ButtonState)>,
	}

	impl SurfaceBench for SceneWindow {
		fn app(&mut self) -> &mut App { &mut self.app }
	}

	impl SceneWindow {
		/// At `scale` device pixels to the window's logical one.
		fn new(scale: f32) -> Self {
			let mut app = App::new();
			app.add_plugins((
				MinimalPlugins,
				SurfaceRenderPlugins.build().set(RenderPlugin {
					render_creation: RenderCreation::Automatic(Box::new(
						WgpuSettings {
							backends: None,
							..default()
						},
					)),
					..default()
				}),
				SurfacePlanePlugin,
				BsxDefaultsPlugin,
				crate::style::material::MaterialStylePlugin::default(),
				TestSubjectPlugin,
			))
			.init_resource::<Written>()
			.add_systems(Update, Self::note_written);
			app.finish();
			app.cleanup();
			let world = app.world_mut();
			let pixels = (WINDOW.as_vec2() * scale).as_uvec2();
			let window = world
				.spawn(Window {
					resolution: WindowResolution::new(pixels.x, pixels.y)
						.with_scale_factor_override(scale),
					..default()
				})
				.id();
			let camera = world
				.spawn((
					Camera3d::default(),
					RenderTarget::Window(WindowRef::Entity(window)),
					Transform::from_xyz(0., 0., 4.),
				))
				.id();
			let mut scene = Self {
				app,
				window,
				camera,
			};
			scene.settle();
			scene
		}

		fn note_written(
			mut buttons: MessageReader<MouseButtonInput>,
			mut wheels: MessageReader<MouseWheel>,
			mut keys: MessageReader<KeyboardInput>,
			mut written: ResMut<Written>,
		) {
			written.buttons.extend(
				buttons.read().map(|button| (button.window, button.state)),
			);
			written
				.wheels
				.extend(wheels.read().map(|wheel| wheel.window));
			written.keys.extend(
				keys.read().map(|key| (key.window, key.key_code, key.state)),
			);
		}

		fn written(&mut self) -> Written {
			core::mem::take(&mut self.world().resource_mut::<Written>())
		}

		/// A plane of 200 by 100 css px, a unit wide, showing `markup`.
		fn plane(
			&mut self,
			scale: f32,
			transform: Transform,
			markup: &str,
		) -> Entity {
			let plane = self
				.world()
				.spawn((
					SurfacePlane {
						size: UVec2::new(200, 100),
						scale,
						px_per_unit: 200.,
					},
					transform,
				))
				.id();
			self.open_in(ChildOf(plane), markup);
			plane
		}

		/// The two subjects, their owner whoever runs the package.
		fn subjects(&mut self) -> [Entity; 2] {
			let subject = |key: &str| {
				(
					Subject::new(Rkey::parse(key).unwrap()),
					SubjectOwner(Caller::Package),
				)
			};
			let world = self.world();
			[
				world.spawn((EchoSubject::default(), subject("echo"))).id(),
				world.spawn((PatternSubject, subject("pattern"))).id(),
			]
		}

		/// Where `position` of the page on `plane` is in the window, as it was
		/// last shown.
		fn in_window(&mut self, plane: Entity, position: Vec2) -> Vec2 {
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
		}

		/// Points the window's pointer at `position` of the page on `plane`.
		fn hover_plane(&mut self, plane: Entity, position: Vec2) {
			let (window, position) =
				(self.window, self.in_window(plane, position));
			self.hover(window, position);
		}

		fn click_plane(&mut self, plane: Entity, position: Vec2) {
			let (window, position) =
				(self.window, self.in_window(plane, position));
			self.point(window, position, ButtonState::Pressed);
			self.button(window, ButtonState::Released);
			self.settle();
		}

		/// Where the pointer of `plane` is, in its device pixels.
		fn pointer(&mut self, plane: Entity) -> Option<Vec2> {
			self.world()
				.get::<crate::prelude::Pointer>(plane)
				.unwrap()
				.position
		}

		/// What `surface` is over, `None` once its pointer left.
		fn hovered(&mut self, surface: Entity) -> Option<Entity> {
			self.world()
				.get::<crate::prelude::Pointer>(surface)
				.unwrap()
				.hover
		}

		fn typed(&mut self, echo: Entity) -> String {
			self.world().get::<EchoSubject>(echo).unwrap().typed.clone()
		}

		fn type_letter(&mut self, key_code: KeyCode, text: &str) {
			let window = self.window;
			self.press(window, key_code, Key::Character(text.into()), text);
		}

		/// The middle of `entity` on its page, in css px.
		fn middle(&mut self, entity: Entity, scale: f32) -> Vec2 {
			self.world()
				.get::<LayoutRect>(entity)
				.unwrap()
				.0
				.center()
				.as_vec2() / scale
		}
	}

	/// Turned about two axes and larger one way than the other.
	fn turned(place: Vec3) -> Transform {
		Transform::from_translation(place)
			.with_rotation(Quat::from_euler(
				bevy::math::EulerRot::YXZ,
				0.7,
				-0.3,
				0.2,
			))
			.with_scale(Vec3::new(1.5, 1.2, 1.))
	}

	/// A client on a plane that moves every frame is pressed where it is shown,
	/// then a terminal on another is returned to and typed in, each input
	/// written once and to one of them.
	#[beet_core::test]
	fn a_moving_client_is_pressed_and_the_terminal_returned_to() {
		for (window_scale, plane_scale) in [(1., 1.), (2., 1.), (1.5, 2.)] {
			let mut scene = SceneWindow::new(window_scale);
			let window = scene.window;
			let [echo, pattern] = scene.subjects();
			let terminal =
				scene.plane(1., Transform::from_xyz(-0.8, 0.8, 0.), ECHO);
			let client = scene.plane(
				plane_scale,
				turned(Vec3::new(0.3, -0.4, 0.5)),
				PATTERN,
			);
			scene.app.add_systems(
				Update,
				move |mut planes: Query<&mut Transform>| {
					let mut transform = planes.get_mut(client).unwrap();
					transform.translation.x += 0.01;
					transform.rotate_y(0.01);
				},
			);

			// the terminal's first, its lease taken by the press
			scene.click_plane(terminal, Vec2::new(20., 10.));
			scene.holder_of(echo).xpect_some();
			scene.type_letter(KeyCode::KeyA, "a");
			scene.typed(echo).xpect_eq("a");
			scene.written();

			// a client's pixel is one of the plane's own, from its view's corner
			let view = scene.view(client, pattern);
			let rect = scene.world().get::<LayoutRect>(view).unwrap().0;
			// further in than the plane moves while the button is down
			let pixel = Vec2::new(27., 22.);
			let place = (rect.min.as_vec2() + pixel + 0.5) / plane_scale;
			scene.click_plane(client, place);
			// the press that takes a lease is the page's
			scene.holder_of(pattern).xpect_eq(Some(view));
			let Written { buttons, .. } = scene.written();
			buttons.xpect_eq(vec![
				(client, ButtonState::Pressed),
				(client, ButtonState::Released),
			]);
			// one frame, so the plane is where the press found it
			let place = scene.in_window(client, place);
			scene.move_to(window, place);
			scene.button(window, ButtonState::Pressed);
			scene.button(window, ButtonState::Released);
			scene.settle();
			let frame = scene.world().get::<PixelFrame>(pattern).unwrap();
			(0..frame.size().element_product())
				.map(|index| {
					UVec2::new(index % frame.size().x, index / frame.size().x)
				})
				.filter(|pixel| frame.pixel(*pixel) == [255; 4])
				.collect::<Vec<_>>()
				.xpect_eq(vec![pixel.as_uvec2()]);
			// the client's keys are its own
			scene.type_letter(KeyCode::KeyB, "b");
			scene.typed(echo).xpect_eq("a");

			scene.click_plane(terminal, Vec2::new(20., 10.));
			scene.written();
			scene.type_letter(KeyCode::KeyC, "c");
			scene.typed(echo).xpect_eq("ac");
		}
	}

	/// The first and last pixel of a page are pointed at just inside the plane's
	/// corners, and nothing of it just outside.
	#[beet_core::test]
	fn a_plane_ends_at_its_edges() {
		for scale in [1., 1.5, 2.] {
			let mut scene = SceneWindow::new(2.);
			let window = scene.window;
			let plane =
				scene.plane(scale, turned(Vec3::ZERO), "<button>Go</button>");
			let size = Vec2::new(200., 100.);
			let last = size * scale - 1.;
			for (corner, inward, pixel) in [
				(Vec2::ZERO, Vec2::ONE, Vec2::ZERO),
				(size, Vec2::NEG_ONE, last),
				(
					Vec2::new(size.x, 0.),
					Vec2::new(-1., 1.),
					Vec2::new(last.x, 0.),
				),
				(
					Vec2::new(0., size.y),
					Vec2::new(1., -1.),
					Vec2::new(0., last.y),
				),
			] {
				scene.hover_plane(plane, corner + inward * 0.1);
				scene.pointer(plane).xpect_eq(Some(pixel));
				scene.hovered(plane).xpect_some();
				scene.hover_plane(plane, corner - inward * 0.5);
				scene.hovered(plane).xpect_none();
				scene.button(window, ButtonState::Pressed);
				scene.button(window, ButtonState::Released);
				scene.settle();
				scene.written().buttons.xpect_eq(vec![
					(window, ButtonState::Pressed),
					(window, ButtonState::Released),
				]);
			}
		}
	}

	/// The options a select opens over its page are pressed where they are
	/// shown, on a plane scaled and resized since they were last laid out.
	#[beet_core::test]
	fn a_popup_is_pressed_where_it_is_shown() {
		let mut scene = SceneWindow::new(1.5);
		let plane = scene.plane(
			1.,
			turned(Vec3::ZERO),
			r#"<div><Select name="role">
				<option value="engineer">Engineer</option>
				<option value="designer">Designer</option>
			</Select><button>below</button></div>"#,
		);
		let scale = 2.;
		scene.world().entity_mut(plane).insert(SurfacePlane {
			size: UVec2::new(300, 240),
			scale,
			px_per_unit: 300.,
		});
		scene.settle();
		let select = scene
			.find_where::<Element>(plane, |element| element.tag() == "select")
			.unwrap();
		let middle = scene.middle(select, scale);
		scene.click_plane(plane, middle);
		let row = scene
			.find_where::<SelectOptionRow>(plane, |row| row.value == "designer")
			.unwrap();
		let middle = scene.middle(row, scale);
		scene.click_plane(plane, middle);
		scene
			.world()
			.get::<Value>(select)
			.unwrap()
			.clone()
			.xpect_eq(Value::str("designer"));
	}

	/// What a plane is behind takes its pointer, though it came there with the
	/// pointer at rest, unless it lets one through, and a plane seen from
	/// behind has none.
	#[beet_core::test]
	fn a_nearer_mesh_covers_a_plane() {
		let mut scene = SceneWindow::new(1.);
		let plane =
			scene.plane(1., Transform::default(), "<button>Go</button>");
		let middle = Vec2::new(100., 50.);
		scene.hover_plane(plane, middle);
		scene.hovered(plane).xpect_some();
		let mesh = scene
			.world()
			.resource_mut::<Assets<Mesh>>()
			.add(Cuboid::from_length(0.5));
		let cover = scene
			.world()
			.spawn((Mesh3d(mesh), Transform::from_xyz(0., 0., 1.)))
			.id();
		scene.settle();
		scene.hovered(plane).xpect_none();
		scene.click_plane(plane, middle);
		scene.focused(plane).xpect_none();
		scene.world().entity_mut(cover).insert(Pickable::IGNORE);
		scene.settle();
		scene.hovered(plane).xpect_some();
		scene
			.world()
			.entity_mut(plane)
			.insert(Transform::from_rotation(Quat::from_rotation_y(
				core::f32::consts::PI,
			)));
		scene.settle();
		scene.hovered(plane).xpect_none();
	}

	/// A drag stays the plane's past its edge, where its points go on, and over
	/// another plane, and one begun on the scene is no plane's.
	#[beet_core::test]
	fn a_drag_stays_where_it_began() {
		let mut scene = SceneWindow::new(1.);
		let window = scene.window;
		let left = scene.plane(1., Transform::from_xyz(-0.6, 0., 0.), "left");
		let right = scene.plane(1., Transform::from_xyz(0.6, 0., 0.), "right");
		scene.hover_plane(left, Vec2::new(100., 50.));
		scene.button(window, ButtonState::Pressed);
		// 1.2 units along, 240 css px
		scene.hover_plane(right, Vec2::new(100., 50.));
		scene.hovered(right).xpect_none();
		scene
			.pointer(left)
			.unwrap()
			.distance(Vec2::new(340., 50.))
			.xpect_less_than(1.01);
		scene.button(window, ButtonState::Released);
		scene.settle();
		scene.written().buttons.xpect_eq(vec![
			(left, ButtonState::Pressed),
			(left, ButtonState::Released),
		]);
		scene.hovered(left).xpect_none();
		scene.hovered(right).xpect_some();

		scene.hover(window, Vec2::new(5., 5.));
		scene.button(window, ButtonState::Pressed);
		scene.hover_plane(left, Vec2::new(100., 50.));
		scene.hovered(left).xpect_none();
		scene.button(window, ButtonState::Released);
		scene.settle();
		scene.hovered(left).xpect_some();
		scene.written().buttons.xpect_eq(vec![
			(window, ButtonState::Pressed),
			(window, ButtonState::Released),
		]);
	}

	/// What is held as the keys change hands is let go of where it was pressed,
	/// a modifier held on where they went, and no release is heard twice.
	#[beet_core::test]
	fn held_keys_are_let_go_of_as_they_change_hands() {
		let mut scene = SceneWindow::new(1.);
		let window = scene.window;
		let left = scene.plane(1., Transform::from_xyz(-0.6, 0., 0.), "left");
		let right = scene.plane(1., Transform::from_xyz(0.6, 0., 0.), "right");
		let middle = Vec2::new(100., 50.);
		let turn = |scene: &mut SceneWindow, code, key, state| {
			scene.key(window, code, key, "", state);
			scene.settle();
		};
		let shift = KeyCode::ShiftLeft;
		let letter = KeyCode::KeyA;
		scene.click_plane(left, middle);
		turn(&mut scene, shift, Key::Shift, ButtonState::Pressed);
		let typed = Key::Character("a".into());
		turn(&mut scene, letter, typed.clone(), ButtonState::Pressed);
		scene.click_plane(right, middle);
		turn(&mut scene, letter, typed, ButtonState::Released);
		turn(&mut scene, shift, Key::Shift, ButtonState::Released);
		scene.written().keys.xpect_eq(vec![
			(left, shift, ButtonState::Pressed),
			(left, letter, ButtonState::Pressed),
			(left, shift, ButtonState::Released),
			(left, letter, ButtonState::Released),
			(right, shift, ButtonState::Pressed),
			(right, shift, ButtonState::Released),
		]);

		// a press off both gives them back to the window, and so does a plane
		// closing
		scene.hover(window, Vec2::new(5., 5.));
		scene.button(window, ButtonState::Pressed);
		scene.button(window, ButtonState::Released);
		scene.settle();
		scene.type_letter(letter, "a");
		scene.click_plane(left, middle);
		scene.world().entity_mut(left).despawn();
		scene.type_letter(letter, "a");
		scene
			.written()
			.keys
			.iter()
			.all(|(surface, ..)| *surface == window)
			.xpect_true();
	}

	/// A press and the keys around it in one frame each go where they were
	/// done, in the order they were, as an event loop writes them.
	#[beet_core::test]
	fn a_press_parts_the_keys_of_its_frame() {
		let mut scene = SceneWindow::new(1.);
		let window = scene.window;
		let plane = scene.plane(1., Transform::default(), "page");
		let place = scene.in_window(plane, Vec2::new(100., 50.));
		let write_key = |scene: &mut SceneWindow, key_code, state| {
			let key = KeyboardInput {
				key_code,
				logical_key: Key::Character("a".into()),
				state,
				text: None,
				repeat: false,
				window,
			};
			scene.world().write_message(WindowEvent::from(key.clone()));
			scene.world().write_message(key);
		};
		scene.move_to(window, place);
		write_key(&mut scene, KeyCode::KeyA, ButtonState::Pressed);
		scene.button(window, ButtonState::Pressed);
		write_key(&mut scene, KeyCode::KeyA, ButtonState::Released);
		write_key(&mut scene, KeyCode::KeyB, ButtonState::Pressed);
		scene.button(window, ButtonState::Released);
		scene.wheel(window, bevy::input::mouse::MouseScrollUnit::Line, 1.);
		scene.settle();
		let Written {
			buttons,
			wheels,
			keys,
		} = scene.written();
		keys.xpect_eq(vec![
			(window, KeyCode::KeyA, ButtonState::Pressed),
			(window, KeyCode::KeyA, ButtonState::Released),
			(plane, KeyCode::KeyB, ButtonState::Pressed),
		]);
		buttons.xpect_eq(vec![
			(plane, ButtonState::Pressed),
			(plane, ButtonState::Released),
		]);
		wheels.xpect_eq(vec![plane]);
	}
}
