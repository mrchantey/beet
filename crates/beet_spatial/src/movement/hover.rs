use beet_action::prelude::*;
use beet_core::prelude::*;
use core::f32::consts::TAU;

/// Translates the target up and down in a sine wave, from the middle as its
/// run starts, on its [`RunClock`].
///
/// A long-running action: stays [`Running`] while active, hovering
/// the target every frame.
/// ## Example
/// Hovers up and down every two seconds, at a height of 0.1 meters.
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// # use beet_spatial::prelude::*;
/// # let mut world = World::new();
/// world.spawn((Transform::default(), Hover::new(2., 0.1)));
/// ```
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Default, Component)]
#[require(ContinueRun)]
pub struct Hover {
	/// Measured in Hz, defaults to 1
	// #[inspector(min = 0.1, max = 3., step = 0.1)]
	pub speed: f32,
	/// Measured in meters, defaults to 1
	// #[inspector(min = 0.1, max = 3., step = 0.1)]
	pub height: f32,
}

impl Default for Hover {
	fn default() -> Self {
		Self {
			speed: 1.,
			height: 1.,
		}
	}
}

impl Hover {
	/// Create a new hover action with the given speed and height.
	pub fn new(speed: f32, height: f32) -> Self { Self { speed, height } }
}

/// Places each hovering target on its wave, at the time on its clock since its
/// run started.
pub(crate) fn hover(
	actions: Populated<(Entity, &Hover), With<Running>>,
	clocks: ClockQuery,
	mut targets: ActionOfQuery<&mut Transform>,
) -> Result {
	for (action, hover) in actions.iter() {
		let elapsed = clocks.since_started(action)?.as_secs_f32();
		let y = ops::sin(TAU * elapsed * hover.speed) * hover.height;
		targets.get_mut(action)?.translation.y = y;
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn works() {
		let mut app = App::new();

		app.add_plugins((AsyncPlugin, ActionPlugin, BeetSpatialPlugins))
			.init_resource::<Time>();

		let target = app
			.world_mut()
			.spawn((
				Transform::default(),
				Hover::default(),
				Running::<Outcome>::new(OutHandler::default()),
			))
			.id();

		// the 'top' of a sine wave is a quarter of 1 hz
		app.update_with_millis(250);

		app.world()
			.get::<Transform>(target)
			.unwrap()
			.translation
			.xpect_eq(Vec3::new(0., 1., 0.));
	}

	/// A paused clock holds a hover where it is.
	#[beet_core::test]
	fn stands_still_on_a_paused_clock() {
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, ActionPlugin, BeetSpatialPlugins))
			.init_resource::<Time>();
		let target = app
			.world_mut()
			.spawn((
				RunClock::paused(),
				Transform::default(),
				Hover::default(),
				Running::<Outcome>::new(OutHandler::default()),
			))
			.id();
		app.update_with_millis(250);
		app.world()
			.get::<Transform>(target)
			.unwrap()
			.translation
			.xpect_eq(Vec3::ZERO);
	}
}
