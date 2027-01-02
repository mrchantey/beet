//! [`RunClock`] and [`RunWake`]: the clock the runs beneath an entity keep,
//! and when on it a parked run ends.
//!
//! Every run has a clock, the nearest [`RunClock`] at or above it, else the
//! global entity's, which [`ActionPlugin`] inserts and which follows the
//! world's [`Time`]. A run waits by parking on [`Running`] with a
//! [`RunWake`], never by sleeping, since a sleep takes real time and no clock
//! time. Each update a clock advances to its next wake, or as far as it may
//! go if that is sooner, and ends the runs due then. It then holds, its time
//! standing still, until the work those ends set off has settled, so a run
//! following another starts at the instant the first ended rather than at
//! the update that noticed.
//!
//! ```mermaid
//! flowchart TD
//!     limit{"how far may the clock go"} -->|"live, the time elapsed above it"| step
//!     limit -->|"a bake, no limit"| step
//!     step["advance to the next wake, or the limit if sooner"] --> due["end the runs due then"]
//!     due --> settle{"has the work they set off settled"}
//!     settle -->|"no"| hold["hold, update again"]
//!     hold --> settle
//!     settle -->|"yes"| limit
//! ```
//!
//! A run keeps time by its clock alone: it reads it ([`ClockQuery::now`],
//! [`ClockQuery::delta`]), waits on it ([`RunWake`], never a poll) and
//! measures from the instant it started on it ([`ClockQuery::since_started`]).
//! Among runs, [`Time`] is read in one place, the global clock's feed, so a
//! paused, sped or baked clock carries every run beneath it. A system that is
//! no run, ie physics, keeps [`Time`].
//!
//! A live clock ([`ClockLimit::Elapsed`]) holds a few updates at most
//! ([`RunClock::LIVE_HOLD`]) then lets time flow on, as it does for a person
//! watching, catching up on the next update. A bake's clock
//! ([`ClockLimit::Unbounded`]) jumps from wake to wake without waiting on
//! real time, holding while anything beneath it works, from its first run's
//! start and for as long as that takes, and names a run that never ends
//! ([`RunClock::endless`]).
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemState;

/// The clock the runs beneath an entity keep: its time `now`, how far it
/// moved this update (`delta`) and its `speed`.
///
/// A run takes the nearest at or above it, else the global entity's, so
/// everything has a clock. A picture wanting its own pause or speed spreads
/// one on its outermost action, `<Sequence {RunClock{speed: 0.}}>`.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// let mut world = (MinimalPlugins, ActionPlugin).into_world();
/// let paused = world.spawn(RunClock::paused()).id();
/// world.update_local();
/// world.get::<RunClock>(paused).unwrap().now().xpect_eq(Duration::ZERO);
/// ```
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RunClock {
	/// How fast it runs against the clock above it, one by default and zero
	/// for a pause.
	pub speed: f32,
	/// How far it may go each update.
	#[reflect(ignore)]
	limit: ClockLimit,
	/// Its time.
	#[reflect(ignore)]
	now: Duration,
	/// How far it moved this update.
	#[reflect(ignore)]
	delta: Duration,
	/// The time given it and not yet taken, held while it waits on a settle.
	#[reflect(ignore)]
	behind: Duration,
	/// The runs it last ended, while what they set off settles.
	#[reflect(ignore)]
	hold: Option<ClockHold>,
	/// How many runs it has ended at its current instant.
	#[reflect(ignore)]
	instant_wakes: u32,
	/// How many updates in a row it has found nothing to do: no run to wake
	/// and no work to wait on.
	#[reflect(ignore)]
	idle_updates: u32,
	/// The innermost loop of a bake's run that never ends, once it is found.
	#[reflect(ignore)]
	endless: Option<Entity>,
}

/// How far a [`RunClock`] may go each update.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ClockLimit {
	/// As far as the clock above it moved, times its speed: a live clock.
	#[default]
	Elapsed,
	/// To its next wake, whatever real time has passed: a bake's clock.
	Unbounded,
}

/// The runs a [`RunClock`] last ended, while what they set off settles.
#[derive(Debug, Clone)]
struct ClockHold {
	/// The outermost action of each, whose subtree is asked.
	trees: Vec<Entity>,
	/// How many updates it has held.
	updates: u32,
}

/// When on its clock a [`Running`] entity ends, and how.
///
/// [`EndInDuration`] and a tween insert one as they start, its clock the
/// nearest [`RunClock`]. The clock ends it at exactly `at`, removing it and
/// calling its `end`, and any [`EndRun`], [`FailRun`] or interruption that
/// ends the run first removes it with the [`Running`].
#[derive(Debug, Clone, Copy, Component)]
#[component(storage = "SparseSet", clone_behavior = Ignore)]
pub struct RunWake {
	/// When on the clock the run ends.
	at: Duration,
	/// Ends the run, ie an [`EndRun`] with its value.
	end: fn(EntityWorldMut) -> Result,
}

/// The instant on its clock an entity's run last started, stamped as its
/// [`Running`] is inserted, a new call's included, and read as
/// [`ClockQuery::since_started`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[component(storage = "SparseSet", clone_behavior = Ignore)]
pub struct RunStarted(Duration);

impl RunStarted {
	/// When on its clock the run started.
	pub fn at(&self) -> Duration { self.0 }

	/// Stamps the run of `entity` as starting now on its clock, no longer idle,
	/// where it has one: a world with no global entity, or no [`ActionPlugin`], has none.
	pub(crate) fn stamp(mut entity: EntityWorldMut) {
		let Ok(Ok(clock)) = entity
			.try_with_state::<ClockQuery, _>(|id, clocks| clocks.clock(id))
		else {
			return;
		};
		let now = entity.world_scope(|world| {
			world.get_mut::<RunClock>(clock).map(|mut clock| {
				// a clock with a run just started has something to do
				clock.idle_updates = 0;
				clock.now
			})
		});
		if let Some(now) = now {
			entity.insert(Self(now));
		}
	}
}

impl Default for RunClock {
	fn default() -> Self {
		Self {
			speed: 1.,
			limit: default(),
			now: default(),
			delta: default(),
			behind: default(),
			hold: None,
			instant_wakes: 0,
			idle_updates: 0,
			endless: None,
		}
	}
}

impl RunClock {
	/// The most updates a live clock holds for the work its ended runs set
	/// off, after which time flows on. Measured, a woken [`Sequence`]
	/// calling its next wait has settled by the first update after the wake
	/// on one thread, and by the second with `bevy_multithreaded`.
	pub const LIVE_HOLD: u32 = 2;
	/// The longest a bake's clock runs.
	pub const LONGEST: Duration = Duration::from_secs(600);
	/// The most runs a bake's clock ends at one instant.
	pub const INSTANT_WAKES: u32 = 10_000;

	/// A clock at rest, which a [`speed`](Self::speed) above zero starts.
	pub fn paused() -> Self {
		Self {
			speed: 0.,
			..default()
		}
	}

	/// A bake's clock, jumping from wake to wake ([`ClockLimit::Unbounded`]).
	pub fn bake() -> Self {
		Self {
			limit: ClockLimit::Unbounded,
			..default()
		}
	}

	/// Its time.
	pub fn now(&self) -> Duration { self.now }

	/// How far it moved this update.
	pub fn delta(&self) -> Duration { self.delta }

	/// How far it may go each update.
	pub fn limit(&self) -> ClockLimit { self.limit }

	/// How many updates in a row it has found nothing to do: no run to wake
	/// and no work to wait on.
	pub fn idle_updates(&self) -> u32 { self.idle_updates }

	/// Whether it found nothing to do this update.
	pub fn is_idle(&self) -> bool { self.idle_updates > 0 }

	/// The innermost loop of a bake's run that never ends: past
	/// [`Self::LONGEST`], or ending [`Self::INSTANT_WAKES`] runs at one
	/// instant, the loop nearest the run it last ended, else that run.
	pub fn endless(&self) -> Option<Entity> { self.endless }

	/// Advance by `feed`, the time the clock above moved, given whether
	/// anything is still working, in the runs a live clock last ended or
	/// anywhere beneath a bake's, and every run waiting on it, answering the
	/// runs due now.
	fn step(
		&mut self,
		feed: Duration,
		working: bool,
		wakes: &[(Entity, Duration)],
	) -> Vec<Entity> {
		let before = self.now;
		self.delta = Duration::ZERO;
		let idle_updates = core::mem::take(&mut self.idle_updates);
		if self.limit == ClockLimit::Elapsed {
			self.behind += feed.mul_f32(self.speed.max(0.));
		}

		// 1. hold while what the last ends set off works, a bake for any work
		// beneath it and for as long as it takes, its baker bounding it, since
		// a run still starting has yet to say when it wakes
		if working {
			let updates = self.hold.as_mut().map(|hold| {
				hold.updates += 1;
				hold.updates
			});
			if self.limit == ClockLimit::Unbounded
				|| updates.is_some_and(|updates| updates <= Self::LIVE_HOLD)
			{
				return Vec::new();
			}
		}
		self.hold = None;

		// 2. the next wake, if the clock may reach it
		let next = wakes.iter().map(|(_, at)| *at).min();
		let limit = match self.limit {
			ClockLimit::Elapsed => self.now + self.behind,
			ClockLimit::Unbounded => next.unwrap_or(self.now),
		};
		let woken = match next.filter(|next| *next <= limit) {
			Some(next) => {
				// a wake already past ends now, never moving the clock back
				let to = next.max(self.now);
				self.behind = self.behind.saturating_sub(to - self.now);
				self.instant_wakes = match to == self.now {
					true => self.instant_wakes,
					false => 0,
				};
				self.now = to;
				wakes
					.iter()
					.filter(|(_, at)| *at <= to)
					.map(|(entity, _)| *entity)
					.collect::<Vec<_>>()
			}
			None => {
				self.now = limit;
				self.behind = Duration::ZERO;
				if wakes.is_empty() {
					self.idle_updates = idle_updates + 1;
				}
				Vec::new()
			}
		};
		self.instant_wakes += woken.len() as u32;
		self.delta = self.now - before;
		woken
	}

	/// Holds for the runs just ended, beneath `trees`, a bake's clock
	/// naming `endless` where it has gone on too long.
	fn hold_for(&mut self, trees: Vec<Entity>, endless: Option<Entity>) {
		if self.limit == ClockLimit::Unbounded
			&& self.endless.is_none()
			&& (self.now > Self::LONGEST
				|| self.instant_wakes > Self::INSTANT_WAKES)
		{
			self.endless = endless;
		}
		self.hold = Some(ClockHold { trees, updates: 0 });
	}

	/// Advances every clock, outermost first, each by the clock above it and
	/// the global entity's by the world's [`Time`], and ends the runs due on
	/// it, requesting the next frame while a run waits or a clock holds.
	///
	/// Runs every frame, so its queries are kept between them.
	pub(crate) fn advance(
		world: &mut World,
		queries: &mut SystemState<ClockQuery>,
		waiting: &mut QueryState<(), With<RunWake>>,
		clocks: &mut QueryState<&RunClock>,
	) -> Result {
		// the global entity respawns empty if despawned, so its clock is
		// checked here rather than inserted once
		if !world.global().contains::<RunClock>() {
			world.global_mut().insert(RunClock::default());
		}
		let feed = world
			.get_resource::<Time>()
			.map(|time| time.delta())
			.unwrap_or_default();
		let query = queries.get_mut(world)?;
		let (ordered, wakes) = (query.outermost_first(), query.wakes());
		let mut deltas = HashMap::<Entity, Duration>::default();
		let mut woken = Vec::new();
		for (clock, above) in ordered {
			let feed = above
				.and_then(|above| deltas.get(&above).copied())
				.unwrap_or(feed);
			let trees = world
				.get::<RunClock>(clock)
				.map(|run_clock| match (run_clock.limit, &run_clock.hold) {
					(ClockLimit::Unbounded, _) => vec![clock],
					(ClockLimit::Elapsed, Some(hold)) => hold.trees.clone(),
					(ClockLimit::Elapsed, None) => Vec::new(),
				})
				.unwrap_or_default();
			let query = queries.get_mut(world)?;
			let working =
				trees.iter().any(|tree| !query.working(*tree).is_empty());
			let wakes = wakes
				.iter()
				.filter(|(_, on, _)| *on == clock)
				.map(|(entity, _, at)| (*entity, *at))
				.collect::<Vec<_>>();
			let Some(mut run_clock) = world.get_mut::<RunClock>(clock) else {
				continue;
			};
			let due = run_clock.step(feed, working, &wakes);
			deltas.insert(clock, run_clock.delta);
			if due.is_empty() {
				continue;
			}
			let query = queries.get_mut(world)?;
			let trees = due
				.iter()
				.map(|entity| query.tree(*entity, clock))
				.collect::<Vec<_>>();
			let endless =
				due.first().map(|entity| query.innermost_loop(*entity));
			if let Some(mut run_clock) = world.get_mut::<RunClock>(clock) {
				run_clock.hold_for(trees, endless);
			}
			woken.extend(due);
		}
		// end what is due once every clock has moved, so an end reads its
		// clock's new time
		for entity in woken {
			let Ok(mut entity) = world.get_entity_mut(entity) else {
				continue;
			};
			let Some(wake) = entity.take::<RunWake>() else {
				continue;
			};
			if let Err(err) = (wake.end)(entity) {
				world.handle_command_error::<RunWake>(err);
			}
		}
		if waiting.iter(world).next().is_some()
			|| clocks.iter(world).any(|clock| clock.hold.is_some())
		{
			world.write_message(RequestFrame);
		}
		Ok(())
	}
}

impl RunWake {
	/// Ends at `at` on its clock, by `end`.
	pub fn new(at: Duration, end: fn(EntityWorldMut) -> Result) -> Self {
		Self { at, end }
	}

	/// Ends at `at` on its clock with an [`EndRun`] of `T::default()`, ie
	/// [`Outcome::PASS`].
	pub fn pass<T>(at: Duration) -> Self
	where
		T: 'static + Send + Sync + Default,
	{
		Self::new(at, |entity| EndRun(T::default()).apply(entity))
	}

	/// When on its clock the run ends.
	pub fn at(&self) -> Duration { self.at }
}

/// Finds each run's clock, and what a clock asks of the runs it ended.
#[derive(SystemParam)]
pub struct ClockQuery<'w, 's> {
	/// Each entity's clock, by ancestry.
	clocks: AncestorQuery<'w, 's, &'static RunClock>,
	/// Every clock.
	all: Query<'w, 's, Entity, With<RunClock>>,
	/// Every run waiting on a clock.
	wakes: Query<'w, 's, (Entity, &'static RunWake)>,
	/// The parent of each entity, walked to a run's outermost action.
	parents: Query<'w, 's, &'static ChildOf>,
	/// The children of each, walked beneath it.
	children: Query<'w, 's, &'static Children>,
	/// Which entities are actions.
	actions: Query<'w, 's, (), With<ActionMeta>>,
	/// The calls in flight on each.
	calls: Query<'w, 's, &'static ActionCalls>,
	/// The loops an endless bake is named by.
	loops: Query<'w, 's, (), With<RunLoop>>,
	/// When each run last started.
	started: Query<'w, 's, &'static RunStarted>,
}

impl ClockQuery<'_, '_> {
	/// The clock `entity`'s runs keep: the nearest [`RunClock`] at or above
	/// it, else the global entity's.
	///
	/// # Errors
	/// Errors where neither it, its ancestors nor the global entity carry
	/// one, ie a world with no [`ActionPlugin`].
	pub fn clock(&self, entity: Entity) -> Result<Entity> {
		self.clocks.get_entity(entity)
	}

	/// The time on `entity`'s clock.
	///
	/// # Errors
	/// Errors as [`Self::clock`] does.
	pub fn now(&self, entity: Entity) -> Result<Duration> {
		self.clocks.get(entity).map(RunClock::now)
	}

	/// How far `entity`'s clock moved this update.
	///
	/// # Errors
	/// Errors as [`Self::clock`] does.
	pub fn delta(&self, entity: Entity) -> Result<Duration> {
		self.clocks.get(entity).map(RunClock::delta)
	}

	/// How long on its clock since `entity`'s run last started.
	///
	/// # Errors
	/// Errors where it has never run, or as [`Self::clock`] does.
	pub fn since_started(&self, entity: Entity) -> Result<Duration> {
		let started = self.started.get(entity)?.at();
		self.now(entity)?.saturating_sub(started).xok()
	}

	/// Each clock and the clock above it, `None` for the global entity's,
	/// every clock after the one above it.
	fn outermost_first(&self) -> Vec<(Entity, Option<Entity>)> {
		let mut clocks = self
			.all
			.iter()
			.map(|clock| {
				let above = self
					.clocks
					.lineage(clock)
					.into_iter()
					.skip(1)
					.filter(|above| self.all.contains(*above))
					.collect::<Vec<_>>();
				(clock, above.first().copied(), above.len())
			})
			.collect::<Vec<_>>();
		clocks.sort_by_key(|(_, _, depth)| *depth);
		clocks
			.into_iter()
			.map(|(clock, above, _)| (clock, above))
			.collect()
	}

	/// Every waiting run, its clock and when it ends.
	fn wakes(&self) -> Vec<(Entity, Entity, Duration)> {
		self.wakes
			.iter()
			.filter_map(|(entity, wake)| {
				self.clock(entity)
					.ok()
					.map(|clock| (entity, clock, wake.at))
			})
			.collect()
	}

	/// The outermost action of the run `entity` belongs to, within `clock`:
	/// its ancestors walked while each is an action, stopping at the clock.
	pub fn tree(&self, entity: Entity, clock: Entity) -> Entity {
		let mut tree = entity;
		while tree != clock
			&& let Ok(parent) = self.parents.get(tree)
			&& self.actions.contains(parent.parent())
		{
			tree = parent.parent();
		}
		tree
	}

	/// Each entity at or beneath `tree` with a call still working
	/// ([`ActionCalls::is_settled`]).
	pub fn working(&self, tree: Entity) -> Vec<Entity> {
		self.children
			.iter_descendants_inclusive(tree)
			.filter(|entity| {
				self.calls
					.get(*entity)
					.is_ok_and(|calls| !calls.is_settled())
			})
			.collect()
	}

	/// The nearest [`RunLoop`] at or above `entity`, else `entity`.
	fn innermost_loop(&self, entity: Entity) -> Entity {
		self.parents
			.iter_ancestors_inclusive(entity)
			.find(|ancestor| self.loops.contains(*ancestor))
			.unwrap_or(entity)
	}
}

/// Marks an action calling its child again and again, ie [`Repeat`], so a
/// bake that never ends names the loop that kept it going.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RunLoop;

/// The systems advancing every [`RunClock`] and ending the runs due on it,
/// in [`Update`]. What reads a clock's new time, ie a timeline's player, runs
/// after it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct RunClockSet;

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	#[cfg(not(target_arch = "wasm32"))]
	use bevy::tasks::IoTaskPool;

	fn millis(millis: u64) -> Duration { Duration::from_millis(millis) }

	/// A clock stepped by `feed`, with nothing held, answering what it woke.
	fn step(
		clock: &mut RunClock,
		feed: u64,
		wakes: &[(Entity, Duration)],
	) -> Vec<Entity> {
		clock.step(millis(feed), false, wakes)
	}

	#[beet_core::test]
	fn stops_exactly_on_a_wake() {
		let entity = Entity::PLACEHOLDER;
		let mut clock = RunClock::default();
		step(&mut clock, 16, &[(entity, millis(10))]).xpect_eq(vec![entity]);
		clock.now().xpect_eq(millis(10));
		// the rest of the frame is taken once the wake is gone
		step(&mut clock, 0, &[]);
		clock.now().xpect_eq(millis(16));
	}

	#[beet_core::test]
	fn holds_while_its_runs_work() {
		let entity = Entity::PLACEHOLDER;
		let mut clock = RunClock::default();
		step(&mut clock, 16, &[(entity, millis(10))]);
		clock.hold_for(vec![entity], None);
		clock.step(millis(16), true, &[]);
		clock.now().xpect_eq(millis(10));
		clock.delta().xpect_eq(Duration::ZERO);
		// settled, it catches up
		clock.step(millis(16), false, &[]);
		clock.now().xpect_eq(millis(48));
	}

	#[beet_core::test]
	fn a_live_hold_is_bounded() {
		let entity = Entity::PLACEHOLDER;
		let mut clock = RunClock::default();
		step(&mut clock, 0, &[(entity, Duration::ZERO)]);
		clock.hold_for(vec![entity], None);
		for _ in 0..RunClock::LIVE_HOLD {
			clock.step(millis(10), true, &[]);
			clock.now().xpect_eq(Duration::ZERO);
		}
		clock.step(millis(10), true, &[]);
		clock.now().xpect_eq(millis(30));
	}

	#[beet_core::test]
	fn a_bake_jumps_between_wakes() {
		let entity = Entity::PLACEHOLDER;
		let mut clock = RunClock::bake();
		step(&mut clock, 0, &[(entity, Duration::from_secs(90))]);
		clock.now().xpect_eq(Duration::from_secs(90));
		step(&mut clock, 0, &[]);
		clock.is_idle().xpect_true();
		clock.now().xpect_eq(Duration::from_secs(90));
	}

	/// A bake waits for a run still starting before its first wake, which a
	/// live clock flows past.
	#[beet_core::test]
	fn a_bake_holds_before_its_first_wake() {
		let entity = Entity::PLACEHOLDER;
		let mut clock = RunClock::bake();
		clock
			.step(Duration::ZERO, true, &[(entity, millis(10))])
			.xpect_empty();
		clock.now().xpect_eq(Duration::ZERO);
		step(&mut clock, 0, &[(entity, millis(10))]).xpect_eq(vec![entity]);
		let mut live = RunClock::default();
		live.step(millis(10), true, &[(entity, millis(10))])
			.xpect_eq(vec![entity]);
	}

	/// A run starting ends its clock's idle count, so a bake never takes it
	/// for one that has long had nothing to wake it.
	#[beet_core::test]
	fn a_start_is_not_idle() {
		let mut world = (MinimalPlugins, ActionPlugin).into_world();
		let clock = world.spawn(RunClock::bake()).id();
		for _ in 0..3 {
			world.update_local();
		}
		world.get::<RunClock>(clock).unwrap().is_idle().xpect_true();
		world
			.entity_mut(clock)
			.with_child(Running::<Outcome>::new(OutHandler::default()));
		world
			.get::<RunClock>(clock)
			.unwrap()
			.is_idle()
			.xpect_false();
	}

	#[beet_core::test]
	fn a_pause_holds_still() {
		let mut clock = RunClock::paused();
		step(&mut clock, 16, &[(Entity::PLACEHOLDER, millis(10))])
			.xpect_empty();
		clock.now().xpect_eq(Duration::ZERO);
	}

	#[beet_core::test]
	fn a_bake_too_long_is_endless() {
		let entity = Entity::PLACEHOLDER;
		let mut clock = RunClock::bake();
		step(&mut clock, 0, &[(entity, RunClock::LONGEST + millis(1))]);
		clock.hold_for(vec![entity], Some(entity));
		clock.endless().xpect_eq(Some(entity));
	}

	/// A sequence of waits on a bake's clock, answering the clock's time once
	/// it ends and the most updates it held for one of its wakes to settle.
	///
	/// Its work runs on this thread, where an update is a turn for all of it:
	/// a worker thread's turn is the machine's to give, so a busy one would
	/// count updates that nothing had a chance to settle in.
	async fn run_waits(waits: [u64; 2]) -> (Duration, u32) {
		let mut app = App::new();
		// wasm has no other thread
		#[cfg(not(target_arch = "wasm32"))]
		app.insert_resource(AsyncSpawner::new(
			|fut| IoTaskPool::get().spawn_local(fut).detach(),
			|fut| IoTaskPool::get().spawn_local(fut).detach(),
		));
		app.add_plugins((MinimalPlugins, ActionPlugin));
		let mut world = core::mem::take(app.world_mut());
		let sequence = world
			.spawn((Sequence::new(), RunClock::bake(), children![
				EndInDuration::pass(millis(waits[0])),
				EndInDuration::pass(millis(waits[1])),
			]))
			.id();
		let done = Store::<bool>::default();
		let ended = done.clone();
		world.commands().entity(sequence).call(
			(),
			OutHandler::<Outcome>::new(move |_, result| {
				result?;
				ended.set(true);
				Ok(())
			}),
		);
		let mut most = 0;
		for _ in 0..100 {
			world.update_local();
			AsyncRunner::tick(&world).await;
			let clock = world.get::<RunClock>(sequence).unwrap();
			if let Some(hold) = &clock.hold {
				most = most.max(hold.updates);
			}
			if done.get() {
				break;
			}
		}
		done.get().xpect_true();
		(world.get::<RunClock>(sequence).unwrap().now(), most)
	}

	/// The next wait starts at the instant the first ended, and the woken
	/// sequence settles within [`RunClock::LIVE_HOLD`], which this measures.
	#[beet_core::test]
	async fn a_woken_sequence_settles_within_the_live_hold() {
		let (now, most) = run_waits([100, 250]).await;
		now.xpect_eq(millis(350));
		(most <= RunClock::LIVE_HOLD).xpect_true();
	}

	/// A run measures from its start on its own clock, a nested one of speed
	/// two moving twice as far as the global entity's.
	#[beet_core::test]
	fn measures_from_its_start_on_its_clock() {
		let mut world = (MinimalPlugins, ActionPlugin).into_world();
		world.insert_resource(bevy::time::TimeUpdateStrategy::ManualDuration(
			millis(100),
		));
		let run = world
			.spawn((
				RunClock {
					speed: 2.,
					..default()
				},
				children![Running::<Outcome>::new(OutHandler::default())],
			))
			.get::<Children>()
			.unwrap()[0];
		for _ in 0..3 {
			world.update_local();
		}
		let since_started = world
			.with_state::<ClockQuery, _>(|clocks| clocks.since_started(run))
			.unwrap();
		let global = world.global().get::<RunClock>().unwrap().now();
		(global > Duration::ZERO).xpect_true();
		since_started.xpect_eq(global * 2);
	}
}
