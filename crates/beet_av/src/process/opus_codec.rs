//! [`OpusEncoder`] and [`OpusDecoder`], voice in 20 ms packets.
use crate::prelude::*;

/// Encodes 48 kHz mono voice into 20 ms Opus packets, tuned for speech.
pub struct OpusEncoder {
	inner: opus::Encoder,
	/// samples waiting on a whole packet
	pending: Vec<f32>,
	/// when the first pending sample was captured
	start: Option<Instant>,
}

/// Decodes 20 ms Opus packets into 48 kHz mono, concealing a lost one.
pub struct OpusDecoder {
	inner: opus::Decoder,
}

/// One encoded packet and when its first sample was captured.
#[derive(Debug, Clone, PartialEq)]
pub struct OpusPacket {
	/// The Opus payload.
	pub data: Vec<u8>,
	/// When its first sample was captured.
	pub start: Instant,
}

/// The largest packet Opus can make.
const MAX_PACKET: usize = 1275;

impl OpusPacket {
	/// Samples per packet, 20 ms at 48 kHz.
	pub const SAMPLES: usize = 960;
	/// How long one packet plays.
	pub const DURATION: Duration = Duration::from_millis(20);
}

impl OpusEncoder {
	/// An encoder for 48 kHz mono voice.
	///
	/// ## Errors
	///
	/// Errors when libopus refuses the configuration.
	pub fn new() -> Result<Self> {
		Self {
			inner: opus::Encoder::new(
				48_000,
				opus::Channels::Mono,
				opus::Application::Voip,
			)?,
			pending: Vec::with_capacity(OpusPacket::SAMPLES),
			start: None,
		}
		.xok()
	}

	/// Encode `frame`, 48 kHz mono, answering every whole packet it
	/// completes.
	///
	/// ## Errors
	///
	/// Errors when the frame is not 48 kHz mono, or encoding fails.
	pub fn encode(&mut self, frame: &AudioFrame) -> Result<Vec<OpusPacket>> {
		if frame.format != AudioFormat::VOICE {
			bevybail!("opus encodes 48 kHz mono, not {:?}", frame.format);
		}
		let mut packets = Vec::new();
		for (i, sample) in frame.samples.iter().enumerate() {
			if self.pending.is_empty() {
				self.start =
					Some(frame.start + frame.format.frames_duration(i));
			}
			self.pending.push(*sample);
			if self.pending.len() == OpusPacket::SAMPLES {
				let start = self.start.take().unwrap_or(frame.start);
				packets.push(OpusPacket {
					data: self.encode_pending()?,
					start,
				});
			}
		}
		Ok(packets)
	}

	/// One packet of silence, sent while the microphone is muted so a peer
	/// stays alive.
	///
	/// ## Errors
	///
	/// Errors when encoding fails.
	pub fn silence(&mut self, start: Instant) -> Result<OpusPacket> {
		let mut data = vec![0; MAX_PACKET];
		let len = self
			.inner
			.encode_float(&[0.; OpusPacket::SAMPLES], &mut data)?;
		data.truncate(len);
		OpusPacket { data, start }.xok()
	}

	/// Drop what is pending, as after a gap or a mute.
	pub fn reset(&mut self) {
		self.pending.clear();
		self.start = None;
	}

	fn encode_pending(&mut self) -> Result<Vec<u8>> {
		let mut data = vec![0; MAX_PACKET];
		let len = self.inner.encode_float(&self.pending, &mut data)?;
		data.truncate(len);
		self.pending.clear();
		data.xok()
	}
}

impl OpusDecoder {
	/// A decoder for 48 kHz mono voice.
	///
	/// ## Errors
	///
	/// Errors when libopus refuses the configuration.
	pub fn new() -> Result<Self> {
		Self {
			inner: opus::Decoder::new(48_000, opus::Channels::Mono)?,
		}
		.xok()
	}

	/// Decode one packet, or with `None` conceal a lost one from what came
	/// before it.
	///
	/// ## Errors
	///
	/// Errors when the packet is malformed.
	pub fn decode(&mut self, packet: Option<&[u8]>) -> Result<Vec<f32>> {
		// concealment fills exactly the buffer it is given, one packet's worth
		let capacity = match packet {
			Some(_) => OpusPacket::SAMPLES * 6,
			None => OpusPacket::SAMPLES,
		};
		let mut out = vec![0.; capacity];
		let len =
			self.inner
				.decode_float(packet.unwrap_or(&[]), &mut out, false)?;
		out.truncate(len);
		out.xok()
	}

	/// Forget what came before, so the next packet decodes fresh.
	///
	/// ## Errors
	///
	/// Errors when libopus fails to reset.
	pub fn reset(&mut self) -> Result {
		self.inner.reset_state()?;
		Ok(())
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[beet_core::test]
	fn a_tone_survives_encode_and_decode() {
		let tone = signal_ext::tone(440., 48_000, Duration::from_secs(1));
		let mut encoder = OpusEncoder::new().unwrap();
		let mut decoder = OpusDecoder::new().unwrap();
		let packets = encoder
			.encode(&AudioFrame::new(
				AudioFormat::VOICE,
				tone.clone(),
				Instant::now(),
			))
			.unwrap();
		packets.len().xpect_eq(50);
		let decoded: Vec<f32> = packets
			.iter()
			.flat_map(|packet| decoder.decode(Some(&packet.data)).unwrap())
			.collect();
		decoded.len().xpect_eq(tone.len());
		// within opus's own lookahead, a few milliseconds
		let (_, correlation) = signal_ext::correlate(&tone, &decoded, 960);
		correlation.xpect_greater_than(0.95);
	}

	#[beet_core::test]
	fn conceals_a_lost_packet() {
		let mut decoder = OpusDecoder::new().unwrap();
		decoder
			.decode(None)
			.unwrap()
			.len()
			.xpect_eq(OpusPacket::SAMPLES);
	}
}
