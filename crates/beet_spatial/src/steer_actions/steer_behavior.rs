use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// A steering behavior: turns the steerer's [`SteerContext`] into the [`Impulse`]
/// to apply this frame.
///
/// Implementors are marker components ([`Seek`], [`Flee`], [`Pursue`],
/// [`Evade`]) driven by the shared [`steer_behavior`] system, so adding a
/// behavior is one impl plus one registration in
/// [`steer_plugin`](crate::steer::steer_plugin).
pub trait SteerBehavior: Component {
	/// The impulse to apply to the steerer this frame.
	fn impulse(&self, cx: &SteerContext) -> Impulse;
}

/// The per-frame steering inputs handed to a [`SteerBehavior`], resolved once by
/// [`steer_behavior`] so every behavior reads the same view of the steerer and of
/// its [`SteerTarget`].
pub struct SteerContext {
	/// The steerer's world-space position.
	pub position: Vec3,
	/// The steerer's current velocity.
	pub velocity: Velocity,
	/// The resolved world-space position of the steerer's [`SteerTarget`].
	pub target_position: Vec3,
	/// The target's velocity, zero unless it is an entity that has one. Only the
	/// predictive behaviors ([`Pursue`], [`Evade`]) read it.
	pub target_velocity: Velocity,
	/// The steerer's speed cap.
	pub max_speed: MaxSpeed,
	/// The distance at which the steerer begins to slow, if it has one.
	pub arrive_radius: Option<ArriveRadius>,
}

/// Drives every [`Running`] `T`: resolves its steerer and [`SteerTarget`] into a
/// [`SteerContext`], then applies the impulse `T` derives from it. An
/// unresolvable target defers to the action's [`OnTargetNotFound`].
pub(crate) fn steer_behavior<T: SteerBehavior>(
	mut commands: Commands,
	transforms: Query<&GlobalTransform>,
	velocities: Query<&Velocity>,
	mut steerers: ActionOfQuery<(
		Entity,
		&GlobalTransform,
		&Velocity,
		&SteerTarget,
		&MaxSpeed,
		&mut Impulse,
		Option<&ArriveRadius>,
	)>,
	query: Query<(Entity, &T, &OnTargetNotFound), With<Running>>,
) -> Result {
	for (action, behavior, on_not_found) in query.iter() {
		let (
			steerer_entity,
			transform,
			velocity,
			steer_target,
			max_speed,
			mut impulse,
			arrive_radius,
		) = steerers.get_mut(action).map_err(|_| {
			bevyhow!(
				"{} action {action}: its resolved steerer is missing required steering components (Transform/Velocity/MaxSpeed/Impulse/...)",
				TypeName::of::<T>()
			)
		})?;
		match steer_target.get_position(&transforms) {
			Ok(target_position) => {
				*impulse = behavior.impulse(&SteerContext {
					position: transform.translation(),
					velocity: velocity.clone(),
					target_position,
					target_velocity: steer_target.get_velocity(&velocities),
					max_speed: *max_speed,
					arrive_radius: arrive_radius.copied(),
				});
			}
			Err(err) => {
				on_not_found.apply(&mut commands, action, steerer_entity, err)
			}
		}
	}
	Ok(())
}

/// An [`App`] with the steering systems and a [`Time`], the starting point of
/// every behavior test.
#[cfg(test)]
pub(crate) fn steer_test_app() -> App {
	let mut app = App::new();
	app.add_plugins(BeetSpatialPlugins).init_resource::<Time>();
	app
}

/// Spawn a steerer at the origin, carrying `action` and already
/// [`Running`], and return it. Shared by the behavior tests.
#[cfg(test)]
pub(crate) fn spawn_steerer(
	world: &mut World,
	action: impl Bundle,
	target: SteerTarget,
) -> Entity {
	world
		.spawn((
			Transform::default(),
			ForceBundle::default(),
			SteerBundle::default(),
			target,
			action,
			Running::<Outcome>::new(OutHandler::default()),
		))
		.id()
}
