use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use std::f32::consts::TAU;
use std::time::Duration;

/// Long-running action: animates the agent walking between grid cells.
///
/// Stays [`Running`] while the agent slides from its current cell to the
/// cell in the direction of its [`GridDirection`], on its [`RunClock`]. As
/// it starts, a [`RunWake`] says when on its clock it lands, exactly
/// `anim_duration` later, when the agent's [`GridPos`] is updated and the
/// run ends with [`Outcome::PASS`].
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Default, Component)]
#[require(ContinueRun)]
pub struct TranslateGrid {
	/// Duration of the per-cell animation.
	pub anim_duration: Duration,
}

impl TranslateGrid {
	/// Create a [`TranslateGrid`] with the given animation duration.
	pub fn new(anim_duration: Duration) -> Self { Self { anim_duration } }

	/// As a run starts, says when on its clock the agent lands.
	pub(crate) fn start(
		ev: On<StartRunning<()>>,
		mut commands: Commands,
		actions: Query<&Self, With<Running>>,
		clocks: ClockQuery,
	) -> Result {
		let entity = ev.event().entity;
		let Ok(action) = actions.get(entity) else {
			return Ok(());
		};
		let at = clocks.now(entity)? + action.anim_duration;
		commands.entity(entity).insert(RunWake::new(at, Self::end));
		Ok(())
	}

	/// Lands the agent on the next cell and ends the run.
	fn end(mut entity: EntityWorldMut) -> Result {
		entity.with_state::<ActionOfQuery<GridStep>, _>(
			|action, mut agents| -> Result {
				let (mut transform, mut grid_pos, dir, grid_to_world) =
					agents.get_mut(action)?;
				let to_grid =
					grid_to_world.clamped_add(**grid_pos, (*dir).into());
				Self::pose(&mut transform, **grid_pos, *dir, grid_to_world, 1.);
				transform.translation = grid_to_world.world_pos(to_grid);
				**grid_pos = to_grid;
				Ok(())
			},
		)?;
		EndRun(Outcome::PASS).apply(entity)
	}

	/// Poses the agent `t` of the way from `grid_pos` to the next cell in
	/// `dir`: turned toward it, and bouncing along the way.
	fn pose(
		transform: &mut Transform,
		grid_pos: UVec2,
		dir: GridDirection,
		grid_to_world: &GridToWorld,
		t: f32,
	) {
		let from_world = grid_to_world.world_pos(grid_pos);
		let to_world = grid_to_world
			.world_pos(grid_to_world.clamped_add(grid_pos, dir.into()));
		let dir_vec: Vec3 = dir.into();
		let to_rot = transform.looking_to(-dir_vec, Vec3::Y).rotation;
		transform.rotation = transform.rotation.slerp(to_rot, t);
		let mut pos = from_world.lerp(to_world, t);
		pos.y = grid_to_world.offset.y
			+ bounce(t, 1) * grid_to_world.cell_width * 0.25;
		transform.translation = pos;
	}
}

impl Default for TranslateGrid {
	fn default() -> Self {
		Self {
			anim_duration: Duration::from_secs(1),
		}
	}
}

/// What a grid step moves: the agent's transform and cell, and the way it
/// faces on its grid.
type GridStep = (
	&'static mut Transform,
	&'static mut GridPos,
	&'static GridDirection,
	&'static GridToWorld,
);

/// Per-frame system: poses each [`Running`] [`TranslateGrid`] agent on its
/// way to the next cell, at the time on its clock since its run started.
pub(crate) fn translate_grid(
	query: Populated<(Entity, &TranslateGrid), With<Running>>,
	clocks: ClockQuery,
	mut agents: ActionOfQuery<GridStep>,
) -> Result {
	for (action, translate) in query.iter() {
		let t = (clocks.since_started(action)?.as_secs_f32()
			/ translate.anim_duration.as_secs_f32())
		.min(1.);
		let (mut transform, grid_pos, dir, grid_to_world) =
			agents.get_mut(action)?;
		TranslateGrid::pose(&mut transform, **grid_pos, *dir, grid_to_world, t);
	}
	Ok(())
}

// half-sine bounce, repeating `n` times across t ∈ [0,1]
fn bounce(t: f32, n: i32) -> f32 { (t * n as f32 * TAU).sin().abs() }

#[cfg(test)]
mod test {
	use super::*;
	use bevy::time::TimeUpdateStrategy;

	/// The agent lands on the next cell exactly `anim_duration` after the run
	/// starts on its clock, never at the update after.
	#[beet_core::test]
	fn lands_at_its_duration() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin, ActionPlugin))
			.insert_resource(TimeUpdateStrategy::ManualDuration(
				Duration::from_millis(70),
			))
			.add_observer(TranslateGrid::start)
			.add_systems(Update, translate_grid.after(RunClockSet));
		let landed = Store::<Option<Duration>>::default();
		let captured = landed.clone();
		app.add_observer(move |ev: On<Remove<Running>>, clocks: ClockQuery| {
			captured.set(clocks.since_started(ev.event().event_target()).ok());
		});
		let agent = app
			.world_mut()
			.spawn((
				Transform::default(),
				GridPos::new(UVec2::ZERO),
				GridDirection::Right,
				GridToWorld {
					map_width: 4.,
					cell_width: 1.,
					map_size: UVec2::splat(4),
					offset: Vec3::ZERO,
				},
				TranslateGrid::new(Duration::from_millis(300)),
			))
			.id();
		app.world_mut()
			.entity_mut(agent)
			.call_with::<(), Outcome>((), OutHandler::default())
			.unwrap();
		for _ in 0..10 {
			app.update();
		}
		landed.get().xpect_eq(Some(Duration::from_millis(300)));
		app.world()
			.get::<GridPos>(agent)
			.unwrap()
			.0
			.xpect_eq(UVec2::new(1, 0));
	}
}
