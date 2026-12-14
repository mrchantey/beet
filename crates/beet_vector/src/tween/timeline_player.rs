//! [`TimelinePlayer`], the edits of a running document still in effect,
//! applied each update on their clock.
use crate::prelude::*;
use beet_action::prelude::*;
use core::time::Duration;

/// The changes a running document's tweens have made and that are still in
/// effect, beside the [`RunClock`] they keep, applied to the world each
/// update at that clock's time. The first tween on a clock inserts it, so a
/// document animates in a runtime with no bake and no setup. It is never
/// authored.
///
/// Live it drops each change once it is over and written, so a loop never
/// grows it. A bake's player also records every change it is given
/// ([`TimelinePlayer::recording`]), the timeline the bake answers.
#[derive(Default, Component)]
pub struct TimelinePlayer {
	/// Every change still in effect, by live address.
	sampler: TimelineSampler<LiveAddress>,
	/// The clock time last applied, `None` before the first.
	applied: Option<Duration>,
	/// Every change given it, where it records.
	recording: Option<TimelineRecording>,
}

/// What a recording [`TimelinePlayer`] was given.
#[derive(Default)]
pub struct TimelineRecording {
	/// Every change, from when it began.
	timeline: Timeline<LiveAddress>,
	/// The action that first changed each address, which a refusal names.
	actions: HashMap<LiveAddress, Entity>,
}

impl TimelinePlayer {
	/// A player recording every change it is given, a bake's.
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
			.sampler
			.sample_address(address, now)
	}

	/// When the change of `address` in effect on the clock at `clock` now
	/// began.
	pub fn active_start(
		world: &World,
		clock: Entity,
		address: &LiveAddress,
	) -> Option<Duration> {
		let now = world.get::<RunClock>(clock)?.now();
		world.get::<Self>(clock)?.sampler.active_start(address, now)
	}

	/// Adds `segment` as a change of `address` by `action`, on the player
	/// beside the clock at `clock`, inserted where there is none. `base` is
	/// the whole value there before, a view part's field included, `None`
	/// for an attribute not there.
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
		let registry = world.resource::<AppTypeRegistry>().clone();
		let registry = registry.read();
		let def_ids = world.resource::<DefIds>().clone();
		let mut entity = world.entity_mut(clock);
		let mut player = entity.entry::<Self>().or_default();
		let mut player = player.get_mut();
		player.sampler.insert_base(
			address.clone(),
			base.as_ref(),
			&registry,
			&def_ids,
		)?;
		player.sampler.push_change(
			&address,
			segment.clone(),
			&registry,
			&def_ids,
		)?;
		if let Some(recording) = &mut player.recording {
			recording.actions.entry(address.whole()).or_insert(action);
			recording
				.timeline
				.insert_base(address.clone(), base)
				.push_change(address, segment)?;
		}
		Ok(())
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
				.sampler
				.changing(since, now)
				.map(|(address, value)| (address.clone(), value))
				.collect::<Vec<_>>();
			player.applied = Some(now);
			player.sampler.remove_finished(now);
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
	/// Every change, keyed by live address.
	pub fn timeline(&self) -> &Timeline<LiveAddress> { &self.timeline }

	/// The action that first changed `address`, or a part of it.
	pub fn action(&self, address: &LiveAddress) -> Option<Entity> {
		self.actions.get(&address.whole()).copied()
	}

	/// Lasts until `time` at least, ie a wait after the last change.
	pub fn extend_to(&mut self, time: Duration) -> &mut Self {
		self.timeline.extend_to(time);
		self
	}
}
