use crate::prelude::*;
use beet_core::prelude::*;

/// Calculate a cohesion impulse
/// as described [here](https://natureofcode.com/autonomous-agents/#exercise-515).
pub(crate) fn cohere_impulse<'a, T>(
	target_entity: Entity,
	position: Vec3,
	max_speed: MaxSpeed,
	cohere: &Cohere<T>,
	steerers: impl IntoIterator<Item = (Entity, &'a Transform)>,
) -> Impulse {
	let mut average = Vec3::default();
	let mut total = 0;
	for (entity, transform) in steerers.into_iter() {
		if entity == target_entity
			|| Vec3::distance_squared(position, transform.translation)
				> cohere.radius * cohere.radius
		{
			continue;
		}

		let delta_pos = transform.translation - position;

		average += delta_pos;
		total += 1;
	}

	if total > 0 {
		average /= total as f32;
		average = average.normalize_or_zero() * *max_speed;
	}
	Impulse(average * cohere.scalar)
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn works() {
		let mut world = World::new();

		let entity = world.spawn(Transform::from_translation(Vec3::ZERO)).id();
		world.spawn(Transform::from_translation(Vec3::new(0.1, 0., 0.)));
		world.spawn(Transform::from_translation(Vec3::new(0., 0.1, 0.)));
		world.spawn(Transform::from_translation(Vec3::new(1., 0., 0.)));

		let mut steerers = world.query::<(Entity, &Transform)>();
		let steerers = steerers.iter(&world);

		cohere_impulse(
			entity,
			Vec3::ZERO,
			MaxSpeed(2.),
			&Cohere::<GroupSteerer>::default(),
			steerers,
		)
		.xpect_close(Vec3::new(1.41, 1.41, 0.));
	}
}
