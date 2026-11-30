//! [`Playout`], received voice packets to a speaker.
use crate::prelude::*;

/// Plays received Opus packets on a speaker: back in order by a
/// [`ReorderBuffer`], decoded, a lost one concealed, resampled to the
/// device's rate and queued on its [`AudioOutput`].
///
/// Whenever the speaker has nothing queued, ie at the start of a response,
/// audio is held until a little has gathered, [`Self::PREBUFFER`], or the
/// first of it has waited that long, so the device's first callback cannot
/// drain one packet and play silence before the next arrives.
///
/// [`Self::silence`] drops everything queued at once, the decoder's history
/// with it, and answers how much of the response playing was heard, so a
/// conversation's item can be truncated to what the person actually heard.
pub struct Playout {
	output: AudioOutput,
	reorder: ReorderBuffer,
	decoder: OpusDecoder,
	resampler: Resampler,
	/// what the output had played when the current response began
	mark: Duration,
	/// decoded audio held while the speaker has nothing queued, in its format
	held: Vec<f32>,
	/// when the first held sample was decoded
	held_since: Option<Instant>,
}

impl Playout {
	/// A playout onto `output`.
	///
	/// ## Errors
	///
	/// Errors when the decoder or resampler cannot be made.
	pub fn new(output: AudioOutput) -> Result<Self> {
		Self {
			resampler: Resampler::new(48_000, output.format().rate)?,
			output,
			reorder: default(),
			decoder: OpusDecoder::new()?,
			mark: Duration::ZERO,
			held: default(),
			held_since: None,
		}
		.xok()
	}

	/// How much is held before playing into an empty queue.
	pub const PREBUFFER: Duration = Duration::from_millis(40);

	/// The speaker.
	pub fn output(&self) -> &AudioOutput { &self.output }

	/// The speaker, ie to read its rendered reference.
	pub fn output_mut(&mut self) -> &mut AudioOutput { &mut self.output }

	/// Take packet `seq`, then play whatever is ready.
	///
	/// ## Errors
	///
	/// Errors when decoding, resampling or the speaker fails.
	pub fn push(&mut self, seq: u16, data: Vec<u8>) -> Result {
		self.reorder.push(seq, data, Instant::now());
		self.service()
	}

	/// Play whatever is ready, a packet waited on past its deadline
	/// concealed, holding it while the queue is empty
	/// ([`Self::PREBUFFER`]). Called on a short interval, so a gap or a
	/// short last burst still plays out.
	///
	/// ## Errors
	///
	/// Errors when decoding, resampling or the speaker fails.
	pub fn service(&mut self) -> Result {
		while let Some(next) = self.reorder.pop(Instant::now()) {
			let decoded = match next {
				Reordered::Packet(data) => self.decoder.decode(Some(&data))?,
				Reordered::Lost => self.decoder.decode(None)?,
			};
			let format = self.output.format();
			let frame = AudioFrame::new(
				AudioFormat::new(format.rate, 1),
				self.resampler.process(&decoded)?,
				Instant::now(),
			)
			.into_channels(format.channels);
			if self.held.is_empty() {
				self.held_since = Some(Instant::now());
			}
			self.held.extend(frame.samples);
		}
		self.play_held()
	}

	/// Write what is held once the queue is playing, or enough has gathered,
	/// or it has waited long enough.
	fn play_held(&mut self) -> Result {
		let format = self.output.format();
		let ready = self.output.queued() > Duration::ZERO
			|| format.duration_of(self.held.len()) >= Self::PREBUFFER
			|| self
				.held_since
				.is_some_and(|since| since.elapsed() >= Self::PREBUFFER);
		if self.held.is_empty() || !ready {
			return Ok(());
		}
		let frame = AudioFrame::new(
			format,
			core::mem::take(&mut self.held),
			Instant::now(),
		);
		self.held_since = None;
		let accepted = self.output.write(&frame)?;
		if accepted < frame.samples.len() {
			warn!("`{}` is full, dropping audio", self.output.name());
		}
		Ok(())
	}

	/// Count what is heard from now, as a response begins playing.
	pub fn begin_response(&mut self) { self.mark = self.output.played(); }

	/// How much of the current response has played.
	pub fn heard(&self) -> Duration {
		self.output.played().saturating_sub(self.mark)
	}

	/// Drop everything queued at once, answering how much of the current
	/// response had played.
	///
	/// ## Errors
	///
	/// Errors when the decoder fails to reset.
	pub fn silence(&mut self) -> Result<Duration> {
		let heard = self.output.clear().saturating_sub(self.mark);
		self.mark = Duration::ZERO;
		self.held.clear();
		self.held_since = None;
		self.reorder.clear();
		self.decoder.reset()?;
		self.resampler.reset();
		heard.xok()
	}
}


#[cfg(all(test, feature = "ring"))]
mod test {
	use crate::prelude::*;

	fn packets(tone: &[f32]) -> Vec<OpusPacket> {
		OpusEncoder::new()
			.unwrap()
			.encode(&AudioFrame::new(
				AudioFormat::VOICE,
				tone.to_vec(),
				Instant::now(),
			))
			.unwrap()
	}

	#[beet_core::test]
	fn plays_reordered_and_lost_packets_in_order() {
		let tone = signal_ext::tone(300., 48_000, Duration::from_millis(400));
		let packets = packets(&tone);
		// what a decoder makes of them in order, the fifth lost
		let mut decoder = OpusDecoder::new().unwrap();
		let expected: Vec<f32> = packets
			.iter()
			.enumerate()
			.flat_map(|(seq, packet)| {
				decoder
					.decode((seq != 4).then_some(&packet.data[..]))
					.unwrap()
			})
			.collect();

		let (output, mut speaker) = AudioOutput::scripted(AudioFormat::VOICE);
		let mut playout = Playout::new(output).unwrap();
		// the third and fourth swapped, the fifth never arrives
		for seq in [
			0, 1, 3, 2, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19,
		] {
			playout
				.push(seq, packets[seq as usize].data.clone())
				.unwrap();
		}
		speaker.render(expected.len()).samples.xpect_eq(expected);
	}

	#[beet_core::test]
	fn holds_a_little_before_playing_into_an_empty_queue() {
		let tone = signal_ext::tone(300., 48_000, Duration::from_millis(100));
		let packets = packets(&tone);
		let (output, _speaker) = AudioOutput::scripted(AudioFormat::VOICE);
		let mut playout = Playout::new(output).unwrap();
		playout.push(0, packets[0].data.clone()).unwrap();
		// one packet alone would leave the device's first callback short
		playout.output().queued().xpect_eq(Duration::ZERO);
		playout.push(1, packets[1].data.clone()).unwrap();
		playout.output().queued().xpect_eq(Playout::PREBUFFER);
		// once playing, a packet goes straight through
		playout.push(2, packets[2].data.clone()).unwrap();
		playout
			.output()
			.queued()
			.xpect_eq(Playout::PREBUFFER + OpusPacket::DURATION);
	}

	#[beet_core::test]
	fn silence_drops_the_queue_and_answers_what_was_heard() {
		let tone = signal_ext::tone(300., 48_000, Duration::from_millis(400));
		let (output, mut speaker) = AudioOutput::scripted(AudioFormat::VOICE);
		let mut playout = Playout::new(output).unwrap();
		playout.begin_response();
		for (seq, packet) in packets(&tone).into_iter().enumerate() {
			playout.push(seq as u16, packet.data).unwrap();
		}
		speaker.render_for(Duration::from_millis(100));
		playout.heard().xpect_eq(Duration::from_millis(100));
		playout
			.silence()
			.unwrap()
			.xpect_eq(Duration::from_millis(100));
		playout.output().queued().xpect_eq(Duration::ZERO);
		signal_ext::rms(
			&speaker.render_for(Duration::from_millis(100)).samples,
		)
		.xpect_eq(0.);
	}
}
