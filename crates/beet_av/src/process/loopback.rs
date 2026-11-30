//! [`Loopback`], a microphone to a speaker through the whole pipeline.
use crate::prelude::*;

/// A microphone played back on a speaker through everything voice goes
/// through but a network: the [`CaptureWorker`] encodes what is captured,
/// and each packet is handed straight to a [`Playout`], numbered as a peer
/// would number it, which decodes and plays it.
///
/// It measures device handling and latency with no transport. The
/// speaker's rendered audio is not the echo reference by default, since a
/// loopback's speaker plays the microphone itself and cancelling it would
/// cancel the microphone.
pub struct Loopback {
	input: AudioInput,
	worker: CaptureWorker,
	playout: Playout,
	seq: u16,
	reference: bool,
}

/// How often a running [`Loopback`] moves audio along.
const SERVICE_INTERVAL: Duration = Duration::from_millis(5);

impl Loopback {
	/// A loopback from `input` to `output`, running `config`'s stages.
	///
	/// ## Errors
	///
	/// Errors when a stage cannot be made.
	pub fn new(
		input: AudioInput,
		output: AudioOutput,
		config: EchoConfig,
	) -> Result<Self> {
		Self {
			worker: CaptureWorker::new(
				input.format(),
				output.format(),
				config,
			)?,
			playout: Playout::new(output)?,
			input,
			seq: 0,
			reference: false,
		}
		.xok()
	}

	/// Feed the speaker's rendered audio to the canceller as its reference,
	/// as a call does. Only meaningful where the speaker is not playing the
	/// microphone back to itself.
	pub fn with_reference(mut self, reference: bool) -> Self {
		self.reference = reference;
		self
	}

	/// The capture side, ie to mute it.
	pub fn worker(&mut self) -> &mut CaptureWorker { &mut self.worker }

	/// The playout side.
	pub fn playout(&mut self) -> &mut Playout { &mut self.playout }

	/// The microphone's and the speaker's peak levels since last asked.
	pub fn levels(&mut self) -> (f32, f32) {
		(
			self.input.take_level(),
			self.playout.output_mut().take_level(),
		)
	}

	/// Move whatever has been captured through to the speaker, answering
	/// how many packets went.
	///
	/// ## Errors
	///
	/// Errors when a device fails, or processing does.
	pub fn service(&mut self) -> Result<usize> {
		let output = self.playout.output_mut();
		if !self.reference {
			// read and let go, so the reference never backs up
			while output.take_rendered().is_some() {}
		}
		let packets = self.worker.service(&mut self.input, output)?;
		let count = packets.len();
		for packet in packets {
			self.playout.push(self.seq, packet.data)?;
			self.seq = self.seq.wrapping_add(1);
		}
		self.playout.service()?;
		count.xok()
	}

	/// Run for `duration`, or until the microphone ends.
	///
	/// ## Errors
	///
	/// Errors when a device fails, or processing does.
	pub async fn run(&mut self, duration: Duration) -> Result {
		let start = Instant::now();
		while start.elapsed() < duration {
			self.service()?;
			time_ext::sleep(SERVICE_INTERVAL).await;
		}
		Ok(())
	}
}


#[cfg(all(test, feature = "ring"))]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	fn a_tone_comes_back_as_itself() {
		let input_format = AudioFormat::new(44_100, 2);
		let output_format = AudioFormat::new(48_000, 2);
		let (input, mut microphone) = AudioInput::scripted(input_format);
		let (output, mut speaker) = AudioOutput::scripted(output_format);
		let mut loopback =
			Loopback::new(input, output, EchoConfig::ECHO_ONLY).unwrap();
		let tone = signal_ext::tone(440., 44_100, Duration::from_secs(1));
		let stereo = AudioFrame::new(input_format.mono(), tone, Instant::now())
			.into_channels(2);
		// as a device would: 10 ms captured, 10 ms played, in turn
		for chunk in stereo.samples.chunks(882) {
			microphone.push(chunk);
			loopback.service().unwrap();
			speaker.render(480);
		}
		let heard = AudioFrame::new(
			output_format,
			speaker.heard().to_vec(),
			Instant::now(),
		)
		.into_mono()
		.samples;
		// once the pipeline's own delay has passed
		let tail = &heard[heard.len() - 24_000..];
		signal_ext::frequency(tail, 48_000).xpect_close_within(440., 2.);
		signal_ext::rms(tail).xpect_greater_than(0.2);
	}
}
