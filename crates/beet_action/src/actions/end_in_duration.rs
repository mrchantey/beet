//! Duration-delayed return action.
use crate::prelude::*;
use beet_core::prelude::*;
use core::marker::PhantomData;

/// Runs for a duration on its [`RunClock`], then ends with the stored value:
/// a wait.
///
/// A long-running action: [`ContinueRun`] keeps the call pending, and as it
/// starts a [`RunWake`] says when on its clock it ends, exactly `duration`
/// later, so a run following it starts at that instant. Because it stays
/// [`Running`] it can be interrupted first. Pair with [`Fallback`] to race a
/// timeout against a child.
///
/// # Example
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// # let mut world = (MinimalPlugins, AsyncPlugin, ActionPlugin).into_world();
/// world.spawn(EndInDuration::pass(Duration::from_secs(2)));
/// ```
#[derive(Debug, Clone, Component, Reflect)]
#[require(ContinueRun<In, Out>)]
#[reflect(Component)]
pub struct EndInDuration<In = (), Out = Outcome>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync + Clone,
{
	/// How long to run before ending.
	pub duration: Duration,
	/// The value to end with once the duration elapses.
	pub value: Out,
	#[reflect(ignore)]
	_marker: PhantomData<fn() -> In>,
}

impl<In, Out> EndInDuration<In, Out>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync + Clone,
{
	/// Run `duration`, then end with `value`.
	pub fn new(value: Out, duration: Duration) -> Self {
		Self {
			value,
			duration,
			_marker: PhantomData,
		}
	}
}

impl<In, Out> Default for EndInDuration<In, Out>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync + Clone + Default,
{
	fn default() -> Self { Self::new(Out::default(), Duration::from_secs(1)) }
}

impl EndInDuration<(), Outcome> {
	/// End with [`Outcome::PASS`] after `duration`.
	pub fn pass(duration: Duration) -> Self {
		Self::new(Outcome::PASS, duration)
	}
	/// End with [`Outcome::FAIL`] after `duration`.
	pub fn fail(duration: Duration) -> Self {
		Self::new(Outcome::FAIL, duration)
	}
}

impl<In, Out> EndInDuration<In, Out>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync + Clone,
{
	/// As a run starts, says when on its clock it ends.
	pub(crate) fn start(
		ev: On<StartRunning<In>>,
		mut commands: Commands,
		actions: Query<&Self, With<Running<Out>>>,
		clocks: ClockQuery,
	) -> Result {
		let entity = ev.event().entity;
		let Ok(action) = actions.get(entity) else {
			return Ok(());
		};
		let at = clocks.now(entity)? + action.duration;
		commands.entity(entity).insert(RunWake::new(at, Self::end));
		Ok(())
	}

	/// Ends the run with its value.
	fn end(entity: EntityWorldMut) -> Result {
		let Some(value) =
			entity.get::<Self>().map(|action| action.value.clone())
		else {
			bevybail!("the run's `EndInDuration` was removed before it ended");
		};
		EndRun(value).apply(entity)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use bevy::time::TimeUpdateStrategy;

	/// A call replacing a run whose caller dropped its call measures from its
	/// own start, never the dropped one's.
	#[beet_core::test]
	async fn a_replaced_run_measures_from_its_start() {
		let mut world =
			(MinimalPlugins, AsyncPlugin, ActionPlugin).into_world();
		world.insert_resource(TimeUpdateStrategy::ManualDuration(
			Duration::from_secs(3),
		));
		let entity = world
			.spawn(EndInDuration::pass(Duration::from_secs(10)))
			.insert(Running::<Outcome>::new(OutHandler::default()))
			.id();
		let since_started = |world: &mut World| {
			world
				.with_state::<ClockQuery, _>(|clocks| {
					clocks.since_started(entity)
				})
				.unwrap()
		};
		for _ in 0..3 {
			world.update_local();
		}
		(since_started(&mut world) > Duration::ZERO).xpect_true();
		world
			.entity_mut(entity)
			.insert(Running::<Outcome>::new(OutHandler::default()));
		world.flush();
		since_started(&mut world).xpect_eq(Duration::ZERO);
	}

	#[beet_core::test]
	async fn returns_after_delay() {
		(MinimalPlugins, AsyncPlugin, ActionPlugin)
			.into_world()
			.spawn(EndInDuration::pass(Duration::from_millis(10)))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}

	#[beet_core::test]
	async fn fallback_races_timeout_against_slow_child() {
		// the slow child takes far longer than the fast sibling
		(MinimalPlugins, AsyncPlugin, ActionPlugin)
			.into_world()
			.spawn((Fallback::new(), children![
				EndInDuration::fail(Duration::from_millis(20)),
				EndInDuration::pass(Duration::from_millis(1)),
			]))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}
}
