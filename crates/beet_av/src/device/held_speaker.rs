//! [`Speaker`], a speaker declared above whatever plays sound, and
//! [`HeldSpeaker`], an [`AudioOutput`] held open for any `Send` caller.
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::bevy::ecs::lifecycle::HookContext;
use beet_core::exports::bevy::ecs::world::DeferredWorld;

/// `<Speaker device="beet-rig-speaker"/>`: the speaker whatever plays sound
/// at or below it plays on, ie `beet_vector`'s `PlayAudio`, opened by device
/// name through the installed [`AvBackend`] as it is inserted and held
/// beside it as a [`HeldSpeaker`]. Nothing plays sound live with none
/// declared, since a runtime with no device declared has none.
///
/// ## Errors
///
/// Raises the device's failure to open through the world's command error
/// handler, naming it, and a world with no async runtime holds no speaker.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = Speaker::on_insert)]
pub struct Speaker {
	/// The device, by name, [`DeviceInfo::DEFAULT`] for the backend's
	/// default.
	pub device: SmolStr,
}

/// An [`AudioOutput`] held open by a local task, so anything can play
/// through it, a `Send` component or system included, as a
/// [`HeldCamera`] holds a camera. Frames queue in the order given, and
/// [`Self::clear`] drops whatever the device has queued once every frame
/// given before it has been queued. Cloning shares the speaker, which
/// closes once every clone drops.
#[derive(Clone, Component)]
pub struct HeldSpeaker {
	name: SmolStr,
	format: AudioFormat,
	asks: async_channel::Sender<SpeakerAsk>,
}

/// One ask of a [`HeldSpeaker`].
enum SpeakerAsk {
	/// Queue the frame, in the speaker's format.
	Play(AudioFrame),
	/// Drop what is queued.
	Clear,
}

/// The backend's default speaker, so `<Speaker/>` plays where the platform
/// does.
impl Default for Speaker {
	fn default() -> Self { Self::new(DeviceInfo::DEFAULT) }
}

impl Speaker {
	/// A speaker declared as the device `device`.
	pub fn new(device: impl Into<SmolStr>) -> Self {
		Self {
			device: device.into(),
		}
	}

	/// Opens the declared device on a local task and holds it beside the
	/// declaration.
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let Some(device) = world
			.get::<Self>(cx.entity)
			.map(|speaker| speaker.device.clone())
		else {
			return;
		};
		world.commands().entity(cx.entity).queue(
			move |mut entity: EntityWorldMut| {
				if !entity.world().contains_resource::<AsyncWorld>() {
					return;
				}
				entity.run_async_local(async move |entity| -> Result {
					let held = AudioOutput::open(&device)
						.await
						.map_err(|err| {
							bevyhow!("`<Speaker device=\"{device}\">`: {err}")
						})?
						.hold();
					entity.insert(held).await?;
					Ok(())
				});
			},
		);
	}
}

impl AudioOutput {
	/// Hold this speaker open on a local task, playing what every clone of
	/// the [`HeldSpeaker`] returned gives it.
	pub fn hold(self) -> HeldSpeaker {
		let name = SmolStr::new(self.name());
		let format = self.format();
		let (asks, receiver) = async_channel::unbounded::<SpeakerAsk>();
		async_ext::spawn_local(Self::serve(self, receiver)).detach();
		HeldSpeaker { name, format, asks }
	}

	/// Play each ask in turn until every [`HeldSpeaker`] has dropped.
	async fn serve(mut self, asks: async_channel::Receiver<SpeakerAsk>) {
		while let Ok(ask) = asks.recv().await {
			match ask {
				SpeakerAsk::Play(frame) => {
					if let Err(err) = self.play(&frame).await {
						error!(
							"speaker `{}` failed to play: {err}",
							self.name()
						);
					}
				}
				SpeakerAsk::Clear => {
					self.clear();
				}
			}
		}
	}
}

impl HeldSpeaker {
	/// The speaker's name.
	pub fn name(&self) -> &str { &self.name }

	/// The format the speaker plays.
	pub fn format(&self) -> AudioFormat { self.format }

	/// Queue `frame` after everything given before it, without waiting.
	///
	/// ## Errors
	///
	/// Errors when the frame is not in the speaker's format, or its task has
	/// ended.
	pub fn play(&self, frame: AudioFrame) -> Result {
		if frame.format != self.format {
			bevybail!(
				"`{}` plays {:?}, not {:?}: resample first",
				self.name,
				self.format,
				frame.format
			);
		}
		self.ask(SpeakerAsk::Play(frame))
	}

	/// Drop what the speaker has queued, once everything given before has
	/// been queued, ie on a pause.
	///
	/// ## Errors
	///
	/// Errors when its task has ended.
	pub fn clear(&self) -> Result { self.ask(SpeakerAsk::Clear) }

	fn ask(&self, ask: SpeakerAsk) -> Result {
		self.asks
			.try_send(ask)
			.map_err(|_| bevyhow!("speaker `{}` is no longer held", self.name))
	}
}

impl core::fmt::Debug for HeldSpeaker {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("HeldSpeaker").field(&self.name).finish()
	}
}


#[cfg(all(test, feature = "ring"))]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	async fn plays_then_clears_from_its_task() {
		let format = AudioFormat::new(1000, 1);
		let (output, mut speaker) = AudioOutput::scripted(format);
		let held = output.hold();
		held.play(AudioFrame::new(format, vec![0.5; 20], Instant::now()))
			.unwrap();
		// the play reaches the task, then the speaker renders it
		time_ext::sleep(Duration::from_millis(20)).await;
		speaker.render(10).samples.xpect_eq(vec![0.5; 10]);
		held.clear().unwrap();
		// the clear reaches the task, then nothing is left to play
		time_ext::sleep(Duration::from_millis(20)).await;
		speaker.render(10).samples.xpect_eq(vec![0.; 10]);
		held.play(AudioFrame::new(
			AudioFormat::new(2000, 1),
			vec![0.5],
			Instant::now(),
		))
		.unwrap_err()
		.to_string()
		.xpect_contains("resample first");
	}
}
