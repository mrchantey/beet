//! Turning an event into a run: the [`RunOn`] verb calls an entity's behavior
//! each time a global event fires.
use crate::prelude::*;
use beet_core::prelude::*;
use core::marker::PhantomData;

/// Event verb: each time the global event `E` fires, run this entity's
/// behavior, `() -> Outcome` else `() -> ()`, as [`RunOnReady`] does on a
/// load, so a scene reacts to an event with no observer of its own:
///
/// ```bsx
/// <Sequence {RunOn<Shaken>}> .. </Sequence>   // a reaction to every shake
/// ```
///
/// Each instantiation is installed by the crate owning `E`,
/// `app.install_types::<RunOn<Shaken>>()`, which registers it and adds the one
/// observer running every entity carrying it. Like a load, an event runs
/// nothing in an [`Inert`] subtree or under a failed build ([`LoadGate`]), and
/// an event firing while a run is still going starts another.
#[derive(Component, Reflect)]
#[reflect(Component, Default)]
pub struct RunOn<E: 'static + Send + Sync + TypePath + Event>(
	#[reflect(ignore)] PhantomData<fn() -> E>,
);

impl<E: 'static + Send + Sync + TypePath + Event> Default for RunOn<E> {
	fn default() -> Self { Self(PhantomData) }
}

impl<E: 'static + Send + Sync + TypePath + Event> Clone for RunOn<E> {
	fn clone(&self) -> Self { Self::default() }
}

impl<E: 'static + Send + Sync + TypePath + Event> core::fmt::Debug
	for RunOn<E>
{
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "RunOn<{}>", E::short_type_path())
	}
}

impl<E: 'static + Send + Sync + TypePath + Event> TypeInstaller for RunOn<E> {
	/// Register this instantiation and its observer, once however often it is
	/// installed.
	fn install(app: &mut App) {
		if app
			.world()
			.resource::<AppTypeRegistry>()
			.read()
			.contains(core::any::TypeId::of::<Self>())
		{
			return;
		}
		app.register_type::<Self>().add_observer(run_on::<E>);
	}
}

/// On `E`, queue [`RunOnReady::call`] for every [`RunOn<E>`] whose gate
/// opens.
fn run_on<E: 'static + Send + Sync + TypePath + Event>(
	_: On<E>,
	targets: Query<Entity, With<RunOn<E>>>,
	gate: LoadGateQuery,
	mut commands: Commands,
) {
	for entity in targets
		.iter()
		.filter(|entity| gate.gate(*entity) == LoadGate::Run)
	{
		commands.entity(entity).queue_async_local(
			async move |entity: AsyncEntity| RunOnReady::call(&entity).await,
		);
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[derive(Event, Reflect)]
	struct Rang;

	/// A world counting each run of a behavior under `extra`, run on [`Rang`].
	fn app_counting(extra: impl Bundle) -> (App, Store<u32>) {
		let runs = Store::new(0);
		let recorded = runs.clone();
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ActionPlugin))
			.install_types::<(RunOn<Rang>, RunOn<Rang>)>();
		app.world_mut().spawn((extra, children![(
			RunOn::<Rang>::default(),
			Action::<(), Outcome>::new_pure(
				move |_: ActionContext| -> Result<Outcome> {
					recorded.set(recorded.get() + 1);
					Outcome::PASS.xok()
				}
			),
		)]));
		(app, runs)
	}

	/// Every firing runs the behavior once, however often the verb was
	/// installed.
	#[beet_core::test]
	async fn runs_on_each_event() {
		let (mut app, runs) = app_counting(());
		let world = app.world_mut();
		world.trigger(Rang);
		AsyncRunner::settle_async_tasks(world).await;
		world.trigger(Rang);
		AsyncRunner::settle_async_tasks(world).await;
		runs.get().xpect_eq(2);
	}

	/// An [`Inert`] subtree runs nothing.
	#[beet_core::test]
	async fn inert_runs_nothing() {
		let (mut app, runs) = app_counting(Inert);
		let world = app.world_mut();
		world.trigger(Rang);
		AsyncRunner::settle_async_tasks(world).await;
		runs.get().xpect_eq(0);
	}
}
