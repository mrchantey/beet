//! [`VoiceThread`], a microphone and a speaker carrying voice packets,
//! serviced on a thread of their own.
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite::future;
use std::sync::Arc;

/// A microphone and a speaker on a thread of their own, a voice call's
/// devices: what the microphone hears answered as 20 ms Opus packets by a
/// [`CaptureWorker`], each handed to `on_packet`, and packets received
/// played on the speaker by a [`Playout`], whose rendered audio is the
/// canceller's echo reference. It is [`Loopback`]'s join with a transport
/// between the two halves rather than nothing.
///
/// Devices are never `Send`, so both are opened on the thread and live
/// there, serviced every few milliseconds whoever's task is busy; this
/// handle only queues to it, and dropping it closes both.
pub struct VoiceThread {
	commands: async_channel::Sender<VoiceCommand>,
	failed: async_channel::Receiver<BevyError>,
	microphone: Arc<PeakMeter>,
	speaker: Arc<PeakMeter>,
	thread: Option<std::thread::JoinHandle<()>>,
}

/// The devices a [`VoiceThread`] opens, each by name.
#[derive(Debug, Clone)]
pub struct VoiceDevices {
	/// The microphone, [`DeviceInfo::DEFAULT`] for the default.
	pub microphone: SmolStr,
	/// The speaker, [`DeviceInfo::DEFAULT`] for the default.
	pub speaker: SmolStr,
	/// The stages run beside echo cancellation.
	pub echo: EchoConfig,
}

impl Default for VoiceDevices {
	fn default() -> Self {
		Self {
			microphone: DeviceInfo::DEFAULT.into(),
			speaker: DeviceInfo::DEFAULT.into(),
			echo: default(),
		}
	}
}

/// Received packets for a [`VoiceThread`]'s speaker, `Clone + Send` so a
/// transport's own task can feed it.
#[derive(Clone)]
pub struct VoiceReceiver(async_channel::Sender<VoiceCommand>);

impl VoiceReceiver {
	/// Play packet `seq`, put back in order with those around it.
	///
	/// ## Errors
	///
	/// Errors once the thread has ended.
	pub fn push(&self, seq: u16, data: Vec<u8>) -> Result {
		self.0
			.try_send(VoiceCommand::Received { seq, data })
			.map_err(|_| bevyhow!("the voice thread has ended"))
	}
}

enum VoiceCommand {
	Received {
		seq: u16,
		data: Vec<u8>,
	},
	/// Mute or open, from the instant asked.
	Mute(bool, Instant),
	BeginResponse,
	Silence,
}

impl VoiceThread {
	/// How often the thread moves audio along.
	pub const SERVICE_INTERVAL: Duration = Duration::from_millis(5);

	/// Open `devices` on a thread of their own, each packet the microphone
	/// completes handed to `on_packet` there.
	///
	/// ## Errors
	///
	/// Errors when a device cannot be opened, or a stage made for it.
	pub async fn open(
		devices: VoiceDevices,
		on_packet: impl 'static + Send + FnMut(OpusPacket),
	) -> Result<Self> {
		let VoiceDevices {
			microphone,
			speaker,
			echo,
		} = devices;
		Self::open_with(
			echo,
			move || {
				Box::pin(async move {
					(
						AudioInput::open(&microphone).await?,
						AudioOutput::open(&speaker).await?,
					)
						.xok()
				})
			},
			on_packet,
		)
		.await
	}

	/// [`Self::open`] with the devices `open` answers on the thread, ie
	/// scripted ones, running `echo`'s stages.
	///
	/// ## Errors
	///
	/// Errors when `open` does, or a stage cannot be made for its devices.
	pub async fn open_with(
		echo: EchoConfig,
		open: impl 'static
		+ Send
		+ FnOnce() -> LocalBoxedFuture<
			'static,
			Result<(AudioInput, AudioOutput)>,
		>,
		on_packet: impl 'static + Send + FnMut(OpusPacket),
	) -> Result<Self> {
		let (commands, commands_rx) = async_channel::unbounded();
		let (opened_tx, opened) = async_channel::bounded::<Result>(1);
		let (failed_tx, failed) = async_channel::bounded(1);
		let microphone = Arc::new(PeakMeter::default());
		let speaker = Arc::new(PeakMeter::default());
		let meters = (microphone.clone(), speaker.clone());
		let thread = std::thread::Builder::new()
			.name("beet-voice".into())
			.spawn(move || {
				async_ext::block_on(async move {
					let opened = async {
						let (input, output) = open().await?;
						VoiceService::new(input, output, echo, meters)
					};
					let mut service = match opened.await {
						Ok(service) => {
							opened_tx.send(Ok(())).await.ok();
							service
						}
						Err(err) => {
							opened_tx.send(Err(err)).await.ok();
							return;
						}
					};
					if let Err(err) = service.run(commands_rx, on_packet).await
					{
						failed_tx.send(err).await.ok();
					}
				})
			})?;
		let this = Self {
			commands,
			failed,
			microphone,
			speaker,
			thread: Some(thread),
		};
		opened
			.recv()
			.await
			.map_err(|_| bevyhow!("the voice thread ended while opening"))??;
		this.xok()
	}

	/// What feeds the speaker received packets.
	pub fn receiver(&self) -> VoiceReceiver {
		VoiceReceiver(self.commands.clone())
	}

	/// Mute or open the microphone from now on, cut off by when audio was
	/// captured ([`CaptureWorker::set_muted`]): muted, it still answers
	/// encoded silence.
	pub fn set_muted(&self, muted: bool) {
		self.command(VoiceCommand::Mute(muted, Instant::now()));
	}

	/// A response begins playing: received packets play again after a
	/// [`Self::silence`].
	pub fn begin_response(&self) { self.command(VoiceCommand::BeginResponse); }

	/// Drop everything the speaker has queued at once, and every packet
	/// received until the next [`Self::begin_response`], since what a
	/// sender had in flight still arrives.
	pub fn silence(&self) { self.command(VoiceCommand::Silence); }

	/// The microphone's and the speaker's peak levels since last asked, each
	/// from `0` to `1`.
	pub fn levels(&self) -> (f32, f32) {
		(self.microphone.take(), self.speaker.take())
	}

	/// Resolves with why the thread ended, ie a device failed; never while
	/// it runs.
	pub async fn failed(&self) -> BevyError {
		match self.failed.recv().await {
			Ok(err) => err,
			Err(_) => future::pending().await,
		}
	}

	fn command(&self, command: VoiceCommand) {
		// a closed queue is a thread that ended, which `failed` reports
		let _ = self.commands.try_send(command);
	}
}

impl Drop for VoiceThread {
	fn drop(&mut self) {
		// a closed queue ends the thread's loop, closing both devices
		self.commands.close();
		if let Some(thread) = self.thread.take() {
			thread.join().ok();
		}
	}
}

/// The thread's own half: the devices and the stages between them.
struct VoiceService {
	input: AudioInput,
	worker: CaptureWorker,
	playout: Playout,
	microphone: Arc<PeakMeter>,
	speaker: Arc<PeakMeter>,
	/// Whether received packets are dropped, from a silence until the next
	/// response begins.
	silenced: bool,
}

impl VoiceService {
	fn new(
		input: AudioInput,
		output: AudioOutput,
		echo: EchoConfig,
		(microphone, speaker): (Arc<PeakMeter>, Arc<PeakMeter>),
	) -> Result<Self> {
		Self {
			worker: CaptureWorker::new(input.format(), output.format(), echo)?,
			playout: Playout::new(output)?,
			input,
			microphone,
			speaker,
			silenced: false,
		}
		.xok()
	}

	/// Apply each command as it lands and move audio along at least every
	/// [`VoiceThread::SERVICE_INTERVAL`], until the handle is dropped.
	async fn run(
		&mut self,
		commands: async_channel::Receiver<VoiceCommand>,
		mut on_packet: impl FnMut(OpusPacket),
	) -> Result {
		loop {
			let next =
				future::or(async { Some(commands.recv().await) }, async {
					time_ext::sleep(VoiceThread::SERVICE_INTERVAL).await;
					None
				})
				.await;
			match next {
				Some(Ok(command)) => self.apply(command)?,
				// the handle is gone
				Some(Err(_)) => return Ok(()),
				None => {}
			}
			for packet in self
				.worker
				.service(&mut self.input, self.playout.output_mut())?
			{
				on_packet(packet);
			}
			self.playout.service()?;
			self.microphone.record(self.input.take_level());
			self.speaker.record(self.playout.output_mut().take_level());
		}
	}

	fn apply(&mut self, command: VoiceCommand) -> Result {
		match command {
			VoiceCommand::Received { .. } if self.silenced => {}
			VoiceCommand::Received { seq, data } => {
				self.playout.push(seq, data)?
			}
			VoiceCommand::Mute(muted, since) => {
				self.worker.set_muted(muted, since)
			}
			VoiceCommand::BeginResponse => self.silenced = false,
			VoiceCommand::Silence => {
				self.silenced = true;
				self.playout.silence()?;
			}
		}
		Ok(())
	}
}


#[cfg(all(test, feature = "ring"))]
mod test {
	use crate::prelude::*;
	use beet_core::exports::async_channel;

	/// A thread over scripted devices, answering it, the test sides of its
	/// devices and the packets it sends.
	async fn scripted() -> (
		VoiceThread,
		ScriptedInput,
		ScriptedOutput,
		async_channel::Receiver<OpusPacket>,
	) {
		let (sides_tx, sides) = async_channel::bounded(1);
		let (packets_tx, packets) = async_channel::unbounded();
		let voice = VoiceThread::open_with(
			EchoConfig::ECHO_ONLY,
			move || {
				Box::pin(async move {
					let (input, microphone) =
						AudioInput::scripted(AudioFormat::VOICE);
					let (output, speaker) =
						AudioOutput::scripted(AudioFormat::VOICE);
					sides_tx.try_send((microphone, speaker)).unwrap();
					(input, output).xok()
				})
			},
			move |packet| {
				packets_tx.try_send(packet).ok();
			},
		)
		.await
		.unwrap();
		let (microphone, speaker) = sides.recv().await.unwrap();
		(voice, microphone, speaker, packets)
	}

	#[beet_core::test(timeout_ms = 10_000)]
	async fn carries_voice_both_ways() {
		let (voice, mut microphone, mut speaker, packets) = scripted().await;
		microphone.push(&signal_ext::tone(
			440.,
			48_000,
			Duration::from_secs(1),
		));
		// what the microphone heard, sent back as a peer would
		let receiver = voice.receiver();
		for seq in 0..40u16 {
			receiver
				.push(seq, packets.recv().await.unwrap().data)
				.unwrap();
		}
		time_ext::sleep(Duration::from_millis(100)).await;
		let heard = speaker.render_for(Duration::from_millis(800)).samples;
		let tail = &heard[heard.len() - 19_200..];
		signal_ext::frequency(tail, 48_000).xpect_close_within(440., 2.);
		// the thread meters what played on its next turn
		time_ext::sleep(VoiceThread::SERVICE_INTERVAL * 4).await;
		let (microphone_level, speaker_level) = voice.levels();
		microphone_level.xpect_greater_than(0.4);
		speaker_level.xpect_greater_than(0.2);

		// silenced, nothing queued plays, nor what arrives after it
		for seq in 40..45u16 {
			receiver
				.push(seq, packets.recv().await.unwrap().data)
				.unwrap();
		}
		time_ext::sleep(Duration::from_millis(100)).await;
		voice.silence();
		for seq in 45..48u16 {
			receiver
				.push(seq, packets.recv().await.unwrap().data)
				.unwrap();
		}
		time_ext::sleep(Duration::from_millis(100)).await;
		signal_ext::rms(
			&speaker.render_for(Duration::from_millis(100)).samples,
		)
		.xpect_eq(0.);
		// until the next response begins
		voice.begin_response();
		for seq in 48..50u16 {
			receiver
				.push(seq, packets.recv().await.unwrap().data)
				.unwrap();
		}
		time_ext::sleep(Duration::from_millis(100)).await;
		signal_ext::rms(&speaker.render_for(Duration::from_millis(40)).samples)
			.xpect_greater_than(0.1);
	}
}
