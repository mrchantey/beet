//! [`EchoCanceller`], what the microphone heard less what the speaker played.
use crate::prelude::*;
use sonora::AudioProcessing;
use sonora::StreamConfig;
use sonora::config::AdaptiveDigital;
use sonora::config::GainController2;

/// Echo cancellation (AEC3), noise suppression and gain control (AGC2) over
/// 48 kHz mono, by `sonora`, a port of WebRTC's audio processing.
///
/// The speaker's audio goes in as the reference ([`Self::render`]), the
/// microphone's comes out with the echo of that reference taken away
/// ([`Self::capture`]). The reference must be what actually played, at the
/// time it played, so it is fed from the output's rendered audio, never
/// from what was queued.
pub struct EchoCanceller {
	apm: AudioProcessing,
	/// capture waiting on a whole block
	capture: Vec<f32>,
	/// reference waiting on a whole block
	render: Vec<f32>,
}

/// Which stages an [`EchoCanceller`] runs beside its echo cancellation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EchoConfig {
	/// Suppress steady background noise.
	pub noise_suppression: bool,
	/// Even out the capture's level.
	pub gain_control: bool,
}

/// Samples per block, 10 ms at 48 kHz.
const BLOCK: usize = 480;

impl Default for EchoConfig {
	fn default() -> Self {
		Self {
			noise_suppression: true,
			gain_control: true,
		}
	}
}

impl EchoConfig {
	/// Echo cancellation alone.
	pub const ECHO_ONLY: Self = Self {
		noise_suppression: false,
		gain_control: false,
	};
}

impl EchoCanceller {
	/// A canceller running `config`'s stages.
	pub fn new(config: EchoConfig) -> Self {
		let apm = AudioProcessing::builder()
			.config(sonora::Config {
				echo_canceller: Some(default()),
				noise_suppression: config.noise_suppression.then(default),
				gain_controller2: config.gain_control.then(|| {
					GainController2 {
						adaptive_digital: Some(AdaptiveDigital::default()),
						..default()
					}
				}),
				..default()
			})
			.capture_config(StreamConfig::new(48_000, 1))
			.render_config(StreamConfig::new(48_000, 1))
			.build();
		Self {
			apm,
			capture: Vec::with_capacity(BLOCK),
			render: Vec::with_capacity(BLOCK),
		}
	}

	/// Feed what the speaker played, 48 kHz mono.
	///
	/// ## Errors
	///
	/// Errors when processing fails.
	pub fn render(&mut self, samples: &[f32]) -> Result {
		let mut out = [0.; BLOCK];
		for sample in samples {
			self.render.push(*sample);
			if self.render.len() == BLOCK {
				self.apm
					.process_render_f32(&[&self.render], &mut [&mut out])?;
				self.render.clear();
			}
		}
		Ok(())
	}

	/// What the microphone heard, 48 kHz mono, with the echo taken away,
	/// answering whatever whole blocks are ready.
	///
	/// ## Errors
	///
	/// Errors when processing fails.
	pub fn capture(&mut self, samples: &[f32]) -> Result<Vec<f32>> {
		let mut output = Vec::with_capacity(samples.len() + BLOCK);
		let mut out = [0.; BLOCK];
		for sample in samples {
			self.capture.push(*sample);
			if self.capture.len() == BLOCK {
				self.apm
					.process_capture_f32(&[&self.capture], &mut [&mut out])?;
				self.capture.clear();
				output.extend(out.iter().map(|sample| {
					if sample.is_finite() { *sample } else { 0. }
				}));
			}
		}
		Ok(output)
	}

	/// Hint how long the speaker's audio takes to reach the microphone,
	/// from being rendered to its echo being captured. The canceller
	/// estimates the delay itself, starting from this.
	///
	/// ## Errors
	///
	/// Errors when the delay is out of the canceller's range.
	pub fn set_delay(&mut self, delay: Duration) -> Result {
		self.apm
			.set_stream_delay_ms(delay.as_millis().min(500) as i32)?;
		Ok(())
	}
}


#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Speech-like audio: noise bursts with gaps, so the canceller sees
	/// both talk and silence.
	fn far_end(len: usize) -> Vec<f32> {
		signal_ext::noise(3, len)
			.into_iter()
			.enumerate()
			.map(|(i, sample)| if (i / 9600) % 3 == 2 { 0. } else { sample })
			.collect()
	}

	#[beet_core::test]
	fn attenuates_what_the_speaker_played() {
		let rate = 48_000;
		let played = far_end(rate * 8);
		// the microphone hears the speaker 40 ms late and quieter
		let delay = 1920;
		let mut heard = vec![0.; delay];
		heard.extend(played.iter().map(|sample| sample * 0.4));
		heard.truncate(played.len());

		let mut canceller = EchoCanceller::new(EchoConfig::ECHO_ONLY);
		canceller.set_delay(Duration::from_millis(40)).unwrap();
		let mut out = Vec::new();
		for (render, capture) in played.chunks(480).zip(heard.chunks(480)) {
			canceller.render(render).unwrap();
			out.extend(canceller.capture(capture).unwrap());
		}
		// once converged, the last three seconds
		let tail = rate * 3;
		let before = signal_ext::rms(&heard[heard.len() - tail..]);
		let after = signal_ext::rms(&out[out.len() - tail..]);
		signal_ext::decibels(after, before).xpect_less_than(-20.);
	}
}
