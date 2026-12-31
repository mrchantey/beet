//! Long-running action support and action-to-observer fan-out.
//!
//! In the async action model a handler resolves its [`OutHandler`] to
//! complete a call. A *long-running* action instead defers completion: the
//! [`ContinueRun`] action stores the [`OutHandler`] in a [`Running`] component
//! and returns without resolving it. Some later system or event ends the run
//! by queuing an [`EndRun`] command, which removes [`Running`] and resolves
//! the stored handler with a value.
//!
//! Calling a [`ContinueRun`] also fires an [`StartRunning`] event carrying the
//! input, so any number of observers can react to the parked call. One of them
//! resolves it by queuing an [`EndRun`]; with no observer the call simply parks
//! on its [`Running`]. This is how a boot notification reaches a bystander that
//! wants the request but holds nothing open, ie a thread kicking itself off.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::event::SetEntityEventTarget;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use bevy::reflect::GetTypeRegistration;
use bevy::reflect::Typed;
use core::marker::PhantomData;

/// Marks an action as actively running, holding the deferred [`OutHandler`]
/// used to complete the original call.
///
/// Inserted by [`ContinueRun::start_running`] (the action behind [`ContinueRun`]) and
/// removed by [`EndRun`]. Stored as
/// [`SparseSet`](bevy::ecs::component::StorageType::SparseSet) since it is
/// frequently added and removed. It is a call in flight, so it registers with
/// the entity's [`ActionCalls`] and an [`InterruptRun`] above it resolves it
/// whatever `T` is. A caller dropping its future interrupts the run as it
/// cancels an async call (see [`CancelToken`]), so a race's loser never stays
/// parked.
#[derive(Component)]
#[component(
	storage = "SparseSet",
	on_add = ActionCalls::register_running::<T>,
	on_insert = Self::on_insert,
)]
#[require(ActionCalls)]
pub struct Running<T = Outcome>
where
	T: 'static + Send + Sync,
{
	out_handler: OutHandler<T>,
	/// Ends the watch of its caller as the run ends.
	stop_watch: Option<CancelGuard>,
}

impl<T> Running<T>
where
	T: 'static + Send + Sync,
{
	/// Wrap the deferred [`OutHandler`].
	pub fn new(out_handler: OutHandler<T>) -> Self {
		Self {
			out_handler,
			stop_watch: None,
		}
	}

	/// Stamps the run's start on its clock ([`RunStarted`]) and queues the
	/// watch of a run its caller can cancel.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		world
			.commands()
			.entity(cx.entity)
			.queue_silenced(RunStarted::stamp)
			.queue_silenced(Self::watch);
	}

	/// Watches the caller of the entity's run, interrupting the run once the
	/// caller is gone. The watch is an idle wait held by the entity's
	/// [`ActionCalls`], so its tree is working from the moment the caller
	/// goes until the run is interrupted, and it ends with the run.
	fn watch(mut entity: EntityWorldMut) {
		let Some(token) = entity
			.get::<Self>()
			.filter(|running| running.stop_watch.is_none())
			.map(|running| running.out_handler.cancel_token())
			.filter(CancelToken::can_cancel)
		else {
			return;
		};
		let (stop_watch, stopped) = CancelGuard::new();
		let task =
			entity.run_task(async move |entity: AsyncEntity| -> Result {
				let cancelled = token.clone().cancelled();
				let stopped = async move {
					stopped.cancelled().await;
					false
				};
				let cancelled = async move {
					cancelled.await;
					true
				};
				let cancelled = AsyncSpawner::idle(
					beet_core::exports::futures_lite::future::or(
						cancelled, stopped,
					),
				)
				.await;
				if !cancelled {
					return Ok(());
				}
				entity
					.with_world(move |world, entity| {
						let current = world
							.get::<Self>(entity)
							.map(|running| running.out_handler.cancel_token());
						if current
							.is_some_and(|current| current.same_call(&token))
						{
							ActionCalls::interrupt_running::<T>(world, entity)
						} else {
							Ok(())
						}
					})
					.await?
			});
		if let Some(mut running) = entity.get_mut::<Self>() {
			running.stop_watch = Some(stop_watch);
		}
		ActionCalls::hold_watch(&mut entity, task);
	}

	/// Resolve the deferred handler with `value`, completing the call.
	///
	/// # Errors
	/// Propagates any error from the [`OutHandler`].
	pub fn end(self, world: &mut World, value: T) -> Result {
		self.out_handler.call_world(world, Ok(value))
	}

	/// Resolve the deferred handler with `error`, completing the call as failed.
	///
	/// # Errors
	/// Propagates any error from the [`OutHandler`].
	pub fn fail(self, world: &mut World, error: BevyError) -> Result {
		self.out_handler.call_world(world, Err(error))
	}

	/// Resolve the deferred handler with [`ControlFlowError::Interrupted`],
	/// completing the call as interrupted.
	///
	/// # Errors
	/// Propagates any error from the [`OutHandler`].
	pub fn interrupt(self, world: &mut World) -> Result {
		self.fail(world, ControlFlowError::Interrupted.into())
	}
}

/// Errors produced when an action call is ended by control flow rather than
/// completing normally.
#[derive(Debug, thiserror::Error)]
pub enum ControlFlowError {
	/// An action call was stopped before it could resolve: an [`InterruptRun`]
	/// above it, a sibling failing or winning a race, its [`Running`] removed,
	/// or its entity despawned.
	#[error("the running action was interrupted")]
	Interrupted,
	/// Every facet a [`RunningSet`] declares declined its start, so nothing
	/// held the run open.
	#[error("declared facets [{}] all declined this start", labels.join(", "))]
	NoneStarted {
		/// The label of each declared facet.
		labels: Vec<SmolStr>,
	},
}

impl ControlFlowError {
	/// Whether `err` is an interruption, so a caller can treat a run ended by
	/// control flow as neither a result nor a fault.
	pub fn is_interrupted(err: &BevyError) -> bool {
		matches!(err.downcast_ref::<Self>(), Some(Self::Interrupted))
	}

	/// The label of each facet declared where `err` is a start they all
	/// declined, so a caller can say what it could have asked for.
	pub fn none_started(err: &BevyError) -> Option<&[SmolStr]> {
		match err.downcast_ref::<Self>() {
			Some(Self::NoneStarted { labels }) => Some(labels),
			_ => None,
		}
	}
}

/// Entity event carrying an action's input to its observers behind a shared
/// handle, so many observers can read it and one can take it.
///
/// Fired by [`ContinueRun::start_running`] on the caller once a [`Running<Out>`] is in place.
/// The response returns through that [`Running`] plus an [`EndRun`], not through
/// this event, so the non-[`Clone`] `Request`/`Response` bodies are a non-issue.
/// Cheaply cloned via the inner [`Arc`] (no `In: Clone` bound); all clones share
/// one slot, so a [`take`](Self::take) by any is seen by all.
///
/// Delivery is a [`ScopedTrigger`]: a caller declaring
/// [`SweepDescendants<StartRunning<In>>`](SweepDescendants) sweeps the event
/// over its subtree, deepest first and itself last, so a descendant start verb
/// (`CallOnStart`) observes its own entity exactly as `CallOnReady` observes
/// its own `Ready`. A bare caller fires on itself alone.
// `TypePath` so that declaration is itself reflectable, ie registering
// `SweepDescendants<StartRunning<Request>>` for markup.
#[derive(TypePath)]
pub struct StartRunning<In: 'static + Send + Sync> {
	/// The entity this instance is firing on: the caller, or under a sweep the
	/// swept entity.
	pub entity: Entity,
	value: Arc<Mutex<Option<In>>>,
}

impl<In: 'static + Send + Sync> Event for StartRunning<In> {
	type Trigger<'a> = ScopedTrigger<Self>;
}

impl<In: 'static + Send + Sync> EntityEvent for StartRunning<In> {
	fn event_target(&self) -> Entity { self.entity }
}

impl<In: 'static + Send + Sync> SetEntityEventTarget for StartRunning<In> {
	fn set_event_target(&mut self, entity: Entity) { self.entity = entity; }
}

impl<In: 'static + Send + Sync> Clone for StartRunning<In> {
	fn clone(&self) -> Self {
		Self {
			entity: self.entity,
			value: self.value.clone(),
		}
	}
}

impl<In: 'static + Send + Sync> StartRunning<In> {
	/// Wrap `input` in a shared slot targeting `entity`.
	pub fn new(entity: Entity, input: In) -> Self {
		Self {
			entity,
			value: Arc::new(Mutex::new(Some(input))),
		}
	}

	/// Read the input without consuming it.
	///
	/// # Errors
	/// Errors if the input has already been [`take`](Self::take)n. A [`Mutex`]
	/// guard cannot lend `&In` past its own lifetime, hence the closure form.
	pub fn with<O>(&self, func: impl FnOnce(&In) -> O) -> Result<O> {
		self.value
			.lock()
			.unwrap()
			.as_ref()
			.map(func)
			.ok_or_else(|| bevyhow!("StartRunning input already taken"))
	}

	/// Take ownership of the input.
	///
	/// # Errors
	/// Errors if the input has already been taken.
	pub fn take(&self) -> Result<In> {
		self.value
			.lock()
			.unwrap()
			.take()
			.ok_or_else(|| bevyhow!("StartRunning input already taken"))
	}
}

/// Turns an action into a long-running, fan-out one: the single "park and emit"
/// primitive.
///
/// When called, the [`ContinueRun::start_running`] handler stores the [`OutHandler`] on a
/// [`Running`] component (so the call stays pending until an [`EndRun`] is
/// queued) and fires an [`StartRunning`] carrying the input to any observers. A
/// behavior-tree action parks with no observer; an entity whose long-running
/// work is a set of facets uses [`RunningSet`] instead, which parks the same way
/// and additionally drives them.
///
/// Never colocate an explicit `Action<In, Out>` (eg a handler, or a `Router`)
/// with a `ContinueRun<In, Out>`: explicit-beats-required would silently replace
/// the parking action and every dependent (eg a server's boot) goes inert. The
/// provider-integrity guard ([`Action::assert_provider`]) raises instead; move
/// the explicit action to its own entity.
#[derive(Component)]
#[require(Action<In, Out> = ContinueRun::<In, Out>::start_running())]
#[component(on_add = Action::<In, Out>::assert_provider::<Self>)]
pub struct ContinueRun<In = (), Out = Outcome>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync,
{
	_marker: PhantomData<fn() -> (In, Out)>,
}

impl<In, Out> Clone for ContinueRun<In, Out>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync,
{
	fn clone(&self) -> Self {
		Self {
			_marker: PhantomData,
		}
	}
}

impl<In, Out> Default for ContinueRun<In, Out>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync,
{
	fn default() -> Self {
		Self {
			_marker: PhantomData,
		}
	}
}

impl ContinueRun {
	/// Create a default `ContinueRun<(), ()>`.
	pub fn new() -> Self { Self::default() }
}

impl<In, Out> ContinueRun<In, Out>
where
	In: 'static + Send + Sync,
	Out: 'static + Send + Sync,
{
	/// The [`Action`] backing [`ContinueRun`]: stores the [`OutHandler`] in a
	/// [`Running`] component (leaving the call pending) and fires an [`StartRunning`]
	/// with the input for any observers.
	pub fn start_running() -> Action<In, Out> {
		Action::new(
			ActionMeta::of::<ContinueRun<In, Out>, In, Out>(),
			|ActionCall {
			     mut commands,
			     caller,
			     input,
			     out_handler,
			 }| {
				// park the call on a `Running<Out>`, then fan the input out to any
				// `StartRunning<In>` observers; `Running` is inserted first so a
				// synchronous `EndRun` from an observer always lands on it.
				commands
					.commands
					.entity(caller)
					.insert(Running::new(out_handler))
					.trigger(move |entity| StartRunning::new(entity, input));
				Ok(())
			},
		)
	}
}

/// Ends a [`Running`] action, resolving its deferred [`OutHandler`].
///
/// Queue on an entity to remove its [`Running<T>`] and complete the original
/// call with the wrapped value.
pub struct EndRun<T = Outcome>(pub T)
where
	T: 'static + Send + Sync;

impl<T> EntityCommand for EndRun<T>
where
	T: 'static + Send + Sync,
{
	type Out = Result;

	fn apply(self, mut entity: EntityWorldMut) -> Result {
		entity.remove::<RunWake>();
		let running = entity.take::<Running<T>>().ok_or_else(|| {
			bevyhow!(
				"EndRun expected a Running<{}> component",
				TypeName::of::<T>()
			)
		})?;
		running.end(entity.into_world_mut(), self.0)
	}
}

/// Fails a [`Running`] action, resolving its deferred [`OutHandler`] with an
/// error: the [`EndRun`] counterpart for a run that could not start, or one a
/// facet aborted.
///
/// Queue on an entity to remove its [`Running<T>`] and fail the original call.
/// With no `Running` (the call already resolved) the error is returned instead,
/// so it surfaces through the caller's own error path rather than vanishing.
pub struct FailRun<T = Outcome> {
	error: BevyError,
	_marker: PhantomData<fn() -> T>,
}

impl<T> FailRun<T>
where
	T: 'static + Send + Sync,
{
	/// Fail the entity's `Running<T>` with `error`.
	pub fn new(error: impl Into<BevyError>) -> Self {
		Self {
			error: error.into(),
			_marker: PhantomData,
		}
	}
}

impl<T> EntityCommand for FailRun<T>
where
	T: 'static + Send + Sync,
{
	type Out = Result;

	fn apply(self, mut entity: EntityWorldMut) -> Result {
		entity.remove::<RunWake>();
		match entity.take::<Running<T>>() {
			Some(running) => running.fail(entity.into_world_mut(), self.error),
			None => Err(self.error),
		}
	}
}

/// Prevents [`InterruptRun`] from interrupting this entity's actions, its
/// parked [`Running`] and its async calls alike.
///
/// Interruption only ever descends from an ancestor, so a direct
/// [`EndRun`] on the entity itself still resolves it.
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub struct NoInterrupt;

/// Asks everything beneath an entity to stop, whatever kind of action it is:
/// every descendant's [`ActionCalls`], each async call in flight and each
/// parked [`Running`] whatever its output, their callers resolving as
/// [`ControlFlowError::Interrupted`].
///
/// Descendants carrying [`NoInterrupt`] are skipped, and the target entity
/// itself is left alone, being the one interrupting or only just started.
/// The descendants' other tasks ([`EntityTasks`], ie a server's connections)
/// keep running; [`all`](Self::all) stops those too, as [`StopTasks`]
/// alone does, [`NoInterrupt`] guarding actions only.
///
/// Queue on an entity whose subtree should stop, ie before re-running a
/// parent:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// let mut world = AsyncPlugin::world();
/// let parent = world.spawn(children![ContinueRun::<(), Outcome>::default()]).id();
/// world.commands().entity(parent).queue(InterruptRun::new());
/// world.flush();
/// ```
#[derive(Debug, Default, Clone)]
pub struct InterruptRun {
	/// Whether the descendants' other tasks are stopped too.
	tasks: bool,
}

impl InterruptRun {
	/// Interrupt the actions beneath the entity, leaving its other tasks.
	pub fn new() -> Self { Self::default() }

	/// Interrupt the actions beneath the entity and stop its other tasks.
	pub fn all() -> Self { Self { tasks: true } }
}

impl EntityCommand for InterruptRun {
	type Out = Result;

	fn apply(self, entity: EntityWorldMut) -> Result {
		let target = entity.id();
		let world = entity.into_world_mut();
		let interruptible = world.with_state::<(
			Query<(), (With<ActionCalls>, Without<NoInterrupt>)>,
			Query<&Children>,
		), _>(|(calls, children)| {
			children
				.iter_descendants(target)
				.filter(|child| calls.contains(*child))
				.collect::<Vec<_>>()
		});
		for child in interruptible {
			ActionCalls::interrupt(world, child)?;
		}
		if self.tasks
			&& let Ok(entity) = world.get_entity_mut(target)
		{
			StopTasks.apply(entity);
		}
		Ok(())
	}
}

/// Registers the long-running action lifecycle for an `In`/`Out` pair:
/// [`EndInDuration`] reflection and its start.
pub(crate) fn running_plugin<In, Out>(app: &mut App)
where
	In: 'static + Send + Sync + TypePath,
	Out: 'static
		+ Send
		+ Sync
		+ Clone
		+ Default
		+ FromReflect
		+ Typed
		+ GetTypeRegistration,
{
	use bevy::reflect::std_traits::ReflectDefault;
	app.register_type::<EndInDuration<In, Out>>()
		// a markup `<EndInDuration duration="1s"/>` only sets `duration`, so the
		// reflect path builds the rest from `Default`; register `ReflectDefault` for
		// the concrete type (the derive can't carry `#[reflect(Default)]`, since not
		// every `Out` is `Default`).
		.register_type_data::<EndInDuration<In, Out>, ReflectDefault>()
		.add_observer(EndInDuration::<In, Out>::start);
}

#[cfg(test)]
mod test {
	use crate::actions::test_ext::Gate;
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn take_and_with_share_one_slot() {
		let ev = StartRunning::new(Entity::PLACEHOLDER, 42u32);
		let clone = ev.clone();
		ev.with(|value| *value).unwrap().xpect_eq(42);
		ev.take().unwrap().xpect_eq(42);
		// the clone shares the slot, so it sees the value already taken
		clone.take().xpect_err();
		clone.with(|value| *value).xpect_err();
	}

	/// Colocating an explicit same-pair action with a [`ContinueRun`] silently
	/// replaces its parking action (explicit-beats-required); the
	/// provider-integrity guard raises instead of leaving a dead server.
	#[beet_core::test]
	#[should_panic = "lost its action slot"]
	fn clobbered_parking_action_raises() {
		World::new().spawn((
			ContinueRun::<(), Outcome>::default(),
			Action::<(), Outcome>::new_pure(|_: ActionContext| Outcome::PASS),
		));
	}

	#[beet_core::test]
	async fn fans_out_and_resolves() {
		let mut world = AsyncPlugin::world();
		let entity = world.spawn(ContinueRun::<(), Outcome>::default()).id();
		// an observer resolves the pending call when the input fans out to it
		world.entity_mut(entity).observe_any(
			|ev: On<StartRunning<()>>, mut commands: Commands| {
				commands.entity(ev.entity).queue(EndRun(Outcome::PASS));
			},
		);

		let store = Store::<Option<Outcome>>::default();
		let captured = store.clone();
		world
			.entity_mut(entity)
			.call_with(
				(),
				OutHandler::<Outcome>::new(move |_, result| {
					captured.set(Some(result?));
					Ok(())
				}),
			)
			.unwrap();
		world.flush();

		world.get::<Running<Outcome>>(entity).xpect_none();
		store.get().xpect_eq(Some(Outcome::PASS));
	}

	#[beet_core::test]
	async fn defers_until_end_run() {
		let mut world = AsyncPlugin::world();
		let entity = world.spawn(ContinueRun::<(), Outcome>::default()).id();

		let store = Store::<Option<Outcome>>::default();
		world
			.entity_mut(entity)
			.call_with(
				(),
				OutHandler::<Outcome>::new(move |_, result| {
					store.set(Some(result?));
					Ok(())
				}),
			)
			.unwrap();

		// the call is pending: Running holds the handler, store is unset
		world.get::<Running<Outcome>>(entity).xpect_some();
		store.get().xpect_none();

		world.commands().entity(entity).queue(EndRun(Outcome::PASS));
		world.flush();

		world.get::<Running<Outcome>>(entity).xpect_none();
		store.get().xpect_eq(Some(Outcome::PASS));
	}

	fn spawn_running_child(
		world: &mut World,
		store: Store<Option<bool>>,
	) -> (Entity, Entity) {
		let child = world.spawn(ContinueRun::<(), Outcome>::default()).id();
		let parent = world.spawn(children![]).add_child(child).id();
		world
			.entity_mut(child)
			.call_with(
				(),
				OutHandler::<Outcome>::new(move |_, result| {
					store.set(Some(result.is_err()));
					Ok(())
				}),
			)
			.unwrap();
		world.get::<Running<Outcome>>(child).xpect_some();
		(parent, child)
	}

	#[beet_core::test]
	async fn interrupts_running_descendants() {
		let mut world = AsyncPlugin::world();
		let store = Store::<Option<bool>>::default();
		let (parent, child) = spawn_running_child(&mut world, store.clone());

		world.commands().entity(parent).queue(InterruptRun::new());
		world.flush();

		world.get::<Running<Outcome>>(child).xpect_none();
		store.get().xpect_eq(Some(true));
	}

	/// What landed in a [`Subtree`] once its gate was released.
	#[derive(Debug, PartialEq)]
	struct Landed {
		action: bool,
		guarded: bool,
		task: bool,
	}

	impl Landed {
		/// How many of the subtree's works landed.
		fn count(&self) -> usize {
			[self.action, self.guarded, self.task]
				.into_iter()
				.filter(|landed| *landed)
				.count()
		}
	}

	/// A parent over an async action in flight, a second carrying
	/// [`NoInterrupt`], and an entity task standing in for a server's
	/// connection, each held at one gate and setting its store once past it.
	struct Subtree {
		parent: Entity,
		gate: Gate,
		action: Store<bool>,
		guarded: Store<bool>,
		task: Store<bool>,
	}

	impl Subtree {
		fn spawn(world: &mut World) -> Self {
			let gate = Gate::default();
			let (action, guarded, task) = default();
			let parent = world
				.spawn(children![
					gate.action(Store::clone(&action)),
					(NoInterrupt, gate.action(Store::clone(&guarded))),
				])
				.id();
			let callees =
				world.entity(parent).get::<Children>().unwrap().to_vec();
			for callee in callees {
				world
					.commands()
					.entity(callee)
					.call((), OutHandler::<Outcome>::default());
			}
			let task_gate = gate.clone();
			let task_store = Store::clone(&task);
			world.spawn(ChildOf(parent)).run_async(move |_| async move {
				task_gate.pass().await;
				task_store.set(true);
			});
			world.flush();
			Self {
				parent,
				gate,
				action,
				guarded,
				task,
			}
		}

		/// Stop the subtree with `command` once all three works are parked,
		/// release its gate to those `expected` to land, then check those
		/// alone did.
		async fn stop(
			self,
			world: &mut World,
			command: impl EntityCommand<Out = Result>,
			expected: Landed,
		) {
			let gate = self.gate.clone();
			world
				.run_async_then(move |_| async move {
					gate.await_parked(3).await;
				})
				.await;
			command.apply(world.entity_mut(self.parent)).unwrap();
			self.gate.release(world, expected.count()).await;
			Landed {
				action: self.action.get(),
				guarded: self.guarded.get(),
				task: self.task.get(),
			}
			.xpect_eq(expected);
		}
	}

	#[beet_core::test]
	async fn interrupt_stops_actions_and_leaves_tasks() {
		let mut world = AsyncPlugin::world();
		Subtree::spawn(&mut world)
			.stop(&mut world, InterruptRun::new(), Landed {
				action: false,
				guarded: true,
				task: true,
			})
			.await;
	}

	#[beet_core::test]
	async fn stop_tasks_leaves_actions() {
		let mut world = AsyncPlugin::world();
		Subtree::spawn(&mut world)
			.stop(
				&mut world,
				|entity: EntityWorldMut| -> Result {
					StopTasks.apply(entity);
					Ok(())
				},
				Landed {
					action: true,
					guarded: true,
					task: false,
				},
			)
			.await;
	}

	#[beet_core::test]
	async fn interrupt_all_stops_both() {
		let mut world = AsyncPlugin::world();
		Subtree::spawn(&mut world)
			.stop(&mut world, InterruptRun::all(), Landed {
				action: false,
				guarded: true,
				task: false,
			})
			.await;
	}

	/// An interrupted async call resolves its awaiting caller as interrupted.
	#[beet_core::test]
	async fn an_interrupted_caller_reads_interrupted() {
		let mut world = AsyncPlugin::world();
		let gate = Gate::default();
		let callee = world.spawn(gate.action(default())).id();
		let parent = world.spawn_empty().add_child(callee).id();
		world
			.run_async_local_then(move |world| async move {
				world
					.run_async_local(move |world| async move {
						gate.await_parked(1).await;
						world.entity(parent).queue(InterruptRun::new()).await?
					})
					.await;
				world.entity(callee).call::<(), Outcome>(()).await
			})
			.await
			.unwrap_err()
			.xmap(|err| ControlFlowError::is_interrupted(&err))
			.xpect_true();
	}

	#[beet_core::test]
	async fn no_interrupt_is_skipped() {
		let mut world = AsyncPlugin::world();
		let store = Store::<Option<bool>>::default();
		let (parent, child) = spawn_running_child(&mut world, store.clone());
		world.entity_mut(child).insert(NoInterrupt);

		world.commands().entity(parent).queue(InterruptRun::new());
		world.flush();

		world.get::<Running<Outcome>>(child).xpect_some();
		store.get().xpect_none();
	}
}
