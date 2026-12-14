//! [`TimelineBaker`], a document's actions run on a clock that never waits,
//! answering its timeline.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_scene::prelude::*;
use core::time::Duration;

/// Bakes a document: runs its actions against a clock that never waits on
/// real time, answering its [`Timeline`] without taking the time it
/// describes.
///
/// The document is one loaded held [`Inert`] at a site, so nothing of it
/// runs unasked. The baker gives the site a bake's [`RunClock`], jumping
/// from wake to wake, and a recording [`TimelinePlayer`], then calls every
/// [`RunOnReady`] entity of the document itself, all at once, through
/// [`RunOnReady::call`], so an error is answered rather than logged. The
/// timeline ends when the last of them does, and each live entity it changed
/// is mapped back to its place in the document ([`SceneTarget::place_within`]).
/// The world is left as the run left it, and a frame of any instant is the
/// timeline sampled and applied.
///
/// Work that settles, ie reading a package file or running a script, is
/// allowed and takes no timeline time. A bake refuses, naming what it names:
///
/// | a bake refuses | found by | names |
/// | --- | --- | --- |
/// | a wait on a person, an event or anything with no wake | everything settled, the run unfinished, no wake left | each entity still running |
/// | a network answer, or any work past its work limit, ten seconds | never settling | each call still working |
/// | an endless timeline | the clock passing [`RunClock::LONGEST`], or [`RunClock::INSTANT_WAKES`] wakes at one instant | the innermost loop |
/// | an entity with no key, spawned by the run | mapping it back to a place | the action that changed it |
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
	/// Errors where `site` is gone, a run fails, or as the table above says.
	pub async fn bake(
		&self,
		world: &AsyncWorld,
		site: Entity,
	) -> Result<Timeline> {
		// 1. the bake's clock and player at the site, and its load verbs
		let runs = world
			.with(move |world: &mut World| -> Result<Vec<Entity>> {
				let Ok(mut entity) = world.get_entity_mut(site) else {
					bevybail!("the bake's site {site} is gone");
				};
				entity.insert((RunClock::bake(), TimelinePlayer::recording()));
				world
					.with_state::<(Query<&Children>, Query<(), With<RunOnReady>>), _>(
						|(children, verbs)| {
							children
								.iter_descendants_inclusive(site)
								.filter(|entity| verbs.contains(*entity))
								.collect::<Vec<_>>()
						},
					)
					.xok()
			})
			.await?;

		// 2. every load verb at once, watched for a run that cannot end
		let calls = async {
			async_ext::try_join_all(runs.iter().map(|run| {
				let entity = world.entity(*run);
				async move { RunOnReady::call(&entity).await }
			}))
			.await
			.map(|_| ())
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

		// 3. the recording keyed by the document, the bake's clock removed
		world
			.with(move |world: &mut World| -> Result<Timeline> {
				let recording =
					world.get_entity_mut(site).ok().and_then(|mut entity| {
						let now = entity.get::<RunClock>().map(RunClock::now);
						let recording = entity
							.get_mut::<TimelinePlayer>()
							.and_then(|mut player| player.take_recording());
						entity.remove::<(RunClock, TimelinePlayer)>();
						recording.map(|mut recording| {
							recording.extend_to(now.unwrap_or_default());
							recording
						})
					});
				ran?;
				let Some(recording) = recording else {
					bevybail!("the bake's site {site} lost its player");
				};
				Self::keyed(world, site, &recording)
			})
			.await
	}

	/// Bakes the document loaded at `site` and holds its timeline there as
	/// its [`BakedTimeline`], which a frame of the site draws.
	///
	/// # Errors
	/// Errors as [`Self::bake`] does.
	pub async fn bake_at(&self, world: &AsyncWorld, site: Entity) -> Result {
		let timeline = self.bake(world, site).await?;
		world
			.with(move |world: &mut World| -> Result {
				world.get_entity_mut(site)?.insert(BakedTimeline(timeline));
				Ok(())
			})
			.await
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
	fn name(world: &World, entity: Entity) -> String {
		let action = match (
			world.get::<Tween>(entity),
			world.get::<Spin>(entity),
			world.get::<ActionMeta>(entity),
		) {
			(Some(_), ..) => "`Tween` ".to_string(),
			(_, Some(_), _) => "`Spin` ".to_string(),
			(.., Some(meta)) => format!("`{}` ", meta.name().short()),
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

	/// The recording keyed by the document at `site`.
	///
	/// # Errors
	/// Errors naming the action that changed each entity no scene keys.
	fn keyed(
		world: &World,
		site: Entity,
		recording: &TimelineRecording,
	) -> Result<Timeline> {
		let registry = world.resource::<AppTypeRegistry>().read();
		let def_ids = world.resource::<DefIds>();
		let mut failures = Vec::new();
		let mut keyed = HashMap::<LiveAddress, SceneAddress>::default();
		let timeline = recording.timeline();
		let addresses =
			timeline
				.base()
				.map(|(address, _)| address)
				.chain(timeline.edits().iter().flat_map(|(_, edits)| {
					edits.iter().map(TimelineEdit::address)
				}))
				.collect::<HashSet<_>>();
		for address in addresses {
			match SceneTarget::place_within(world, site, address.entity)
				.and_then(|place| {
					address.field.at_place(&place, &registry, def_ids)
				}) {
				Ok(scene_address) => {
					keyed.insert(address.clone(), scene_address);
				}
				Err(err) => failures.push(format!(
					"{} changed `{}` of {}, which has no place in the document, \
					 ie it was spawned by the run: {err}",
					recording
						.action(address)
						.map(|action| Self::name(world, action))
						.unwrap_or_else(|| "a tween".into()),
					address.field,
					address.entity,
				)),
			}
		}
		if !failures.is_empty() {
			bevybail!(
				"the bake cannot key its timeline:\n{}",
				failures.join("\n")
			);
		}
		let mut baked = Timeline::default();
		for (address, base) in timeline.base() {
			baked.insert_base(keyed[address].clone(), base.cloned());
		}
		for (start, edits) in timeline.edits() {
			for edit in edits {
				let edit = match edit {
					TimelineEdit::Change {
						address,
						from,
						to,
						duration,
						ease,
					} => TimelineEdit::Change {
						address: keyed[address].clone(),
						from: from.clone(),
						to: to.clone(),
						duration: *duration,
						ease: *ease,
					},
					TimelineEdit::Play { address, duration } => {
						TimelineEdit::Play {
							address: keyed[address].clone(),
							duration: *duration,
						}
					}
				};
				baked.push(*start, edit)?;
			}
		}
		baked.extend_to(timeline.duration());
		baked.xok()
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
