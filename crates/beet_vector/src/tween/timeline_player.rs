//! [`TimelinePlayer`], the edits of a running document still in effect,
//! applied each update on their clock.
use crate::prelude::*;
use beet_action::prelude::*;
use core::time::Duration;

/// The changes a running document's tweens have made and that are still in
/// effect, beside the [`RunClock`] they keep, written into the world each
/// update at that clock's time. The first tween on a clock inserts it, so a
/// document animates in a runtime with no bake and no setup. It is never
/// authored.
///
/// Live it drops each change once it is over and written, so a loop never
/// grows it. A bake's player also records, at the site it sits on, every
/// change it is given, every call its [`CallTrace`] reports and every spawn
/// and removal ([`InsertInstance`], [`RemoveEntity`]) ([`TimelinePlayer::recording`]),
/// each live entity keyed by its place in the scene built there as it is
/// met: the timeline the bake answers.
#[derive(Default, Component)]
pub struct TimelinePlayer {
	/// Every change still in effect, by live address.
	tracks: TrackMap<LiveAddress>,
	/// The clock time last applied, `None` before the first.
	applied: Option<Duration>,
	/// What it was given, keyed by the scene at its site, where it records.
	recording: Option<TimelineRecording>,
}

/// What a recording [`TimelinePlayer`] was given, keyed by the scene built
/// at its site.
#[derive(Default)]
pub struct TimelineRecording {
	/// Every edit and call, from when it began.
	timeline: Timeline,
	/// Each call still running, by its number: when it began and its
	/// action's place.
	calls: HashMap<usize, (Duration, SceneAddress)>,
	/// Each edit or call met at an entity with no place in the scene.
	failures: Vec<String>,
	/// The scenes of each instance a run spawned, by the document it shows.
	spawned: Vec<(DocPath, TimelineBodies)>,
	/// Each [`RunOnReady`] entity of an instance a run spawned whose call
	/// still runs.
	ready_runs: Vec<Entity>,
	/// Each error such a call ended with, naming its entity.
	ready_errors: Vec<String>,
	/// The clips and cues its calls played and captioned.
	#[cfg(feature = "audio")]
	media: TimelineMedia,
}

impl TimelinePlayer {
	/// A player recording every change and call it is given, a bake's.
	pub fn recording() -> Self {
		Self {
			recording: Some(default()),
			..default()
		}
	}

	/// What it has recorded, where it records.
	pub fn recorded(&self) -> Option<&TimelineRecording> {
		self.recording.as_ref()
	}

	/// The recording, where it records.
	pub fn take_recording(&mut self) -> Option<TimelineRecording> {
		self.recording.take()
	}

	/// The recording to add to, where it records.
	#[cfg(feature = "audio")]
	pub(crate) fn recording_mut(&mut self) -> Option<&mut TimelineRecording> {
		self.recording.as_mut()
	}

	/// Whether the player beside the clock at `clock` records, a bake's.
	pub fn records(world: &World, clock: Entity) -> bool {
		world
			.get::<Self>(clock)
			.is_some_and(|player| player.recording.is_some())
	}

	/// The place of `entity` within the scene built at the site of the
	/// recording player at `clock`, else the failure naming `action`.
	pub(crate) fn place(
		world: &World,
		clock: Entity,
		action: Entity,
		entity: Entity,
	) -> Result<SceneAddress, String> {
		SceneTarget::place_within(world, clock, entity).map_err(|err| {
			format!(
				"{} acted on {entity}, which has no place in the document, ie \
				 the run spawned it other than by `<InsertInstance>`: {err}",
				TimelineBaker::name(world, action),
			)
		})
	}

	/// Records `edit` at the time of the clock at `clock`, or the failure
	/// keying it, where the player beside it records.
	pub(crate) fn record(
		world: &mut World,
		clock: Entity,
		edit: Result<TimelineEdit, String>,
	) {
		let Some(now) = world.get::<RunClock>(clock).map(RunClock::now) else {
			return;
		};
		let Some(recording) = world
			.get_mut::<Self>(clock)
			.and_then(|player| player.into_inner().recording.as_mut())
		else {
			return;
		};
		match edit {
			Ok(edit) => {
				recording.timeline.push(now, edit);
			}
			Err(failure) => recording.failures.push(failure),
		}
	}

	/// Holds `bodies`, the scenes of an instance showing `document` a run
	/// spawned, where the player beside the clock at `clock` records.
	pub(crate) fn record_bodies(
		world: &mut World,
		clock: Entity,
		document: DocPath,
		bodies: TimelineBodies,
	) {
		if let Some(recording) = world
			.get_mut::<Self>(clock)
			.and_then(|player| player.into_inner().recording.as_mut())
		{
			recording.spawned.push((document, bodies));
		}
	}

	/// Calls each of `runs`, the [`RunOnReady`] entities of an instance a run
	/// spawned, as the bake calls its document's, where the player beside the
	/// clock at `clock` records, so the timeline ends once they end too.
	/// Live, each runs itself as its instance is ready.
	pub(crate) fn call_ready(
		world: &mut World,
		clock: Entity,
		runs: Vec<Entity>,
	) {
		let Some(recording) = world
			.get_mut::<Self>(clock)
			.and_then(|player| player.into_inner().recording.as_mut())
		else {
			return;
		};
		recording.ready_runs.extend(runs.iter().copied());
		for run in runs {
			// started here, so the clock cannot move on before they begin
			let started = match world.get_entity_mut(run) {
				Ok(mut entity) => RunOnReady::start(&mut entity),
				Err(err) => Err(err.into()),
			};
			world.run_async(move |world: AsyncWorld| async move {
				let result = match started {
					Ok(run) => run.wait().await,
					Err(err) => Err(err),
				};
				world
					.with(move |world: &mut World| {
						let name = TimelineBaker::name(world, run);
						let Some(recording) =
							world.get_mut::<Self>(clock).and_then(|player| {
								player.into_inner().recording.as_mut()
							})
						else {
							return;
						};
						recording.ready_runs.retain(|entity| *entity != run);
						if let Err(err) = result {
							recording
								.ready_errors
								.push(format!("{name}: {err}"));
						}
					})
					.await;
			});
		}
	}

	/// The value of `address` on the clock at `clock` now, by the change in
	/// effect there, `None` where no change holds it.
	pub fn sample(
		world: &World,
		clock: Entity,
		address: &LiveAddress,
	) -> Option<SampledValue> {
		let now = world.get::<RunClock>(clock)?.now();
		world
			.get::<Self>(clock)?
			.tracks
			.sample_address(address, now)
	}

	/// The value of `address` on the clock at `clock` at `time`, by the
	/// changes the player holds, `None` where none holds it: a change
	/// scheduled to begin later included, ie a sound's fade out.
	#[cfg(feature = "audio")]
	pub(crate) fn sample_at(
		world: &World,
		clock: Entity,
		address: &LiveAddress,
		time: Duration,
	) -> Option<SampledValue> {
		world
			.get::<Self>(clock)?
			.tracks
			.sample_address(address, time)
	}

	/// Drops each change of `address` by the player beside the clock at
	/// `clock` beginning after the clock's time at a start `scheduled`
	/// names, and from its recording, ie a fade scheduled for the end of a
	/// sound that was cut, leaving what others scheduled.
	#[cfg(feature = "audio")]
	pub(crate) fn withdraw(
		world: &mut World,
		clock: Entity,
		address: &LiveAddress,
		scheduled: impl Fn(Duration) -> bool,
	) {
		let Some(now) = world.get::<RunClock>(clock).map(RunClock::now) else {
			return;
		};
		let types = SampleTypes::of(world);
		let keyed = Self::records(world, clock)
			.then(|| Self::key(world, clock, address.entity, address, &types));
		let Some(player) = world.get_mut::<Self>(clock) else {
			return;
		};
		let player = player.into_inner();
		player.tracks.withdraw_after(address, now, &scheduled);
		if let (Some(recording), Some(Ok(target))) =
			(&mut player.recording, keyed)
		{
			recording.timeline.withdraw_after(&target, now, &scheduled);
		}
	}

	/// When the change of `address` in effect on the clock at `clock` now
	/// began.
	pub fn active_start(
		world: &World,
		clock: Entity,
		address: &LiveAddress,
	) -> Option<Duration> {
		let now = world.get::<RunClock>(clock)?.now();
		world.get::<Self>(clock)?.tracks.active_start(address, now)
	}

	/// Adds `segment` as a change of `address` by `action`, on the player
	/// beside the clock at `clock`, inserted where there is none. `base` is
	/// the whole value there before, a view part's field included, `None`
	/// for an attribute not there. A recording player records it as an ease,
	/// or as a set where it has no duration and changes a whole value.
	///
	/// # Errors
	/// Errors where the address points at no value, its type cannot read
	/// either end, or nothing lies between them.
	pub fn push(
		world: &mut World,
		clock: Entity,
		action: Entity,
		address: LiveAddress,
		base: Option<Value>,
		segment: Segment<Value>,
	) -> Result {
		let types = SampleTypes::of(world);
		let keyed = world
			.get::<Self>(clock)
			.is_some_and(|player| player.recording.is_some())
			.then(|| Self::key(world, clock, action, &address, &types));
		let mut entity = world.entity_mut(clock);
		let mut player = entity.entry::<Self>().or_default();
		let mut player = player.get_mut();
		player
			.tracks
			.insert_base(address.clone(), base.as_ref(), &types)?
			.push(&address, segment.clone(), &types)?;
		if let (Some(recording), Some(keyed)) = (&mut player.recording, keyed) {
			match keyed {
				Ok(target) => recording.record(target, segment),
				Err(failure) => recording.failures.push(failure),
			}
		}
		Ok(())
	}

	/// The place of `address` within the scene built at `site`, its
	/// component by def id as a stored timeline holds it, else the failure
	/// naming `action`.
	fn key(
		world: &World,
		site: Entity,
		action: Entity,
		address: &LiveAddress,
		types: &SampleTypes,
	) -> Result<SceneAddress, String> {
		SceneTarget::place_within(world, site, address.entity)
			.and_then(|place| {
				address.field.at_place(
					&place,
					&types.registry(),
					types.def_ids(),
				)
			})
			.map_err(|err| {
				format!(
					"{} changed `{}` of {}, which has no place in the document, \
					 ie the run spawned it other than by `<InsertInstance>`: {err}",
					TimelineBaker::name(world, action),
					address.field,
					address.entity,
				)
			})
	}

	/// Records a call reported by the [`CallTrace`] at this player's site,
	/// its action keyed by its place there.
	pub(crate) fn record_call(ev: On<TracedCall>, mut world: DeferredWorld) {
		let TracedCall {
			trace,
			action,
			call,
			change,
		} = ev.event().clone();
		let keyed =
			SceneTarget::place_within(&world, trace, action).map_err(|err| {
				format!(
					"{} was called, which has no place in the document, ie the \
					 run spawned it other than by `<InsertInstance>`: {err}",
					TimelineBaker::name(&world, action)
				)
			});
		let Some(mut player) = world.get_mut::<Self>(trace) else {
			return;
		};
		let Some(recording) = &mut player.recording else {
			return;
		};
		match (change, keyed) {
			(CallChange::Began(began), Ok(action)) => {
				recording.timeline.push(began, TimelineEdit::Call {
					target: action.clone(),
					duration: None,
				});
				recording.calls.insert(call, (began, action));
			}
			(CallChange::Ended(ended), Ok(_)) => {
				if let Some((began, action)) = recording.calls.remove(&call)
					&& let Err(err) =
						recording.timeline.end_call(began, &action, ended)
				{
					recording.failures.push(err.to_string());
				}
			}
			(CallChange::Began(_), Err(failure)) => {
				recording.failures.push(failure)
			}
			(CallChange::Ended(_), Err(_)) => {}
		}
	}

	/// Writes every change in effect into the world at its clock's time, in
	/// [`Update`] after [`RunClockSet`], dropping what is over and every
	/// address whose entity has gone.
	pub(crate) fn play(world: &mut World) {
		let players = world
			.query_filtered::<Entity, (With<Self>, With<RunClock>)>()
			.iter(world)
			.collect::<Vec<_>>();
		for clock in players {
			let now = world.get::<RunClock>(clock).unwrap().now();
			let Some(mut player) = world.get_mut::<Self>(clock) else {
				continue;
			};
			let since = player.applied.unwrap_or_default();
			let samples = player
				.tracks
				.changing(since, now)
				.map(|(address, value)| (address.clone(), value))
				.collect::<Vec<_>>();
			player.applied = Some(now);
			player.tracks.remove_finished(now);
			for (address, value) in samples {
				if world.get_entity(address.entity).is_err() {
					continue;
				}
				let target = address.field.target(world, address.entity);
				if let Err(err) = target.write(world, value) {
					world.handle_command_error::<Self>(bevyhow!(
						"the tween of `{}` on {} cannot be written: {err}",
						address.field,
						address.entity
					));
				}
			}
		}
	}
}

impl TimelineRecording {
	/// Every edit and call, keyed by the scene at the player's site.
	pub fn timeline(&self) -> &Timeline { &self.timeline }

	/// Each edit or call met at an entity with no place in the scene, named
	/// by the action meeting it.
	pub fn failures(&self) -> &[String] { &self.failures }

	/// The scenes of each instance the run spawned, by the document it
	/// shows, which its timeline is sampled over.
	pub fn spawned(&self) -> &[(DocPath, TimelineBodies)] { &self.spawned }

	/// Each [`RunOnReady`] entity of an instance the run spawned whose call
	/// still runs, which a bake waits on.
	pub fn ready_runs(&self) -> &[Entity] { &self.ready_runs }

	/// Each error a call of [`ready_runs`](Self::ready_runs) ended with.
	pub fn ready_errors(&self) -> &[String] { &self.ready_errors }

	/// The clips and cues its calls played and captioned.
	#[cfg(feature = "audio")]
	pub fn media(&self) -> &TimelineMedia { &self.media }

	/// The clips and cues to add to.
	#[cfg(feature = "audio")]
	pub(crate) fn media_mut(&mut self) -> &mut TimelineMedia { &mut self.media }

	/// Adds a failure keying an edit, call or clip.
	#[cfg(feature = "audio")]
	pub(crate) fn push_failure(&mut self, failure: String) {
		self.failures.push(failure);
	}

	/// Lasts until `time` at least, ie a wait after the last change.
	pub fn extend_to(&mut self, time: Duration) -> &mut Self {
		self.timeline.extend_to(time);
		self
	}

	/// Records `segment` changing `target`: a set where it has no duration
	/// and changes a whole value, else an ease.
	fn record(&mut self, target: SceneAddress, segment: Segment<Value>) {
		match (segment.duration.is_zero(), target.view_part()) {
			(true, None) => {
				self.timeline.push(segment.start, TimelineEdit::Patch {
					target,
					op: PatchOp::Set(segment.to),
				});
			}
			_ => {
				self.timeline.push_ease(target, segment);
			}
		}
	}
}
