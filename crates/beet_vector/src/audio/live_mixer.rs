//! [`LiveMixer`], the sound playing live on a clock, written to each speaker
//! it plays on.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_av::prelude::*;
use core::time::Duration;

/// The sound playing live on the [`RunClock`] beside it: each running
/// [`PlayAudio`] as a [`MixVoice`] of an [`AudioMixer`] per [`Speaker`] it
/// plays on, inserted as the first one starts. It is never authored.
///
/// Each update after the clocks move and the [`TimelinePlayer`] writes, it
/// mixes the clock time passed since its last write and gives it to the
/// speaker, so sound follows its clock as a picture does. Each voice is
/// gained by its run's `PlayAudio.gain` as the clock's player holds it at
/// each instant, a fade scheduled ahead included, else as the world holds
/// it. Sound is written behind the clock by [`Self::CUSHION`], silence
/// given first, so a sound starting now is heard whole and the speaker
/// never runs dry between updates.
///
/// A pause, the clock's `speed` at zero, drops what each speaker has
/// queued, and the next write cushions again. Sound plays at its own rate
/// whatever the clock's speed, so a clock sped up or slowed down plays its
/// sound as written, its clips unstretched.
#[derive(Debug, Default, Component)]
pub struct LiveMixer {
	/// The sound for each speaker played on.
	outputs: Vec<LiveOutput>,
}

/// What a [`LiveMixer`] plays on one speaker.
#[derive(Debug)]
struct LiveOutput {
	/// The entity declaring it.
	declared: Entity,
	/// The speaker.
	speaker: HeldSpeaker,
	/// The voices playing on it, in its format.
	mixer: AudioMixer,
	/// The [`PlayAudio`] of each voice, by index.
	actions: Vec<Entity>,
	/// The frame on the clock written up to, `None` before the first write
	/// and after a pause.
	written: Option<usize>,
	/// The frame the first voice started at, written from once the speaker
	/// is cushioned, so a voice started before the first write is heard
	/// whole.
	first: Option<usize>,
}

impl LiveMixer {
	/// How far behind its clock sound is written: the silence given a
	/// speaker as it starts, bridging the time between updates.
	pub const CUSHION: Duration = Duration::from_millis(50);

	/// Plays `voice`, the clip of the [`PlayAudio`] `action`, on the
	/// [`Speaker`] declared at or above it, through the mixer beside the clock
	/// at `clock`. Nothing plays with none declared.
	pub(crate) fn play(
		world: &mut World,
		clock: Entity,
		action: Entity,
		voice: MixVoice,
	) {
		let Some((declared, speaker)) = world.with_state::<AncestorQuery<(
			Entity,
			&HeldSpeaker,
		)>, _>(|speakers| {
			speakers
				.get(action)
				.ok()
				.map(|(declared, speaker)| (declared, speaker.clone()))
		}) else {
			return;
		};
		let mut entity = world.entity_mut(clock);
		let mut mixer = entity.entry::<Self>().or_default();
		let mut mixer = mixer.get_mut();
		let index = match mixer
			.outputs
			.iter()
			.position(|output| output.declared == declared)
		{
			Some(index) => index,
			None => {
				mixer.outputs.push(LiveOutput {
					declared,
					mixer: AudioMixer::new(speaker.format()),
					first: Some(speaker.format().frames_in(voice.start)),
					speaker,
					actions: Vec::new(),
					written: None,
				});
				mixer.outputs.len() - 1
			}
		};
		let output = &mut mixer.outputs[index];
		match output.mixer.push(voice) {
			Ok(_) => output.actions.push(action),
			Err(err) => world.handle_command_error::<Self>(bevyhow!(
				"{} cannot play on `{}`: {err}",
				TimelineBaker::name(world, action),
				world
					.get::<Speaker>(declared)
					.map(|speaker| speaker.device.as_str())
					.unwrap_or("a speaker")
			)),
		}
	}

	/// Cuts the voice of the [`PlayAudio`] `action` at `time`, on the mixer
	/// beside the clock at `clock`.
	pub(crate) fn cut(
		world: &mut World,
		clock: Entity,
		action: Entity,
		time: Duration,
	) {
		let Some(mut mixer) = world.get_mut::<Self>(clock) else {
			return;
		};
		for output in &mut mixer.outputs {
			for (index, _) in output
				.actions
				.iter()
				.enumerate()
				.filter(|(_, played)| **played == action)
			{
				let voice = &mut output.mixer.voices_mut()[index];
				if voice.stops() > time {
					voice.end = Some(time);
				}
			}
		}
	}

	/// Writes the sound each clock's time has passed through to its
	/// speakers, in [`Update`] after the [`TimelinePlayer`] writes.
	pub(crate) fn mix(world: &mut World) {
		let clocks = world
			.query_filtered::<Entity, (With<Self>, With<RunClock>)>()
			.iter(world)
			.collect::<Vec<_>>();
		for clock in clocks {
			let Some(mut mixer) = world.entity_mut(clock).take::<Self>() else {
				continue;
			};
			let run_clock = world.get::<RunClock>(clock).unwrap();
			let (now, speed) = (run_clock.now(), run_clock.speed);
			for output in &mut mixer.outputs {
				if let Err(err) = output.write(world, clock, now, speed) {
					world.handle_command_error::<Self>(err);
				}
			}
			mixer.outputs.retain(|output| !output.actions.is_empty());
			if !mixer.outputs.is_empty() {
				world.entity_mut(clock).insert(mixer);
			}
		}
	}
}

impl LiveOutput {
	/// Gives the speaker the sound from its last write to `now`, dropping
	/// each voice stopped by then.
	fn write(
		&mut self,
		world: &World,
		clock: Entity,
		now: Duration,
		speed: f32,
	) -> Result {
		let format = self.mixer.format();
		if speed <= 0. {
			self.first = None;
			if self.written.take().is_some() {
				self.speaker.clear()?;
			}
			return Ok(());
		}
		let now_frame = format.frames_in(now);
		let first = match self.written {
			Some(written) => written,
			None => {
				let cushion = format.frames_in(LiveMixer::CUSHION);
				self.speaker.play(AudioFrame::new(
					format,
					vec![0.; cushion * format.channels as usize],
					Instant::now(),
				))?;
				self.first.take().unwrap_or(now_frame).min(now_frame)
			}
		};
		if now_frame > first {
			let field = PlayAudio::gain_field();
			let frame =
				self.mixer
					.mix_with(first, now_frame - first, |index, time| {
						let action = self.actions[index];
						let address = LiveAddress {
							entity: action,
							field: field.clone(),
						};
						TimelinePlayer::sample_at(world, clock, &address, time)
							.and_then(|gain| gain.field::<f32>())
							.or_else(|| {
								world
									.get::<PlayAudio>(action)
									.map(|play| play.gain)
							})
							.unwrap_or(1.)
					});
			self.speaker.play(frame)?;
		}
		self.written = Some(now_frame.max(first));
		// the voices stopped by now, dropped
		let written = format.frames_duration(now_frame);
		let mut index = 0;
		while index < self.actions.len() {
			if self.mixer.voices()[index].stops() <= written {
				self.mixer.voices_mut().remove(index);
				self.actions.remove(index);
			} else {
				index += 1;
			}
		}
		Ok(())
	}
}
