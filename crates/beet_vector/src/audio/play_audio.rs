//! [`PlayAudio`], an action playing a clip of its package.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_action::prelude::*;
use beet_av::prelude::*;
use beet_core::exports::bevy::ecs::lifecycle::HookContext;
use beet_core::exports::bevy::ecs::world::DeferredWorld;
use beet_net::prelude::*;
use core::time::Duration;

/// An action playing the wav `src` of its package, passing with
/// [`Outcome::PASS`] when its clock reaches the clip's end, so it composes
/// with every other action. The file is read as the document builds
/// ([`PlayAudioClip`]), so a run starts on time.
///
/// ```bsx
/// <PlayAudio src="assets/splash/root.wav"/>
/// <PlayAudio src="assets/music.wav" gain=0.5 fade_in="300ms" fade_out="1s"/>
/// ```
///
/// Its `gain` is a value like any other, so a [`Tween`] of `PlayAudio.gain`
/// is a fade of any shape, and `fade_in` and `fade_out` are sugar for two
/// such changes, eased straight from silence to `gain` as it starts and from
/// `gain` back to silence over its last `fade_out`. A run cut short, ie by a
/// [`Race`], stops there, withdrawing its fade out and holding its gain
/// where a fade in had reached.
///
/// Live it plays on the [`Speaker`] declared at or above it, through the
/// [`LiveMixer`] on its clock, and with none declared it is silent and keeps
/// its time. Baked it records its call, its gain's changes and its clip
/// ([`TimelineMedia`]), which [`AudioMixer::of_timeline`] mixes down.
///
/// ## Errors
///
/// A `src` that cannot be read, or that is not a wav, the one format
/// `beet_av` decodes, is raised through the world's command error handler
/// as the document builds, naming it, and a run of a clip not read fails.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(ContinueRun)]
#[component(on_insert = PlayAudio::on_insert)]
pub struct PlayAudio {
	/// The wav played, a file of the package.
	#[reflect(@RequiredField)]
	pub src: FwdPath,
	/// How loud it plays, one as the file is.
	pub gain: f32,
	/// How long it takes to rise from silence as it starts.
	pub fade_in: Duration,
	/// How long it takes to fall to silence before it ends.
	pub fade_out: Duration,
}

/// The clip a [`PlayAudio`] plays: its `src` read as the document builds
/// and decoded.
#[derive(Debug, Clone, Component)]
pub struct PlayAudioClip(pub Arc<AudioFrame>);

/// The sound of a running [`PlayAudio`], which a cut stops.
#[derive(Debug, Clone, Component)]
#[component(storage = "SparseSet", clone_behavior = Ignore)]
struct PlayAudioRun {
	/// The clock it keeps.
	clock: Entity,
	/// Its gain.
	gain: LiveAddress,
	/// When its fade in is over, its start where it has none.
	faded_in: Duration,
}

impl Default for PlayAudio {
	fn default() -> Self {
		Self {
			src: default(),
			gain: 1.,
			fade_in: Duration::ZERO,
			fade_out: Duration::ZERO,
		}
	}
}

impl PlayAudio {
	/// Plays the wav `src` of the package.
	pub fn new(src: FwdPath) -> Self { Self { src, ..default() } }

	/// This sound at `gain`.
	pub fn with_gain(mut self, gain: f32) -> Self {
		self.gain = gain;
		self
	}

	/// This sound rising from silence over `fade_in`.
	pub fn with_fade_in(mut self, fade_in: Duration) -> Self {
		self.fade_in = fade_in;
		self
	}

	/// This sound falling to silence over its last `fade_out`.
	pub fn with_fade_out(mut self, fade_out: Duration) -> Self {
		self.fade_out = fade_out;
		self
	}

	/// The field a fade changes, `PlayAudio.gain`.
	pub fn gain_field() -> TweenField {
		TweenField::parse("PlayAudio.gain").expect("a valid tween field")
	}

	/// Registers the action, its runs and their cuts.
	pub(crate) fn register(app: &mut App) {
		app.register_type::<Self>()
			.add_observer(Self::on_start)
			.add_observer(Self::on_interrupt);
	}

	/// Reads `src` as the document builds, parked so a settle waits for it.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(src) =
			world.get::<Self>(cx.entity).map(|play| play.src.clone())
		else {
			return;
		};
		world.commands().entity(cx.entity).queue(
			move |mut entity: EntityWorldMut| {
				if !entity.world().contains_resource::<AsyncWorld>() {
					return;
				}
				let label = format!("<PlayAudio src=\"{src}\">");
				if let Err(err) = TemplatePending::park_task(
					&mut entity,
					PendingKind::Passive,
					label,
					async move |entity, guard| {
						let read = Self::read(&entity, &src).await;
						let id = entity.id();
						entity
							.world()
							.with(move |world: &mut World| {
								match read {
									Ok(clip) => {
										if let Ok(mut entity) =
											world.get_entity_mut(id)
										{
											entity.insert(PlayAudioClip(clip));
										}
									}
									Err(err) => {
										world.handle_command_error::<Self>(err)
									}
								}
								guard.resolve(world);
							})
							.await;
					},
				) {
					entity.world_scope(|world| {
						world.handle_command_error::<Self>(err)
					});
				}
			},
		);
	}

	/// The wav `src` in the store `entity` resolves, decoded, or as another
	/// build of its document read it ([`ReadMedia`]).
	async fn read(
		entity: &AsyncEntity,
		src: &FwdPath,
	) -> Result<Arc<AudioFrame>> {
		let named =
			|err: BevyError| bevyhow!("`<PlayAudio src=\"{src}\">` {err}");
		if let Some(clip) = ReadMedia::clip(entity, src).await? {
			return Ok(clip);
		}
		let media_type = MediaType::from_path(src.as_str());
		if media_type != MediaType::Wav {
			return Err(named(bevyhow!(
				"is `{media_type}`, which beet_av does not decode: ask for a \
				 wav, 16 bit or float"
			)));
		}
		let store = entity
			.with_state::<AncestorQuery<&BlobStore>, _>(|entity, stores| {
				stores.get(entity).cloned()
			})
			.await?
			.map_err(|_| named(bevyhow!("has no store to read it from")))?;
		let bytes = store
			.get(src)
			.await
			.map_err(|err| named(bevyhow!("cannot be read: {err}")))?;
		AudioClip::Encoded(MediaBytes::new(MediaType::Wav, bytes.to_vec()))
			.into_pcm()
			.map_err(named)?
			.xmap(Arc::new)
			.xok()
	}

	/// As a run of a [`PlayAudio`] starts, plays its clip.
	fn on_start(
		ev: On<StartRunning<()>>,
		mut commands: Commands,
		plays: Query<&PlayAudio>,
	) {
		let action = ev.event().entity;
		let Ok(play) = plays.get(action) else {
			return;
		};
		let play = play.clone();
		commands.queue(move |world: &mut World| {
			if let Err(err) = play.start(world, action)
				&& let Ok(entity) = world.get_entity_mut(action)
				&& let Err(err) = FailRun::<Outcome>::new(err).apply(entity)
			{
				world.handle_command_error::<PlayAudio>(err);
			}
		});
	}

	/// As a run is removed before its end, stops its sound there.
	fn on_interrupt(
		ev: On<Remove<Running<Outcome>>>,
		mut commands: Commands,
		runs: Query<&PlayAudioRun>,
	) {
		let action = ev.event().event_target();
		let Ok(run) = runs.get(action) else {
			return;
		};
		let run = run.clone();
		commands.queue(move |world: &mut World| {
			if let Err(err) = run.cut(world, action) {
				world.handle_command_error::<PlayAudio>(err);
			}
		});
	}

	/// Plays the clip of `action` from its clock's time, scheduling its fades
	/// and its end.
	fn start(self, world: &mut World, action: Entity) -> Result {
		let named = |err: BevyError| {
			bevyhow!("`<PlayAudio src=\"{}\">` {err}", self.src)
		};
		let clip = world
			.get::<PlayAudioClip>(action)
			.map(|clip| clip.0.clone())
			.ok_or_else(|| {
				named(bevyhow!(
					"has not read its file, which is read as the document \
					 builds, needing `AsyncPlugin` and a store"
				))
			})?;
		let (clock, now) = world.with_state::<ClockQuery, _>(
			|clocks| -> Result<(Entity, Duration)> {
				(clocks.clock(action)?, clocks.now(action)?).xok()
			},
		)?;
		let duration = clip.duration();
		let gain = LiveAddress {
			entity: action,
			field: Self::gain_field(),
		};
		// the two fades, each a change of the gain
		let fades = [
			(self.fade_in.min(duration), now, 0., self.gain),
			(
				self.fade_out.min(duration),
				now + duration - self.fade_out.min(duration),
				self.gain,
				0.,
			),
		];
		for (fade, start, from, to) in fades {
			if fade.is_zero() {
				continue;
			}
			TimelinePlayer::push(
				world,
				clock,
				action,
				gain.clone(),
				Some(Value::from(self.gain)),
				Segment::new(Value::from(from), Value::from(to))
					.starting(start)
					.lasting(fade)
					.eased(EaseFunction::Linear),
			)
			.map_err(named)?;
		}
		world.entity_mut(action).insert((
			PlayAudioRun {
				clock,
				gain: gain.clone(),
				faded_in: now + self.fade_in.min(duration),
			},
			RunWake::new(now + duration, Self::finish),
		));
		// baked, the clip is recorded; live, it plays on the speaker declared
		if TimelinePlayer::records(world, clock) {
			TimelineMedia::record_clip(world, clock, action, clip);
		} else {
			LiveMixer::play(world, clock, action, MixVoice::new(now, clip));
		}
		Ok(())
	}

	/// Ends the run, its clip over.
	fn finish(mut entity: EntityWorldMut) -> Result {
		entity.remove::<PlayAudioRun>();
		EndRun(Outcome::PASS).apply(entity)
	}
}

impl PlayAudioRun {
	/// Stops the sound of `action` at its clock's time: its fade out
	/// withdrawn, its gain held where a fade in had reached, and its voice
	/// cut.
	fn cut(&self, world: &mut World, action: Entity) -> Result {
		let Some(now) = world.get::<RunClock>(self.clock).map(RunClock::now)
		else {
			return Ok(());
		};
		if let Ok(mut entity) = world.get_entity_mut(action) {
			entity.remove::<Self>();
		}
		// the gain is this run's own, so every change after now is its
		TimelinePlayer::withdraw(world, self.clock, &self.gain, |_| true);
		LiveMixer::cut(world, self.clock, action, now);
		if now >= self.faded_in || world.get_entity(action).is_err() {
			return Ok(());
		}
		let registry = world.resource::<AppTypeRegistry>().clone();
		let Some(reached) =
			TimelinePlayer::sample(world, self.clock, &self.gain)
				.map(|held| held.to_value(&registry.read()))
				.transpose()?
				.flatten()
		else {
			return Ok(());
		};
		TimelinePlayer::push(
			world,
			self.clock,
			action,
			self.gain.clone(),
			None,
			Segment::new(reached.clone(), reached)
				.starting(now)
				.lasting(Duration::ZERO),
		)
	}
}
