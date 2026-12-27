//! A focused view holding the lease takes its surface's input for its
//! subject, out of the streams the page reads, so nothing on the page acts on
//! it: neither a default binding nor a shortcut nor a scroll.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::message::MessageCursor;
use bevy::ecs::system::SystemParam;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyboardInput;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseButton;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseButtonInput;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseScrollUnit;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseWheel;
#[cfg(feature = "surface_input")]
use bevy::math::IVec2;
#[cfg(feature = "surface_input")]
use bevy::math::Vec2;
#[cfg(feature = "surface_input")]
use bevy_window::WindowEvent;

crate::intent!(
	/// Leaves the focused view, so its surface's keys are the page's again
	/// and the next step of focus goes on from it. `Ctrl+]` on a keyboard,
	/// the one intent every view keeps from its subject.
	LeaveView,
	"leave-view"
);

/// What a view's user holds down in its subject, to be released there
/// whatever the view loses first.
#[derive(Debug, Default, Clone, Component)]
pub struct HeldInput {
	keys: Vec<KeyInput>,
	#[cfg(feature = "surface_input")]
	buttons: Vec<MouseButton>,
	/// Where the pointer last was on the subject.
	#[cfg(feature = "surface_input")]
	position: Vec2,
	/// Whether the subject was told of the pointer and not yet that it left.
	#[cfg(feature = "surface_input")]
	is_pointed_at: bool,
}

/// The rule every view ships: while its subject takes the keys, `Ctrl+]`
/// leaves it.
pub(super) fn install_view_bindings(app: &mut App) {
	app.world_mut()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::state(ElementState::Focused),
				Selector::state(View::HOLDS_LEASE),
			]))
			.with_origin(RuleOrigin::UserAgent)
			.with_value(
				LeaveView,
				ControlBinding::new("BracketRight")
					.with_held(vec!["Control".into()]),
			)]);
}

/// Whose a key is, see [`InputViews::take_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyTaken {
	/// The subject's of the focused view, which was given it.
	Subject,
	/// The document's, by a claim on that view itself, ie [`LeaveView`].
	Document,
	/// The page's, no view there taking keys.
	Page,
}

/// The views of each surface taking input.
#[derive(SystemParam)]
pub(crate) struct InputViews<'w, 's> {
	views: Query<
		'w,
		's,
		(
			Entity,
			&'static LeaseHolderOf,
			&'static mut HeldInput,
			Has<Focus>,
		),
	>,
	surfaces: SurfaceQuery<'w, 's>,
	commands: Commands<'w, 's>,
}

impl InputViews<'_, '_> {
	/// The focused view of `surface`, where it holds its subject's lease.
	fn focused(&self, surface: Entity) -> Option<Entity> {
		self.views
			.iter()
			.find(|(view, _, _, focused)| {
				*focused && self.surfaces.matches(*view, surface)
			})
			.map(|(view, ..)| view)
	}

	/// The view of `surface` whose [`HeldInput`] satisfies `predicate`.
	fn holding(
		&self,
		surface: Entity,
		predicate: impl Fn(&HeldInput) -> bool,
	) -> Option<Entity> {
		self.views
			.iter()
			.find(|(view, _, held, _)| {
				predicate(held) && self.surfaces.matches(*view, surface)
			})
			.map(|(view, ..)| view)
	}

	/// Where the pointer last was on the subject of `view`.
	#[cfg(feature = "surface_input")]
	fn pointed_at(&self, view: Entity) -> Vec2 {
		self.views
			.get(view)
			.map(|(_, _, held, _)| held.position)
			.unwrap_or_default()
	}

	/// Hands `key`, pressed with `modifiers` and a paste among them, to the
	/// subject of its surface's focused view where that holds the lease,
	/// answering whose it was.
	///
	/// A key is released, and goes on repeating, where it went down.
	pub fn take_key(
		&mut self,
		key: &KeyboardInput,
		controls: &mut ControlRouter,
		modifiers: Modifiers,
	) -> KeyTaken {
		let window = key.window;
		let is_press = key.state == ButtonState::Pressed;
		if let Some(text) = pasted_text(key)
			&& let Some(view) = self.focused(window)
		{
			if is_press {
				self.send(view, |_| SubjectInputKind::Paste(text.into()));
			}
			return KeyTaken::Subject;
		}
		let control = controls.named(window, &key_control_name(key));
		let is_key = |held: &KeyInput| held.key_code == key.key_code;
		let view = match is_press && !key.repeat {
			true => self.focused(window),
			false => self.holding(window, |held| held.keys.iter().any(is_key)),
		};
		let Some(view) = view else {
			return KeyTaken::Page;
		};
		if let Some(control) = control {
			let previous = match key.repeat {
				true => 0.,
				false => controls.value(control),
			};
			if is_press && controls.is_kept(view, control, previous) {
				return KeyTaken::Document;
			}
			controls.set_value(control, if is_press { 1. } else { 0. });
			if !is_press {
				// and to the claim it was pressed for, if any
				self.commands.trigger(ControlInput::new(control, 0.));
			}
		}
		let input = KeyInput::new(key, modifiers);
		self.send(view, |held| {
			held.keys.retain(|held| !is_key(held));
			if is_press {
				held.keys.push(input.clone());
			}
			SubjectInputKind::Key(input)
		});
		KeyTaken::Subject
	}

	/// Hands the subject of `view` what `func` makes of what is held.
	fn send(
		&mut self,
		view: Entity,
		func: impl FnOnce(&mut HeldInput) -> SubjectInputKind,
	) {
		if let Ok((_, lease, mut held, _)) = self.views.get_mut(view) {
			let input = func(&mut held);
			self.commands
				.entity(lease.subject())
				.try_trigger_target(SubjectInput::new(view, input));
		}
	}

	/// Hands the subject of `view` what the pointer did.
	#[cfg(feature = "surface_input")]
	fn send_pointer(&mut self, view: Entity, input: PointerInput) {
		self.send(view, |held| {
			held.position = input.position;
			held.is_pointed_at = input.kind != PointerInputKind::Left;
			match input.kind {
				PointerInputKind::Pressed(button) => held.buttons.push(button),
				PointerInputKind::Released(button) => {
					held.buttons.retain(|held| *held != button)
				}
				_ => {}
			}
			SubjectInputKind::Pointer(input)
		});
	}

	/// Tells `view`, taking none of it for its subject, what the pointer did.
	#[cfg(feature = "surface_input")]
	fn tell_pointer(&mut self, view: Entity, input: PointerInput) {
		self.commands
			.entity(view)
			.try_trigger_target(move |view| ViewPointer { view, input });
	}
}

/// The view each surface's button went down on with no lease to take it by,
/// and that button.
#[cfg(feature = "surface_input")]
#[derive(Debug, Default, Deref, DerefMut, Resource)]
pub(super) struct WatchedPresses(HashMap<Entity, (Entity, MouseButton)>);

/// The pointer of a surface that says itself which view it is over, ie a
/// browser's, given to its subject or the view as [`take_subject_pointer`]
/// gives any other's.
#[cfg(all(target_arch = "wasm32", feature = "surface_input"))]
#[derive(SystemParam)]
pub(crate) struct PlacedPointer<'w, 's> {
	views: InputViews<'w, 's>,
	presses: ResMut<'w, WatchedPresses>,
}

#[cfg(all(target_arch = "wasm32", feature = "surface_input"))]
impl PlacedPointer<'_, '_> {
	/// Gives `input`, over `view` or on a drag that began there, to whoever's
	/// it is on `surface`.
	pub fn input(
		&mut self,
		surface: Entity,
		view: Entity,
		input: PointerInput,
	) {
		let is_subjects = self.views.focused(surface) == Some(view);
		let is_held = |views: &InputViews,
		               predicate: &dyn Fn(&HeldInput) -> bool| {
			views
				.views
				.get(view)
				.is_ok_and(|(_, _, held, _)| predicate(held))
		};
		let is_watched = self
			.presses
			.get(&surface)
			.is_some_and(|(pressed, _)| *pressed == view);
		match input.kind {
			PointerInputKind::Pressed(button) if !is_subjects => {
				self.presses.insert(surface, (view, button));
				self.views.tell_pointer(view, input);
			}
			PointerInputKind::Moved if is_watched => {
				self.views.tell_pointer(view, input)
			}
			PointerInputKind::Released(button)
				if !is_held(&self.views, &|held| {
					held.buttons.contains(&button)
				}) =>
			{
				if self.presses.get(&surface) == Some(&(view, button)) {
					self.presses.remove(&surface);
					self.views.tell_pointer(view, input);
				}
			}
			PointerInputKind::Scrolled { .. } if !is_subjects => {
				self.views.tell_pointer(view, input)
			}
			PointerInputKind::Left => {
				if is_held(&self.views, &|held| {
					held.is_pointed_at && held.buttons.is_empty()
				}) {
					self.views.send_pointer(view, input);
				}
			}
			PointerInputKind::Moved if !is_subjects => {}
			_ => self.views.send_pointer(view, input),
		}
	}
}

/// The views the pointer finds with no lease to take it by.
#[cfg(feature = "surface_input")]
#[derive(SystemParam)]
pub(super) struct PointedViews<'w, 's> {
	views: Query<
		'w,
		's,
		(
			Option<&'static ViewScrollRoom>,
			Option<&'static ScrollPosition>,
		),
		With<SubjectRef>,
	>,
	hit: SurfaceHit<'w, 's>,
	pressed: ResMut<'w, WatchedPresses>,
	drags: Query<'w, 's, Entity, With<ViewDrag>>,
}

#[cfg(feature = "surface_input")]
impl PointedViews<'_, '_> {
	/// The view of `window` under `position` and where on its subject.
	fn at(
		&self,
		window: Entity,
		position: IVec2,
	) -> Option<(Entity, SubjectPoint)> {
		let view = self.hit.box_at(window, position)?;
		self.views
			.contains(view)
			.then(|| self.hit.subject_point(window, view, position))
			.flatten()
			.filter(|point| point.shown)
			.map(|point| (view, point))
	}

	/// Whether `view` scrolls through its subject by a wheel turned `delta`, once
	/// its box is scrolled as far as it goes that way.
	fn scrolls(&self, view: Entity, delta: Vec2) -> bool {
		let Ok((Some(room), scroll)) = self.views.get(view) else {
			return false;
		};
		let offset = scroll.map(|scroll| scroll.offset.y).unwrap_or_default();
		(delta.y > 0. && room.above > 0 && offset == 0)
			|| (delta.y < 0. && room.below > 0)
	}
}

/// System: takes each button and wheel over the subject of a surface's
/// focused view holding the lease, and a drag that began there wherever it
/// goes. A move is told to the subject and left to the page, whose hover
/// follows it still. Over any other view the pointer is told to the view
/// ([`ViewPointer`]) and left to the page.
#[cfg(feature = "surface_input")]
pub(super) fn take_subject_pointer(
	mut events: ResMut<Messages<WindowEvent>>,
	mut buttons: ResMut<Messages<MouseButtonInput>>,
	mut wheels: ResMut<Messages<MouseWheel>>,
	mut event_cursor: Local<MessageCursor<WindowEvent>>,
	mut button_cursor: Local<MessageCursor<MouseButtonInput>>,
	mut wheel_cursor: Local<MessageCursor<MouseWheel>>,
	modifiers: Res<SurfaceModifiers>,
	surfaces: SurfaceContexts,
	pointers: Query<&Pointer>,
	mut pointed: PointedViews,
	entities: Query<Entity>,
	mut views: InputViews,
	mut commands: Commands,
) {
	pointed.pressed.retain(|window, (view, _)| {
		entities.contains(*window) && entities.contains(*view)
	});
	// a drag is over once its release has passed, which was last frame
	for view in pointed
		.drags
		.iter()
		.filter(|view| !pointed.pressed.values().any(|(held, _)| held == view))
	{
		commands.entity(view).try_remove::<ViewDrag>();
	}
	// the focused view of `window` and where the pointer is on its subject
	let over = |pointed: &PointedViews,
	            views: &InputViews,
	            window: Entity,
	            position: IVec2| {
		let view = views.focused(window)?;
		let point = pointed.hit.subject_point(window, view, position)?;
		Some((view, point))
	};
	let told =
		|window: Entity, position: Vec2, kind: PointerInputKind| PointerInput {
			position,
			modifiers: modifiers.held(window),
			kind,
		};

	// the pointer of `window` is off what it was last on, a drag aside
	let leave = |views: &mut InputViews, window: Entity| {
		if let Some(view) = views.holding(window, |held| {
			held.is_pointed_at && held.buttons.is_empty()
		}) {
			let position = views.pointed_at(view);
			views.send_pointer(
				view,
				told(window, position, PointerInputKind::Left),
			);
		}
	};

	// where each surface's pointer went since it was last placed, each button
	// and wheel read where it was
	let mut moved_to = HashMap::<Entity, IVec2>::default();
	let position_on = |moved_to: &HashMap<Entity, IVec2>, window: Entity| {
		moved_to.get(&window).copied().or_else(|| {
			let pointer = pointers.get(window).ok()?;
			pointer.position.map(|position| position.as_ivec2())
		})
	};
	// what the subjects took, to leave the streams of their own kinds too
	let mut taken_buttons = Vec::new();
	let mut taken_wheels = Vec::new();

	take_messages(&mut events, &mut event_cursor, |event| match &event {
		WindowEvent::CursorMoved(moved) => {
			let window = moved.window;
			if let Some(surface) = surfaces.get(window) {
				let position = surface.metrics.units_at(moved.position);
				moved_to.insert(window, position);
				if let Some((view, _)) = pointed.pressed.get(&window).copied()
					&& let Some(point) =
						pointed.hit.subject_point(window, view, position)
				{
					let kind = PointerInputKind::Moved;
					views
						.tell_pointer(view, told(window, point.position, kind));
				} else if let Some((view, point)) =
					over(&pointed, &views, window, position)
					&& (point.shown
						|| views
							.holding(window, |held| !held.buttons.is_empty())
							.is_some())
				{
					let kind = PointerInputKind::Moved;
					views
						.send_pointer(view, told(window, point.position, kind));
				} else {
					leave(&mut views, window);
				}
			}
			Some(event)
		}
		WindowEvent::CursorLeft(left) => {
			leave(&mut views, left.window);
			Some(event)
		}
		WindowEvent::MouseButtonInput(input) => {
			let window = input.window;
			let position = position_on(&moved_to, window);
			match input.state {
				ButtonState::Pressed => {
					let kind = PointerInputKind::Pressed(input.button);
					let Some((view, point)) = position
						.and_then(|position| {
							over(&pointed, &views, window, position)
						})
						.filter(|(_, point)| point.shown)
					else {
						if let Some((view, point)) = position
							.and_then(|position| pointed.at(window, position))
						{
							pointed
								.pressed
								.insert(window, (view, input.button));
							views.tell_pointer(
								view,
								told(window, point.position, kind),
							);
						}
						return Some(event);
					};
					views
						.send_pointer(view, told(window, point.position, kind));
				}
				ButtonState::Released => {
					let kind = PointerInputKind::Released(input.button);
					let point_of = |pointed: &PointedViews, view: Entity| {
						position.and_then(|position| {
							pointed.hit.subject_point(window, view, position)
						})
					};
					// a button goes up where it went down
					let Some(view) = views.holding(window, |held| {
						held.buttons.contains(&input.button)
					}) else {
						if let Some((view, button)) =
							pointed.pressed.get(&window).copied()
							&& button == input.button
						{
							pointed.pressed.remove(&window);
							let position = point_of(&pointed, view)
								.map(|point| point.position)
								.unwrap_or_default();
							views.tell_pointer(
								view,
								told(window, position, kind),
							);
						}
						return Some(event);
					};
					let point = point_of(&pointed, view);
					let position =
						point.map(|point| point.position).unwrap_or_default();
					views.send_pointer(view, told(window, position, kind));
					// a drag may end anywhere
					if !point.is_some_and(|point| point.shown) {
						leave(&mut views, window);
					}
				}
			}
			taken_buttons.push(*input);
			None
		}
		WindowEvent::MouseWheel(wheel) => {
			let window = wheel.window;
			let position = position_on(&moved_to, window);
			let delta = Vec2::new(wheel.x, wheel.y);
			let kind = |point: SubjectPoint| PointerInputKind::Scrolled {
				unit: wheel.unit,
				delta: match wheel.unit {
					MouseScrollUnit::Line => delta,
					MouseScrollUnit::Pixel => delta * point.per_screen_px,
				},
			};
			if let Some((view, point)) = position
				.and_then(|position| over(&pointed, &views, window, position))
				.filter(|(_, point)| point.shown)
			{
				views.send_pointer(
					view,
					told(window, point.position, kind(point)),
				);
			} else if let Some((view, point)) = position
				.and_then(|position| pointed.at(window, position))
				.filter(|(view, _)| pointed.scrolls(*view, delta))
			{
				views.tell_pointer(
					view,
					told(window, point.position, kind(point)),
				);
			} else {
				return Some(event);
			}
			taken_wheels.push(*wheel);
			None
		}
		_ => Some(event),
	});

	take_messages(&mut buttons, &mut button_cursor, |button| {
		(!take_equal(&mut taken_buttons, &button)).then_some(button)
	});
	take_messages(&mut wheels, &mut wheel_cursor, |wheel| {
		(!take_equal(&mut taken_wheels, &wheel)).then_some(wheel)
	});
}

/// Takes the first of `items` equal to `item`, whether there was one.
#[cfg(feature = "surface_input")]
fn take_equal<T: PartialEq>(items: &mut Vec<T>, item: &T) -> bool {
	items
		.iter()
		.position(|taken| taken == item)
		.map(|index| items.remove(index))
		.is_some()
}

/// Takes from `messages` each one since `cursor` that `keep` does not hand
/// back, the rest left for every reader yet to see them.
#[cfg(feature = "surface_input")]
fn take_messages<T: Message + Clone>(
	messages: &mut Messages<T>,
	cursor: &mut MessageCursor<T>,
	keep: impl FnMut(T) -> Option<T>,
) {
	let unread = cursor.read(messages).cloned().collect::<Vec<_>>();
	let count = unread.len();
	let kept = unread.into_iter().filter_map(keep).collect::<Vec<_>>();
	if kept.len() != count {
		messages.clear();
		messages.write_batch(kept);
	}
	*cursor = messages.get_cursor_current();
}

/// Observer: a view losing its focus or its lease, `Lost`, lets go of what
/// its user holds down in the subject, the pointer on it with that.
pub(super) fn release_held<Lost: Component>(
	ev: On<Remove<Lost>>,
	mut views: Query<(&LeaseHolderOf, &mut HeldInput)>,
	mut commands: Commands,
) {
	let Ok((lease, mut held)) = views.get_mut(ev.entity) else {
		return;
	};
	let held = core::mem::take(&mut *held);
	let keys = held.keys.into_iter().map(|key| {
		SubjectInputKind::Key(KeyInput {
			state: ButtonState::Released,
			repeat: false,
			modifiers: Modifiers::empty(),
			..key
		})
	});
	#[cfg(feature = "surface_input")]
	let keys = keys.chain(
		held.buttons
			.into_iter()
			.map(PointerInputKind::Released)
			.chain(held.is_pointed_at.then_some(PointerInputKind::Left))
			.map(|kind| {
				SubjectInputKind::Pointer(PointerInput {
					position: held.position,
					modifiers: Modifiers::empty(),
					kind,
				})
			}),
	);
	for input in keys {
		commands
			.entity(lease.subject())
			.try_trigger_target(SubjectInput::new(ev.entity, input));
	}
}

/// Observer: a [`LeaveView`] press takes focus from its view.
pub(super) fn leave_view(ev: On<IntentEdge>, mut commands: Commands) {
	if ev.pressed && ev.is::<LeaveView>() {
		commands
			.entity(ev.entity)
			.try_remove::<Focus>()
			.try_insert(FocusStart);
	}
}
