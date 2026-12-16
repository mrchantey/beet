//! [`RemoveEntity`], an action removing its entity.
use crate::prelude::*;
use beet_action::prelude::*;

/// An action removing its entity, passing first: its caller hears
/// [`Outcome::PASS`], then the entity goes as the update's commands apply.
/// Its entity is the one [`ActionOf`] relates it to, else its tree's agent
/// ([`AgentQuery`]), as a tween's is, and everything removing it takes goes
/// with it: its children, its attributes and every action related to it, this
/// one too where it is.
///
/// ```bsx
/// <RemoveEntity {ActionOf($entity:seed)}/>
/// ```
///
/// A bake records it as one remove of the entity, which takes the rest as a
/// resolve does, each relation the type registry marks linked by spawn
/// ([`ReflectRelationship`]), so a sample after it lacks them all and one
/// before it holds them again.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(ContinueRun)]
pub struct RemoveEntity;

impl RemoveEntity {
	/// Registers removes and their starts.
	pub(crate) fn register(app: &mut App) {
		app.register_type::<Self>().add_observer(Self::on_start);
	}

	/// As a run of a [`RemoveEntity`] starts, records and ends it, then
	/// removes its entity.
	fn on_start(
		ev: On<StartRunning<()>>,
		mut commands: Commands,
		removes: Query<(), With<RemoveEntity>>,
	) {
		let action = ev.event().entity;
		if !removes.contains(action) {
			return;
		}
		commands.queue(move |world: &mut World| {
			if let Err(err) = Self::run(world, action)
				&& let Ok(entity) = world.get_entity_mut(action)
				&& let Err(err) = FailRun::<Outcome>::new(err).apply(entity)
			{
				world.handle_command_error::<RemoveEntity>(err);
			}
		});
	}

	/// Records the removal where the player at the clock of `action`
	/// records, passes, then queues the removal of its entity.
	fn run(world: &mut World, action: Entity) -> Result {
		let (entity, clock) = world.with_state::<(AgentQuery, ClockQuery), _>(
			|(agents, clocks)| -> Result<(Entity, Entity)> {
				(agents.entity(action), clocks.clock(action)?).xok()
			},
		)?;
		if TimelinePlayer::records(world, clock) {
			let edit = TimelinePlayer::place(world, clock, action, entity).map(
				|target| TimelineEdit::Patch {
					target,
					op: PatchOp::Remove,
				},
			);
			TimelinePlayer::record(world, clock, edit);
		}
		EndRun(Outcome::PASS).apply(world.entity_mut(action))?;
		world.commands().entity(entity).try_despawn();
		Ok(())
	}
}
