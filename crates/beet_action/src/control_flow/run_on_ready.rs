//! Turning a load into a run: the [`RunOnReady`] verb calls an entity's
//! behavior when its template's [`Ready`] sweep reaches it.
use crate::prelude::*;
use beet_core::prelude::*;

/// Load verb: on this entity's [`Ready`], run its behavior, `() -> Outcome`
/// else `() -> ()`, and write no exit, so a loaded scene's behavior runs as
/// long as the world does.
///
/// Sits directly on the action it drives, and fires on every load:
///
/// ```bsx
/// <Repeat {RunOnReady}> .. </Repeat>   // a behavior idling from load
/// ```
///
/// A process's answer is `beet_net`'s `CallOnReady`, the request-shaped
/// adapter over the same gate: argv in, stdout and the exit code out. Nothing
/// awaits a `RunOnReady`: a finite behavior completes, an endless one runs
/// until a despawn or an [`InterruptRun`] above it, and only an error
/// propagates, through the world's error handler. A subtree the build failed,
/// or one held [`Inert`], runs nothing ([`LoadGate`]).
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::observe(run_on_ready))]
pub struct RunOnReady;

impl RunOnReady {
	/// Call `entity`'s behavior, `() -> Outcome` else `() -> ()`, resolving
	/// once it does. An [`Outcome`] is a branch rather than an error, so a
	/// `Fail` resolves `Ok` too.
	pub async fn call(entity: &AsyncEntity) -> Result {
		entity
			.with(|mut entity| Self::start(&mut entity))
			.await
			.flatten()?
			.wait()
			.await
	}

	/// Start `entity`'s behavior now as [`Self::call`] does, answering the wait
	/// for its end, so several start in one world access and begin at the same
	/// instant on their clock.
	///
	/// # Errors
	/// Errors where the entity has no such behavior, or it fails to start.
	pub fn start(entity: &mut EntityWorldMut) -> Result<ReadyRun> {
		match entity
			.get::<ActionMeta>()
			.is_some_and(|meta| meta.matches::<(), Outcome>())
		{
			true => ReadyRun::Outcome(entity.start_call(())?),
			false => ReadyRun::Unit(entity.start_call(())?),
		}
		.xok()
	}
}

/// A behavior [`RunOnReady::start`] began, dropped to stop it.
pub enum ReadyRun {
	/// One answering an [`Outcome`].
	Outcome(CallRx<Outcome>),
	/// One answering nothing.
	Unit(CallRx<()>),
}

impl ReadyRun {
	/// Resolves once the behavior ends, whatever its [`Outcome`].
	///
	/// # Errors
	/// Errors as the behavior does.
	pub async fn wait(self) -> Result {
		match self {
			Self::Outcome(call) => call.wait().await.map(|_| ()),
			Self::Unit(call) => call.wait().await,
		}
	}
}

/// Whether a load reaching an entity runs it, the gate every load verb
/// shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadGate {
	/// Run the entity's action.
	Run,
	/// An [`Inert`] subtree runs nothing, and owes nothing on failure either:
	/// whoever built it holds the result.
	Inert,
	/// The build failed: the [`TemplateError`] sits on the loaded root, an
	/// ancestor (or self) of every swept entity.
	Failed,
}

/// The [`LoadGate`] of an entity a load reaches.
#[derive(SystemParam)]
pub struct LoadGateQuery<'w, 's> {
	inert: AncestorQuery<'w, 's, (), With<Inert>>,
	ancestors: Query<'w, 's, &'static ChildOf>,
	errors: Query<'w, 's, (), With<TemplateError>>,
}

impl LoadGateQuery<'_, '_> {
	/// Whether a load reaching `entity` runs it.
	pub fn gate(&self, entity: Entity) -> LoadGate {
		if self.inert.contains(entity) {
			LoadGate::Inert
		} else if self
			.ancestors
			.iter_ancestors_inclusive(entity)
			.any(|entity| self.errors.contains(entity))
		{
			LoadGate::Failed
		} else {
			LoadGate::Run
		}
	}
}

/// On the entity's [`Ready`], queue [`RunOnReady::call`] if its gate opens. A
/// failed build reports through its [`TemplateError`], so nothing more is
/// owed here.
fn run_on_ready(ev: On<Ready>, gate: LoadGateQuery, mut commands: Commands) {
	if gate.gate(ev.entity) != LoadGate::Run {
		return;
	}
	commands.entity(ev.entity).queue_async_local(
		async move |entity: AsyncEntity| RunOnReady::call(&entity).await,
	);
}

#[cfg(test)]
mod test {
	use super::*;

	/// Load `extra`'s subtree holding one [`RunOnReady`] behavior, answering
	/// whether it ran.
	async fn ran_under(extra: impl Bundle) -> bool {
		let ran = Store::new(false);
		let recorded = ran.clone();
		let mut world = (MinimalPlugins, ActionPlugin).into_world();
		let child = world
			.spawn((extra, children![(
				RunOnReady,
				Action::<(), Outcome>::new_pure(
					move |_: ActionContext| -> Result<Outcome> {
						recorded.set(true);
						Outcome::FAIL.xok()
					}
				),
			)]))
			.flush();
		let child = world.entity(child).get::<Children>().unwrap()[0];
		world.entity_mut(child).trigger(|entity| Ready { entity });
		AsyncRunner::settle_async_tasks(&mut world).await;
		ran.get()
	}

	/// A load runs its verb, a failing behavior included, and none in an
	/// [`Inert`] subtree or under a failed build.
	#[beet_core::test]
	async fn runs_unless_inert_or_failed() {
		ran_under(()).await.xpect_true();
		ran_under(Inert).await.xpect_false();
		ran_under(TemplateError::new(bevyhow!("boom")))
			.await
			.xpect_false();
	}

	/// No exit: the world keeps running after the behavior resolves.
	#[beet_core::test]
	async fn writes_no_exit() {
		let mut world = (MinimalPlugins, ActionPlugin).into_world();
		world
			.spawn((
				RunOnReady,
				Action::<(), Outcome>::new_fixed(Outcome::PASS),
			))
			.trigger(|entity| Ready { entity });
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.should_exit().xpect_none();
	}
}
