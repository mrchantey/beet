//! [`AudioClip`], a finished piece of audio, and the [`Transcript`] a
//! recognizer hears in one.
use crate::prelude::*;

/// A finished piece of audio, as a synthesizer answers and a recognizer
/// hears: PCM samples with their rate and channels, or an encoded file whose
/// media type says what it is, ie a wav or an mp3.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioClip {
	/// Samples in their format.
	Pcm(AudioFrame),
	/// An encoded file.
	Encoded(MediaBytes),
}

/// What a recognizer heard in one utterance.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Transcript {
	/// The words, as written.
	pub text: String,
}

/// One step of a recognizer listening: a delta, the utterance so far while
/// it is spoken, replaced by the next, then the utterance's [`Transcript`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranscriptEvent {
	/// The utterance so far, replacing the last delta.
	Delta(String),
	/// The utterance, finished.
	Final(Transcript),
}

impl Transcript {
	/// A transcript of `text`.
	pub fn new(text: impl Into<String>) -> Self { Self { text: text.into() } }
}

impl AudioClip {
	/// A clip of signed 16 bit little endian PCM `bytes`, as an http speech
	/// api answers a `pcm` format.
	pub fn from_pcm16(format: AudioFormat, bytes: &[u8]) -> Self {
		let samples = bytes
			.chunks_exact(2)
			.map(|pair| i16::from_le_bytes([pair[0], pair[1]]) as f32 / 32768.)
			.collect();
		Self::Pcm(AudioFrame::new(format, samples, Instant::now()))
	}

	/// How long the clip plays for, where it is PCM.
	pub fn duration(&self) -> Option<Duration> {
		match self {
			Self::Pcm(frame) => Some(frame.duration()),
			Self::Encoded(_) => None,
		}
	}

	/// The clip as samples: PCM as it is, a wav decoded, and with the
	/// `opus` feature an Ogg Opus file decoded.
	///
	/// ## Errors
	///
	/// Errors on an encoded clip other than a 16 bit or float wav, or Ogg
	/// Opus with the `opus` feature, since this crate decodes no other
	/// format.
	pub fn into_pcm(self) -> Result<AudioFrame> {
		match self {
			Self::Pcm(frame) => frame.xok(),
			Self::Encoded(media) if media.media_type() == &MediaType::Wav => {
				wav::decode(media.bytes())
			}
			#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
			Self::Encoded(media) if media.media_type() == &MediaType::Ogg => {
				OggOpus::decode(media.bytes())
			}
			Self::Encoded(media) => bevybail!(
				"a {} clip is not decoded here: ask its synthesizer for pcm \
				 or a wav",
				media.media_type()
			),
		}
	}

	/// The clip as a wav file: PCM encoded as 16 bit samples, a wav as it is.
	///
	/// ## Errors
	///
	/// Errors on an encoded clip other than a wav.
	pub fn into_wav(self) -> Result<MediaBytes> {
		match self {
			Self::Pcm(frame) => {
				MediaBytes::new(MediaType::Wav, wav::encode(&frame)).xok()
			}
			Self::Encoded(media) if media.media_type() == &MediaType::Wav => {
				media.xok()
			}
			Self::Encoded(media) => bevybail!(
				"a {} clip is not encoded as a wav here",
				media.media_type()
			),
		}
	}

	/// The clip as an Ogg Opus file, the form a page's `<audio>` plays at
	/// about 4 KB a second: 48 kHz, in one channel, or two where the clip
	/// has more, an Ogg Opus clip as it is.
	///
	/// ## Errors
	///
	/// Errors as [`Self::into_format`] does, or when encoding fails.
	#[cfg(all(feature = "opus", not(target_arch = "wasm32")))]
	pub fn into_ogg_opus(self) -> Result<MediaBytes> {
		match self {
			Self::Encoded(media) if media.media_type() == &MediaType::Ogg => {
				media.xok()
			}
			clip => MediaBytes::new(
				MediaType::Ogg,
				OggOpus::encode(clip.into_pcm()?)?,
			)
			.xok(),
		}
	}

	/// The clip's samples in `format`, resampled (`resample`) and spread or
	/// mixed to its channels, ready for an [`AudioOutput`] of that format.
	///
	/// ## Errors
	///
	/// Errors as [`Self::into_pcm`] does, and when the rates differ and this
	/// build has no `resample` feature.
	pub fn into_format(self, format: AudioFormat) -> Result<AudioFrame> {
		let frame = self.into_pcm()?;
		if frame.format == format {
			return frame.xok();
		}
		let mono = frame.into_mono();
		let mono = if mono.format.rate == format.rate {
			mono
		} else {
			cfg_if! {
				if #[cfg(feature = "resample")] {
					let samples = Resampler::new(mono.format.rate, format.rate)?
						.process_whole(&mono.samples)?;
					AudioFrame::new(AudioFormat::new(format.rate, 1), samples, mono.start)
				} else {
					bevybail!(
						"a {} Hz clip plays at {} Hz through beet_av's \
						 `resample` feature, which this build lacks",
						mono.format.rate,
						format.rate
					)
				}
			}
		};
		mono.into_channels(format.channels).xok()
	}

	/// Play the clip through `output` and wait until it has been heard.
	///
	/// ## Errors
	///
	/// Errors as [`Self::into_format`] does, or when the device fails.
	pub async fn play(self, output: &mut AudioOutput) -> Result {
		let frame = self.into_format(output.format())?;
		output.play(&frame).await?;
		while output.queued() > Duration::ZERO {
			time_ext::sleep(Duration::from_millis(10)).await;
		}
		Ok(())
	}
}

/// The least of the wav format: a `RIFF` header, a `fmt ` chunk and a `data`
/// chunk, 16 bit or float samples.
mod wav {
	use crate::prelude::*;

	pub(super) fn encode(frame: &AudioFrame) -> Vec<u8> {
		let channels = frame.format.channels;
		let rate = frame.format.rate;
		let data_len = (frame.samples.len() * 2) as u32;
		let mut bytes = Vec::with_capacity(44 + data_len as usize);
		bytes.extend_from_slice(b"RIFF");
		bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
		bytes.extend_from_slice(b"WAVEfmt ");
		bytes.extend_from_slice(&16u32.to_le_bytes());
		// pcm
		bytes.extend_from_slice(&1u16.to_le_bytes());
		bytes.extend_from_slice(&channels.to_le_bytes());
		bytes.extend_from_slice(&rate.to_le_bytes());
		bytes.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
		bytes.extend_from_slice(&(channels * 2).to_le_bytes());
		bytes.extend_from_slice(&16u16.to_le_bytes());
		bytes.extend_from_slice(b"data");
		bytes.extend_from_slice(&data_len.to_le_bytes());
		for sample in &frame.samples {
			// rounded half away from zero, without std's `round`
			let scaled = sample.clamp(-1., 1.) * 32767.;
			let value = (scaled + 0.5f32.copysign(scaled)) as i16;
			bytes.extend_from_slice(&value.to_le_bytes());
		}
		bytes
	}

	/// A chunk's length is clamped to the bytes there are, since a server
	/// streaming a wav writes `u32::MAX` for the length it does not know.
	pub(super) fn decode(bytes: &[u8]) -> Result<AudioFrame> {
		if bytes.get(..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE")
		{
			bevybail!("not a wav: no RIFF WAVE header");
		}
		let mut offset = 12_usize;
		let mut format = None;
		while offset.saturating_add(8) <= bytes.len() {
			let id = &bytes[offset..offset + 4];
			let len = u32::from_le_bytes(
				bytes[offset + 4..offset + 8].try_into().unwrap(),
			) as usize;
			let start = offset + 8;
			let end = start.saturating_add(len).min(bytes.len());
			let body = &bytes[start..end];
			match id {
				b"fmt " if body.len() >= 16 => {
					let read16 = |offset: usize| {
						u16::from_le_bytes([body[offset], body[offset + 1]])
					};
					let tag = read16(0);
					let channels = read16(2);
					let rate =
						u32::from_le_bytes(body[4..8].try_into().unwrap());
					let bits = read16(14);
					format =
						Some((tag, AudioFormat::new(rate, channels), bits));
				}
				b"data" => {
					let Some((tag, format, bits)) = format else {
						bevybail!("a wav whose data comes before its format");
					};
					let samples = match (tag, bits) {
						// pcm, or the extensible tag over pcm
						(1 | 0xFFFE, 16) => body
							.chunks_exact(2)
							.map(|pair| {
								i16::from_le_bytes([pair[0], pair[1]]) as f32
									/ 32768.
							})
							.collect(),
						(3 | 0xFFFE, 32) => body
							.chunks_exact(4)
							.map(|quad| {
								f32::from_le_bytes(quad.try_into().unwrap())
							})
							.collect(),
						_ => bevybail!(
							"a wav of format {tag} at {bits} bits is not decoded \
							 here, only 16 bit pcm and 32 bit float"
						),
					};
					return AudioFrame::new(format, samples, Instant::now())
						.xok();
				}
				_ => {}
			}
			// chunks pad to an even length
			offset = start.saturating_add(len).saturating_add(len & 1);
		}
		bevybail!("a wav with no data chunk")
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::exports::futures_lite::future;

	#[beet_core::test]
	fn a_wav_round_trips() {
		let tone = signal_ext::tone(440., 16_000, Duration::from_millis(100));
		let clip = AudioClip::Pcm(AudioFrame::new(
			AudioFormat::new(16_000, 1),
			tone.clone(),
			Instant::now(),
		));
		let wav = clip.into_wav().unwrap();
		wav.media_type().clone().xpect_eq(MediaType::Wav);
		let frame = AudioClip::Encoded(wav).into_pcm().unwrap();
		frame.format.xpect_eq(AudioFormat::new(16_000, 1));
		frame.samples.len().xpect_eq(tone.len());
		signal_ext::frequency(&frame.samples, 16_000)
			.xpect_close_within(440., 2.);
	}

	/// A streamed wav names no length: `u32::MAX`, for the file and its data.
	#[beet_core::test]
	fn reads_a_streamed_wav() {
		let mut bytes = AudioClip::from_pcm16(AudioFormat::new(44_100, 1), &[
			0x00, 0x40, 0x00, 0xC0,
		])
		.into_wav()
		.unwrap()
		.bytes()
		.to_vec();
		bytes[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
		bytes[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
		let frame = AudioClip::Encoded(MediaBytes::new(MediaType::Wav, bytes))
			.into_pcm()
			.unwrap();
		frame.format.xpect_eq(AudioFormat::new(44_100, 1));
		frame.samples.len().xpect_eq(2);
	}

	#[beet_core::test]
	fn reads_pcm16() {
		let clip = AudioClip::from_pcm16(AudioFormat::new(24_000, 1), &[
			0x00, 0x40, 0x00, 0xC0,
		]);
		clip.into_pcm().unwrap().samples.xpect_eq(vec![0.5, -0.5]);
	}

	#[beet_core::test]
	fn refuses_an_mp3() {
		AudioClip::Encoded(MediaBytes::new(MediaType::Mp3, vec![0u8; 4]))
			.into_pcm()
			.xpect_err();
	}

	#[cfg(feature = "ring")]
	#[beet_core::test]
	async fn plays_through_an_output_in_its_format() {
		let (mut output, mut speaker) =
			AudioOutput::scripted(AudioFormat::new(48_000, 2));
		let clip = AudioClip::Pcm(AudioFrame::new(
			AudioFormat::new(48_000, 1),
			vec![0.25; 480],
			Instant::now(),
		));
		let (played, _) = future::zip(
			clip.play(&mut output),
			speaker.render_until_heard(960),
		)
		.await;
		played.unwrap();
		speaker.heard()[..960].to_vec().xpect_eq(vec![0.25; 960]);
	}
}
