//! [`CaptureWorker`], a microphone's audio to voice packets.
use crate::prelude::*;

/// Turns a microphone's audio into 20 ms Opus packets of voice: resampled
/// to 48 kHz mono, the speaker's echo cancelled, noise suppressed and gain
/// evened ([`EchoCanceller`]), then encoded. While muted it still answers a
/// packet of encoded silence per 20 ms captured, so a peer stays alive.
///
/// The echo reference is what the speaker actually played, its rendered
/// audio, resampled the same way ([`Self::render`]).
pub struct CaptureWorker {
	capture: Resampler,
	render: Resampler,
	echo: EchoCanceller,
	encoder: OpusEncoder,
	muted: bool,
	/// muted samples captured since the last silence packet
	muted_samples: usize,
	/// just past the last capture, to notice a gap
	capture_end: Option<Instant>,
	/// how far ahead of being rendered the speaker plays
	render_lead: Duration,
}

/// A gap in capture past this resets what was held across it.
const GAP_TOLERANCE: Duration = Duration::from_millis(20);

impl CaptureWorker {
	/// A worker for a microphone of `input` format against a speaker of
	/// `output` format, running `config`'s stages.
	///
	/// ## Errors
	///
	/// Errors when a resampler or the encoder cannot be made.
	pub fn new(
		input: AudioFormat,
		output: AudioFormat,
		config: EchoConfig,
	) -> Result<Self> {
		Self {
			capture: Resampler::new(input.rate, 48_000)?,
			render: Resampler::new(output.rate, 48_000)?,
			echo: EchoCanceller::new(config),
			encoder: OpusEncoder::new()?,
			muted: false,
			muted_samples: 0,
			capture_end: None,
			render_lead: Duration::ZERO,
		}
		.xok()
	}

	/// Whether the microphone is muted.
	pub fn muted(&self) -> bool { self.muted }

	/// Mute or open the microphone. What was half encoded across the change
	/// is dropped, so no packet mixes the two.
	pub fn set_muted(&mut self, muted: bool) {
		if self.muted != muted {
			self.muted = muted;
			self.muted_samples = 0;
			self.encoder.reset();
		}
	}

	/// Feed what the speaker played, the echo reference.
	///
	/// ## Errors
	///
	/// Errors when resampling or the canceller fails.
	pub fn render(&mut self, frame: AudioFrame) -> Result {
		let now = Instant::now();
		self.render_lead = frame.at.saturating_duration_since(now);
		let frame = self.render.process_frame(frame)?;
		self.echo.render(&frame.samples)
	}

	/// Process what the microphone captured, answering every whole packet
	/// it completes.
	///
	/// ## Errors
	///
	/// Errors when resampling, the canceller or encoding fails.
	pub fn capture(&mut self, frame: AudioFrame) -> Result<Vec<OpusPacket>> {
		if let Some(end) = self.capture_end
			&& frame.at.saturating_duration_since(end) > GAP_TOLERANCE
		{
			self.capture.reset();
			self.encoder.reset();
		}
		self.capture_end = Some(frame.end());
		let frame = self.capture.process_frame(frame)?;
		// the canceller keeps converging while muted, so opening the
		// microphone starts from a cancelled echo
		let age = Instant::now().saturating_duration_since(frame.at);
		self.echo.set_delay(age + self.render_lead)?;
		let samples = self.echo.capture(&frame.samples)?;
		if self.muted {
			self.muted_samples += samples.len();
			let mut packets = Vec::new();
			while self.muted_samples >= OpusPacket::SAMPLES {
				self.muted_samples -= OpusPacket::SAMPLES;
				packets.push(self.encoder.silence(frame.at)?);
			}
			return packets.xok();
		}
		// the canceller holds a partial block, so the output trails the input
		let held = AudioFormat::VOICE.frames_duration(samples.len());
		let at = frame.end().checked_sub(held).unwrap_or(frame.at);
		self.encoder
			.encode(&AudioFrame::new(AudioFormat::VOICE, samples, at))
	}

	/// Drain what `output` has rendered and `input` has captured, without
	/// waiting, answering every packet completed.
	///
	/// ## Errors
	///
	/// Errors when either device failed, or processing fails.
	pub fn service(
		&mut self,
		input: &mut AudioInput,
		output: &mut AudioOutput,
	) -> Result<Vec<OpusPacket>> {
		while let Some(frame) = output.take_rendered() {
			self.render(frame)?;
		}
		let mut packets = Vec::new();
		while let Some(frame) = input.try_frame() {
			packets.extend(self.capture(frame?)?);
		}
		packets.xok()
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	fn encodes_what_was_captured() {
		let format = AudioFormat::new(44_100, 2);
		let mut worker = CaptureWorker::new(
			format,
			AudioFormat::VOICE,
			EchoConfig::ECHO_ONLY,
		)
		.unwrap();
		let tone = signal_ext::tone(440., 44_100, Duration::from_secs(1));
		let frame =
			AudioFrame::new(AudioFormat::new(44_100, 1), tone, Instant::now())
				.into_channels(2);
		let packets = worker.capture(frame).unwrap();
		// all but what the resampler and the canceller still hold
		(packets.len() as f32).xpect_close_within(49., 1.);
	}

	#[beet_core::test]
	fn sends_silence_while_muted() {
		let mut worker = CaptureWorker::new(
			AudioFormat::VOICE,
			AudioFormat::VOICE,
			EchoConfig::ECHO_ONLY,
		)
		.unwrap();
		worker.set_muted(true);
		let tone = signal_ext::tone(440., 48_000, Duration::from_secs(1));
		let packets = worker
			.capture(AudioFrame::new(AudioFormat::VOICE, tone, Instant::now()))
			.unwrap();
		packets.len().xpect_eq(50);
		let mut decoder = OpusDecoder::new().unwrap();
		let decoded: Vec<f32> = packets
			.iter()
			.flat_map(|packet| decoder.decode(Some(&packet.data)).unwrap())
			.collect();
		signal_ext::rms(&decoded).xpect_less_than(0.001);
	}
}
