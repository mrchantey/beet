//! [`TimelineBaker`], a document's actions run on a clock that never waits,
//! answering its timeline.
use crate::prelude::*;
use beet_action::prelude::*;
use core::time::Duration;

/// Bakes a document: runs its actions against a clock that never waits on
/// real time, answering its [`Timeline`] without taking the time it
/// describes.
///
/// The document is one loaded held [`Inert`] at a site, so nothing of it
/// runs unasked. The baker gives the site a bake's [`RunClock`], jumping
/// from wake to wake, and a recording [`TimelinePlayer`], then calls every
/// [`RunOnReady`] entity of the document itself, all at once, through
/// [`RunOnReady::start`], so an error is answered rather than logged. The
/// timeline ends when the last of them does. Every call beneath the site is
/// recorded as it begins and ends ([`CallTrace`]), and each live entity a
/// change or a call meets is keyed by its place in the document as it is
/// recorded ([`SceneTarget::place_within`]). An [`InsertInstance`] is recorded
/// as an insert of its instance, whose own [`RunOnReady`] entities the bake
/// calls as it is inserted, the timeline ending once they end too, and a
/// [`RemoveEntity`] as one remove of its entity. The bake answers the
/// timeline beside the scene of the document and of every instance within it
/// or inserted by the run, which it is sampled over
/// ([`BakedTimeline`]). The world is left as the run left it, and a frame of
/// any instant is the timeline sampled and applied.
///
/// Work that settles, ie reading a package file or running a script, is
/// allowed and takes no timeline time. A bake refuses, naming what it names:
///
/// | a bake refuses | found by | names |
/// | --- | --- | --- |
/// | a wait on a person, an event or anything with no wake | everything settled, the run unfinished, no wake left | each entity still running |
/// | a network answer, or any work past its work limit, ten seconds | never settling | each call still working |
/// | an endless timeline | the clock passing [`RunClock::LONGEST`], or [`RunClock::INSTANT_WAKES`] wakes at one instant | the innermost loop |
/// | an entity the run spawned other than by [`InsertInstance`], then changed | keying it as an edit or a call is recorded | the action that changed or called it, and `<InsertInstance>` |
/// | a document entity gone at the run's end that no [`RemoveEntity`] removed | the run's end, against its document's keys ([`TimelineSampler::gone`]) | its place |
#[derive(Debug, Clone, Get, SetWith)]
pub struct TimelineBaker {
	/// The most real time the document's work may take without settling,
	/// ten seconds by default.
	work_limit: Duration,
}

impl Default for TimelineBaker {
	fn default() -> Self {
		Self {
			work_limit: Duration::from_secs(10),
		}
	}
}

impl TimelineBaker {
	/// How many updates in a row the clock finds nothing to do, everything
	/// settled, before the runs still unfinished are taken to wait forever.
	pub const STABLE_IDLE: u32 = 8;

	/// Bakes the document loaded at `site`.
	///
	/// # Errors
	/// Errors where `site` is gone or its scene is not held, a run fails, or
	/// as the table above says.
	pub async fn bake(
		&self,
		world: &AsyncWorld,
		site: Entity,
	) -> Result<BakedTimeline> {
		// 1. the bake's clock, player and trace at the site, and its load
		// verbs
		let (runs, recorder) = world
			.with(move |world: &mut World| -> Result<(Vec<Entity>, Entity)> {
				let Ok(mut entity) = world.get_entity_mut(site) else {
					bevybail!("the bake's site {site} is gone");
				};
				entity.insert((
					RunClock::bake(),
					TimelinePlayer::recording(),
					CallTrace,
				));
				let recorder = world
					.spawn(
						Observer::new(TimelinePlayer::record_call)
							.with_entity(site),
					)
					.id();
				(Self::ready_runs(world, site), recorder).xok()
			})
			.await?;

		// 2. every load verb at once, then those of each instance the run
		// inserted, watched for a run that cannot end
		let calls = async {
			let started = world
				.with(move |world: &mut World| -> Result<Vec<ReadyRun>> {
					runs.into_iter()
						.map(|run| {
							RunOnReady::start(&mut world.get_entity_mut(run)?)
						})
						.collect()
				})
				.await?;
			async_ext::try_join_all(started.into_iter().map(ReadyRun::wait))
				.await?;
			Self::inserted_runs(world, site).await
		};
		let ran = beet_core::exports::futures_lite::future::or(
			calls,
			self.watch(world, site),
		)
		.await;
		// the runs the calls dropped, ie a race's losers, interrupted
		if ran.is_ok() {
			Self::drain(world, site).await;
		}

		// 3. the recording, the bake's clock, player and trace removed,
		// beside the scenes it is sampled over
		world
			.with(move |world: &mut World| -> Result<BakedTimeline> {
				if let Ok(recorder) = world.get_entity_mut(recorder) {
					recorder.despawn();
				}
				let recording =
					world.get_entity_mut(site).ok().and_then(|mut entity| {
						let now = entity.get::<RunClock>().map(RunClock::now);
						let recording = entity
							.get_mut::<TimelinePlayer>()
							.and_then(|mut player| player.take_recording());
						entity
							.remove::<(RunClock, TimelinePlayer, CallTrace)>();
						recording.map(|mut recording| {
							recording.extend_to(now.unwrap_or_default());
							recording
						})
					});
				ran?;
				let Some(recording) = recording else {
					bevybail!("the bake's site {site} lost its player");
				};
				if !recording.failures().is_empty() {
					bevybail!(
						"the bake cannot key its timeline:\n{}",
						recording.failures().join("\n")
					);
				}
				let mut bodies = TimelineSampler::bodies(world, site)?;
				for (document, spawned) in recording.spawned() {
					bodies.insert_instance(document.clone(), spawned.clone());
				}
				let baked =
					BakedTimeline::new(recording.timeline().clone(), bodies);
				#[cfg(feature = "audio")]
				let baked = baked.with_media(recording.media().clone());
				let end = baked.timeline().duration();
				let gone = baked.sampler(world)?.gone(world, site, end)?;
				if !gone.is_empty() {
					bevybail!(
						"the bake's run removed what no `<RemoveEntity/>` records, \
						 so its timeline cannot show it gone: {}",
						gone.iter()
							.map(|place| format!("`{place}`"))
							.collect::<Vec<_>>()
							.join(", ")
					);
				}
				baked.xok()
			})
			.await
	}

	/// Bakes the document loaded at `site` and holds its timeline there as
	/// its [`BakedTimeline`], which a frame of the site draws, the world
	/// showing the timeline's end as the run left it.
	///
	/// # Errors
	/// Errors as [`Self::bake`] does, or where the timeline cannot be
	/// sampled over its scenes.
	pub async fn bake_at(&self, world: &AsyncWorld, site: Entity) -> Result {
		let baked = self.bake(world, site).await?;
		world
			.with(move |world: &mut World| -> Result {
				let end = baked.timeline().duration();
				baked.sampler(world)?.mark_shown(world, site, end)?;
				world.get_entity_mut(site)?.insert(baked);
				Ok(())
			})
			.await
	}

	/// Every [`RunOnReady`] entity at or under `root`.
	pub(crate) fn ready_runs(world: &mut World, root: Entity) -> Vec<Entity> {
		world.with_state::<(Query<&Children>, Query<(), With<RunOnReady>>), _>(
			|(children, verbs)| {
				children
					.iter_descendants_inclusive(root)
					.filter(|entity| verbs.contains(*entity))
					.collect::<Vec<_>>()
			},
		)
	}

	/// Resolves once the [`RunOnReady`] calls of every instance the run at
	/// `site` inserted have ended, or their entities have gone, ie removed
	/// mid run, erroring with each error they ended with.
	async fn inserted_runs(world: &AsyncWorld, site: Entity) -> Result {
		loop {
			let (running, errors) = world
				.with(move |world: &mut World| {
					world
						.get::<TimelinePlayer>(site)
						.and_then(TimelinePlayer::recorded)
						.map(|recording| {
							let running = recording
								.ready_runs()
								.iter()
								.any(|run| world.get_entity(*run).is_ok());
							(running, recording.ready_errors().to_vec())
						})
						.unwrap_or_default()
				})
				.await;
			if !errors.is_empty() {
				bevybail!(
					"an inserted instance's run failed:\n{}",
					errors.join("\n")
				);
			}
			if !running {
				return Ok(());
			}
			time_ext::sleep_millis(1).await;
		}
	}

	/// Resolves once the run at `site` cannot end, with the refusal saying
	/// why, else never.
	async fn watch(&self, world: &AsyncWorld, site: Entity) -> Result {
		let mut working_since = None::<Instant>;
		loop {
			time_ext::sleep_millis(1).await;
			let refusal = world
				.with(move |world: &mut World| Self::check(world, site))
				.await;
			match refusal {
				Check::Refused(err) => return Err(err),
				Check::Working(entities) => {
					let since = *working_since.get_or_insert_with(Instant::now);
					if since.elapsed() > self.work_limit {
						bevybail!(
							"the bake waited {:?} on work that never settled, \
							 ie a network answer, which a bake cannot wait on: \
							 {}",
							self.work_limit,
							Self::names(world, entities).await
						);
					}
				}
				Check::Going => working_since = None,
			}
		}
	}

	/// Resolves once the runs at `site` its calls dropped are interrupted,
	/// each freezing what it changed, or once [`Self::STABLE_IDLE`] checks in
	/// a row find nothing working but a run unended, which no bake call
	/// awaits.
	async fn drain(world: &AsyncWorld, site: Entity) {
		let mut idle = 0;
		while idle < Self::STABLE_IDLE {
			time_ext::sleep_millis(1).await;
			let (working, running) = world
				.with(move |world: &mut World| {
					let (working, running) = Self::progress(world, site);
					(!working.is_empty(), !running.is_empty())
				})
				.await;
			match (working, running) {
				(false, false) => return,
				(true, _) => idle = 0,
				(false, true) => idle += 1,
			}
		}
	}

	/// The calls at `site` still working, and the entities still running.
	fn progress(world: &mut World, site: Entity) -> (Vec<Entity>, Vec<Entity>) {
		world.with_state::<(
			ClockQuery,
			Query<&Children>,
			Query<(), Or<(With<Running<Outcome>>, With<Running<()>>)>>,
		), _>(|(clocks, children, running)| {
			(
				clocks.working(site),
				children
					.iter_descendants_inclusive(site)
					.filter(|entity| running.contains(*entity))
					.collect::<Vec<_>>(),
			)
		})
	}

	/// What the run at `site` is doing now.
	fn check(world: &mut World, site: Entity) -> Check {
		let Some(clock) = world.get::<RunClock>(site) else {
			return Check::Refused(bevyhow!(
				"the bake's site {site} lost its clock"
			));
		};
		let (endless, idle_updates) = (clock.endless(), clock.idle_updates());
		if let Some(entity) = endless {
			return Check::Refused(bevyhow!(
				"the bake never ends, past {:?} or {} wakes at one instant, in \
				 the loop {}",
				RunClock::LONGEST,
				RunClock::INSTANT_WAKES,
				Self::name(world, entity)
			));
		}
		let (working, running) = Self::progress(world, site);
		if !working.is_empty() {
			return Check::Working(working);
		}
		if idle_updates >= Self::STABLE_IDLE && !running.is_empty() {
			return Check::Refused(bevyhow!(
				"the bake has nothing left to wake, and these wait on \
				 something it cannot supply, ie a person or an event: {}",
				running
					.iter()
					.map(|entity| Self::name(world, *entity))
					.collect::<Vec<_>>()
					.join(", ")
			));
		}
		Check::Going
	}

	/// `entities` named for a refusal.
	async fn names(world: &AsyncWorld, entities: Vec<Entity>) -> String {
		world
			.with(move |world: &mut World| {
				entities
					.iter()
					.map(|entity| Self::name(world, *entity))
					.collect::<Vec<_>>()
					.join(", ")
			})
			.await
	}

	/// `entity` named for a refusal: its action and its place where it has
	/// them. A tween is named as one, its handler that of every parked run,
	/// [`ContinueRun`].
	pub(crate) fn name(world: &World, entity: Entity) -> String {
		let action =
			match (world.get::<Tween>(entity), world.get::<ActionMeta>(entity))
			{
				(Some(_), _) => "`Tween` ".to_string(),
				(_, Some(meta)) => format!("`{}` ", meta.name().short()),
				_ => default(),
			};
		match SceneTarget::of(world, entity) {
			Ok(SceneTarget {
				document,
				entity: Some(key),
			}) => format!("{action}at `{document}#{key}`"),
			_ => format!("{action}{entity}"),
		}
	}
}

/// What a bake's run is doing.
enum Check {
	/// It cannot end, for this reason.
	Refused(BevyError),
	/// These entities' calls are working.
	Working(Vec<Entity>),
	/// It goes on.
	Going,
}
