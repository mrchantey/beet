//! A frame's input on its way to whoever's it is: a surface's driver writes
//! it, a scene's window hands it on to the plane it was done on, a view's
//! subject takes its own, and what is left is the page's.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::message::MessageCursor;
use bevy::ecs::system::SystemParam;
use bevy::input::keyboard::KeyboardInput;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseButtonInput;
#[cfg(feature = "surface_input")]
use bevy::input::mouse::MouseWheel;
#[cfg(feature = "surface_input")]
use bevy_window::WindowEvent;

/// [`PreUpdate`] set of each surface's driver, ie a terminal's bridge or a
/// machine's own keyboard and pointer, writing what they did as bevy's
/// messages. Everything reading those runs after it. A window's are there
/// before it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct DriverInputSet;

/// [`PreUpdate`] set changing what a surface's driver wrote before it is
/// anybody's, ie a window's press made the press of a plane in its scene.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub(crate) struct HandOnInputSet;

/// [`PreUpdate`] set giving each surface's input to whoever's it is, a view's
/// subject taking its own out of the streams, before anything else reads them.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub(crate) struct TakeInputSet;

/// Routes each frame's input in the order of [`DriverInputSet`],
/// [`HandOnInputSet`] and [`TakeInputSet`], all ahead of bevy's own reading of
/// it, each message passing each of them once.
#[derive(Default)]
pub(crate) struct InputRoutePlugin;

impl Plugin for InputRoutePlugin {
	fn build(&self, app: &mut App) {
		app.configure_sets(
			PreUpdate,
			(
				DriverInputSet,
				HandOnInputSet,
				TakeInputSet.after(ResolveClaimsSet),
			)
				.chain()
				.before(bevy::input::InputSystems),
		);
		Routed::<KeyboardInput>::install(app);
		#[cfg(feature = "surface_input")]
		{
			Routed::<MouseButtonInput>::install(app);
			Routed::<MouseWheel>::install(app);
			app.add_message::<WindowEvent>()
				.init_resource::<SurfaceEvents>()
				.add_systems(
					PreUpdate,
					SurfaceEvents::collect
						.after(DriverInputSet)
						.before(HandOnInputSet),
				);
		}
	}
}

/// What was done on every surface this frame, in the order it was: bevy's
/// [`WindowEvent`]s, handed on and taken from here.
///
/// They are a copy, since bevy's own picking reads the originals before any of
/// it is routed, and would read again whatever was written in their place.
#[cfg(feature = "surface_input")]
#[derive(Debug, Default, Deref, DerefMut, Resource)]
pub(crate) struct SurfaceEvents(Vec<WindowEvent>);

#[cfg(feature = "surface_input")]
impl SurfaceEvents {
	/// System: holds this frame's events in place of the last's.
	pub fn collect(
		mut events: ResMut<Self>,
		mut written: MessageReader<WindowEvent>,
	) {
		events.clear();
		events.extend(written.read().cloned());
	}
}

/// How far into the stream of `T` the input was routed in the frames before.
#[derive(Resource)]
pub(crate) struct Routed<T: Message>(MessageCursor<T>);

impl<T: Message> Default for Routed<T> {
	fn default() -> Self { Self(default()) }
}

impl<T: Message> Routed<T> {
	fn install(app: &mut App) {
		app.add_message::<T>().init_resource::<Self>().add_systems(
			PreUpdate,
			Self::finish
				.after(TakeInputSet)
				.before(bevy::input::InputSystems),
		);
	}

	/// System: what is in the stream now is its readers', and routed no more.
	fn finish(mut routed: ResMut<Self>, messages: Res<Messages<T>>) {
		routed.0 = messages.get_cursor_current();
	}
}

/// The input of kind `T` still being routed this frame, for a system in
/// [`HandOnInputSet`] or [`TakeInputSet`].
///
/// Each of them reads what the one before left and none reads a message twice,
/// where a [`MessageCursor`] of its own would, a replaced message being new to
/// every cursor.
#[derive(SystemParam)]
pub(crate) struct UnroutedInput<'w, T: Message> {
	messages: ResMut<'w, Messages<T>>,
	routed: Res<'w, Routed<T>>,
}

impl<T: Message + Clone + PartialEq> UnroutedInput<'_, T> {
	pub fn read(&self) -> Vec<T> {
		self.routed
			.0
			.clone()
			.read(&self.messages)
			.cloned()
			.collect()
	}

	/// Leaves `remaining` alone in the stream, what was routed in the frames
	/// before gone from it too.
	pub fn replace(&mut self, remaining: Vec<T>) {
		if remaining != self.read() {
			self.messages.clear();
			self.messages.write_batch(remaining);
		}
	}

	/// Puts what each of `routed` became in its place, for input that came in
	/// [`SurfaceEvents`] as well and was routed there. Any other is left.
	#[cfg(all(
		feature = "surface_input",
		any(feature = "views", feature = "plane")
	))]
	pub fn replace_each(&mut self, mut routed: Vec<(T, Option<T>)>) {
		let remaining = self
			.read()
			.into_iter()
			.filter_map(|input| {
				match routed.iter().position(|(heard, _)| *heard == input) {
					Some(index) => routed.remove(index).1,
					None => Some(input),
				}
			})
			.collect();
		self.replace(remaining);
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use bevy::input::ButtonState;
	use bevy::input::keyboard::Key;
	use bevy::input::keyboard::KeyCode;

	/// Every key each set was given and the page read.
	#[derive(Default, Resource)]
	struct Read {
		handed_on: Vec<KeyCode>,
		taken: Vec<KeyCode>,
		page: Vec<KeyCode>,
	}

	/// A key is routed once by each set, whichever of them changes the stream
	/// and however often, and is read by the page once.
	#[beet_core::test]
	fn a_key_passes_each_set_once() {
		let mut app = App::new();
		app.add_plugins(InputRoutePlugin)
			.init_resource::<Read>()
			.add_systems(
				PreUpdate,
				(
					(|mut keys: UnroutedInput<KeyboardInput>,
					  mut read: ResMut<Read>| {
						let mut unread = keys.read();
						read.handed_on
							.extend(unread.iter().map(|key| key.key_code));
						unread.reverse();
						keys.replace(unread);
					})
					.in_set(HandOnInputSet),
					(|mut keys: UnroutedInput<KeyboardInput>,
					  mut read: ResMut<Read>| {
						let mut unread = keys.read();
						read.taken
							.extend(unread.iter().map(|key| key.key_code));
						unread.retain(|key| key.key_code != KeyCode::KeyA);
						keys.replace(unread);
					})
					.in_set(TakeInputSet),
				),
			)
			.add_systems(
				Update,
				|mut keys: MessageReader<KeyboardInput>,
				 mut read: ResMut<Read>| {
					read.page.extend(keys.read().map(|key| key.key_code));
				},
			);
		for key_code in [KeyCode::KeyA, KeyCode::KeyB, KeyCode::KeyA] {
			for key_code in [key_code, KeyCode::KeyC] {
				app.world_mut().write_message(KeyboardInput {
					key_code,
					logical_key: Key::Space,
					state: ButtonState::Pressed,
					text: None,
					repeat: false,
					window: Entity::PLACEHOLDER,
				});
			}
			app.update();
		}
		app.update();
		use KeyCode::*;
		let read = app.world().resource::<Read>();
		read.handed_on
			.xref()
			.xpect_eq(vec![KeyA, KeyC, KeyB, KeyC, KeyA, KeyC]);
		read.taken
			.xref()
			.xpect_eq(vec![KeyC, KeyA, KeyC, KeyB, KeyC, KeyA]);
		read.page.xref().xpect_eq(vec![KeyC, KeyC, KeyB, KeyC]);
	}
}
