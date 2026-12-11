//! [`CaptureWorker`], a microphone's audio to voice packets.
use crate::prelude::*;

/// Turns a microphone's audio into 20 ms Opus packets of voice: resampled
/// to 48 kHz mono, the speaker's echo cancelled, noise suppressed and gain
/// evened ([`EchoCanceller`]), then encoded. While muted it still answers a
/// packet of encoded silence per 20 ms captured, so a peer stays alive.
///
/// Muting cuts off by when audio was captured, never when it is processed:
/// audio captured before an unmute, still queued as it lands, is never
/// sent, and audio captured before a mute still is.
///
/// The echo reference is what the speaker actually played, its rendered
/// audio, resampled the same way ([`Self::render`]).
pub struct CaptureWorker {
	capture: Resampler,
	render: Resampler,
	echo: EchoCanceller,
	encoder: OpusEncoder,
	/// whether the microphone is muted, from [`Self::since`] on
	muted: bool,
	/// when the microphone was last muted or opened
	since: Option<Instant>,
	/// whether the audio last processed was muted, so a packet never mixes
	/// the two
	muting: bool,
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
			since: None,
			muting: false,
			muted_samples: 0,
			capture_end: None,
			render_lead: Duration::ZERO,
		}
		.xok()
	}

	/// Whether the microphone is muted.
	pub fn muted(&self) -> bool { self.muted }

	/// Mute or open the microphone for audio captured from `since` on, the
	/// instant it was asked, so what was captured before it keeps the state
	/// it was captured in.
	pub fn set_muted(&mut self, muted: bool, since: Instant) {
		if self.muted != muted {
			self.muted = muted;
			self.since = Some(since);
		}
	}

	/// Whether audio captured at `captured` is muted.
	fn muted_at(&self, captured: Instant) -> bool {
		match self.since {
			Some(since) if captured < since => !self.muted,
			_ => self.muted,
		}
	}

	/// Feed what the speaker played, the echo reference.
	///
	/// ## Errors
	///
	/// Errors when resampling or the canceller fails.
	pub fn render(&mut self, frame: AudioFrame) -> Result {
		let now = Instant::now();
		self.render_lead = frame.start.saturating_duration_since(now);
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
			&& frame.start.saturating_duration_since(end) > GAP_TOLERANCE
		{
			self.capture.reset();
			self.encoder.reset();
		}
		self.capture_end = Some(frame.end());
		let frame = self.capture.process_frame(frame)?;
		// the canceller keeps converging while muted, so opening the
		// microphone starts from a cancelled echo
		let age = Instant::now().saturating_duration_since(frame.start);
		self.echo.set_delay(age + self.render_lead)?;
		let samples = self.echo.capture(&frame.samples)?;
		// the canceller holds a partial block, so the output trails the input
		let held = AudioFormat::VOICE.frames_duration(samples.len());
		let start = frame.end().checked_sub(held).unwrap_or(frame.start);
		let muted = self.muted_at(start);
		if self.muting != muted {
			// what was half encoded across the change is dropped
			self.muting = muted;
			self.muted_samples = 0;
			self.encoder.reset();
		}
		if muted {
			self.muted_samples += samples.len();
			let mut packets = Vec::new();
			while self.muted_samples >= OpusPacket::SAMPLES {
				self.muted_samples -= OpusPacket::SAMPLES;
				packets.push(self.encoder.silence(start)?);
			}
			return packets.xok();
		}
		self.encoder.encode(&AudioFrame::new(
			AudioFormat::VOICE,
			samples,
			start,
		))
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
		worker.set_muted(true, Instant::now());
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

	/// The level of what `packets` decode to.
	fn level(packets: &[OpusPacket]) -> f32 {
		let mut decoder = OpusDecoder::new().unwrap();
		packets
			.iter()
			.flat_map(|packet| decoder.decode(Some(&packet.data)).unwrap())
			.collect::<Vec<_>>()
			.xmap(|decoded| signal_ext::rms(&decoded))
	}

	/// A tone of `length` captured `ago`.
	fn captured(ago: Duration, length: Duration) -> AudioFrame {
		AudioFrame::new(
			AudioFormat::VOICE,
			signal_ext::tone(440., 48_000, length),
			Instant::now() - ago,
		)
	}

	/// Audio captured while muted and processed after an unmute is never
	/// sent, and audio captured after it is.
	#[beet_core::test]
	fn an_unmute_cuts_off_what_came_before() {
		let mut worker = CaptureWorker::new(
			AudioFormat::VOICE,
			AudioFormat::VOICE,
			EchoConfig::ECHO_ONLY,
		)
		.unwrap();
		let start = Instant::now();
		worker.set_muted(true, start - Duration::from_secs(1));
		worker.set_muted(false, start);
		let before = worker
			.capture(captured(
				Duration::from_millis(400),
				Duration::from_millis(400),
			))
			.unwrap();
		level(&before).xpect_less_than(0.001);
		let after = worker
			.capture(AudioFrame::new(
				AudioFormat::VOICE,
				signal_ext::tone(440., 48_000, Duration::from_millis(400)),
				start,
			))
			.unwrap();
		level(&after).xpect_greater_than(0.1);
	}

	/// Audio captured before a mute and processed after it is still sent.
	#[beet_core::test]
	fn a_mute_keeps_what_came_before() {
		let mut worker = CaptureWorker::new(
			AudioFormat::VOICE,
			AudioFormat::VOICE,
			EchoConfig::ECHO_ONLY,
		)
		.unwrap();
		worker.set_muted(true, Instant::now());
		let before = worker
			.capture(captured(
				Duration::from_millis(800),
				Duration::from_millis(400),
			))
			.unwrap();
		level(&before).xpect_greater_than(0.1);
	}
}
