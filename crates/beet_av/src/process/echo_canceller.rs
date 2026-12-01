//! [`EchoCanceller`], what the microphone heard less what the speaker played.
use crate::prelude::*;
use sonora::AudioProcessing;
use sonora::StreamConfig;
use sonora::config::AdaptiveDigital;
use sonora::config::GainController2;
use sonora::config::TransparentModeType;

/// Echo cancellation (AEC3), noise suppression and gain control (AGC2) over
/// 48 kHz mono, by `sonora`, a port of WebRTC's audio processing.
///
/// The speaker's audio goes in as the reference ([`Self::render`]), the
/// microphone's comes out with the echo of that reference taken away
/// ([`Self::capture`]). The reference must be what actually played, at the
/// time it played, so it is fed from the output's rendered audio, never
/// from what was queued.
///
/// Two behaviors keep a person able to speak over the speaker, each found
/// on the audio rig:
///
/// - Where the microphone hears no echo at all, ie a headset, the
///   canceller detects it and suppresses nothing, by AEC3's HMM transparent
///   mode: its default, a counter, takes seconds to notice and meanwhile
///   swallows the first words spoken over the speaker.
/// - While the speaker plays, output far quieter than what it plays is what
///   the canceller left of its echo, and is held down by a gate after it: a
///   canceller still converging on a new echo path, ie as a call's first
///   reply begins, passes enough of it for a voice detector to hear the
///   speaker as speech. A person speaking over it is near its level, and
///   passes.
pub struct EchoCanceller {
	apm: AudioProcessing,
	gate: ResidualGate,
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
				echo_canceller: Some(sonora::config::EchoCanceller {
					transparent_mode: TransparentModeType::Hmm,
					..default()
				}),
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
			gate: default(),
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
				self.gate.render(&self.render);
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
				for sample in
					out.iter_mut().filter(|sample| !sample.is_finite())
				{
					*sample = 0.;
				}
				self.gate.apply(&mut out);
				output.extend_from_slice(&out);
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

/// Holds down what an [`EchoCanceller`] left of the speaker's echo: while
/// the speaker plays, a block of output far below its level is residual
/// echo, and a person speaking over it is near its level.
struct ResidualGate {
	/// The speaker's level over its newest blocks, as far back as an echo
	/// path reaches.
	played: [f32; ResidualGate::REACH],
	/// Where the next block's level goes.
	next: usize,
	/// The gain at the end of the last block.
	gain: f32,
}

impl ResidualGate {
	/// The blocks of the speaker's level kept, 200 ms, the longest echo
	/// path held down.
	const REACH: usize = 20;
	/// Output below this share of the speaker's level is residual echo,
	/// about 16 dB down: what a canceller leaves is 20 dB or more below it.
	const RATIO: f32 = 0.15;
	/// The speaker's level below which it plays nothing.
	const SILENT: f32 = 0.003;
	/// The gain residual echo is held at, 30 dB down.
	const HELD: f32 = 0.03;

	/// Note the level of a block the speaker played.
	fn render(&mut self, block: &[f32]) {
		self.played[self.next] = signal_ext::rms(block);
		self.next = (self.next + 1) % Self::REACH;
	}

	/// Hold `block` down if it is residual echo: at once, so no syllable is
	/// clipped as the gate opens, and over a few blocks as it closes, so it
	/// never clicks.
	fn apply(&mut self, block: &mut [f32]) {
		let played = self.played.iter().copied().fold(0., f32::max);
		let echo = played > Self::SILENT
			&& signal_ext::rms(block) < played * Self::RATIO;
		let start = self.gain;
		let end = match echo {
			true => (start * 0.5).max(Self::HELD),
			false => 1.,
		};
		let len = block.len() as f32;
		for (index, sample) in block.iter_mut().enumerate() {
			*sample *= start + (end - start) * index as f32 / len;
		}
		self.gain = end;
	}
}

impl Default for ResidualGate {
	fn default() -> Self {
		Self {
			played: [0.; Self::REACH],
			next: 0,
			gain: 1.,
		}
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

	/// With no echo at all, ie a headset, speech over the speaker passes
	/// from its first word, so a person can interrupt.
	#[beet_core::test]
	fn keeps_speech_over_a_speaker_it_cannot_hear() {
		let rate = 48_000;
		let played = far_end(rate * 8);
		// a burst of speech five seconds in, the speaker never heard
		let start = rate * 5;
		let speech = signal_ext::noise(7, rate / 2)
			.into_iter()
			.map(|sample| sample * 0.5)
			.collect::<Vec<_>>();
		let mut heard = vec![0.; played.len()];
		heard[start..start + speech.len()].copy_from_slice(&speech);

		let mut canceller = EchoCanceller::new(EchoConfig::ECHO_ONLY);
		canceller.set_delay(Duration::from_millis(40)).unwrap();
		let mut out = Vec::new();
		for (render, capture) in played.chunks(480).zip(heard.chunks(480)) {
			canceller.render(render).unwrap();
			out.extend(canceller.capture(capture).unwrap());
		}
		// its first 300 ms, past the canceller's 10 ms of latency
		let first = start + 480..start + 480 + rate * 3 / 10;
		signal_ext::decibels(
			signal_ext::rms(&out[first]),
			signal_ext::rms(&speech[..rate * 3 / 10]),
		)
		.xpect_greater_than(-6.);
	}

	/// While the speaker plays, what the canceller cannot take away but is
	/// far below the speaker is held down, and speech near its level passes.
	#[beet_core::test]
	fn holds_down_what_is_left_of_the_echo() {
		let rate = 48_000;
		let played = far_end(rate * 8)
			.into_iter()
			.map(|sample| sample * 0.6)
			.collect::<Vec<_>>();
		// a residual the canceller cannot model, 24 dB below the speaker
		// while it plays, then speech near its level five seconds in
		let mut heard = signal_ext::noise(5, played.len())
			.into_iter()
			.zip(&played)
			.map(|(sample, played)| match *played == 0. {
				true => 0.,
				false => sample * 0.02,
			})
			.collect::<Vec<_>>();
		let start = rate * 5;
		for (index, sample) in
			signal_ext::noise(7, rate / 2).into_iter().enumerate()
		{
			heard[start + index] = sample * 0.5;
		}
		let mut canceller = EchoCanceller::new(EchoConfig::ECHO_ONLY);
		let mut out = Vec::new();
		for (render, capture) in played.chunks(480).zip(heard.chunks(480)) {
			canceller.render(render).unwrap();
			out.extend(canceller.capture(capture).unwrap());
		}
		// the first burst, the canceller still converging
		let residual = rate / 10..rate / 10 + rate / 10;
		signal_ext::decibels(
			signal_ext::rms(&out[residual.clone()]),
			signal_ext::rms(&heard[residual]),
		)
		.xpect_less_than(-20.);
		let speech = start + 480..start + rate * 3 / 10;
		signal_ext::decibels(
			signal_ext::rms(&out[speech.clone()]),
			signal_ext::rms(&heard[speech]),
		)
		.xpect_greater_than(-6.);
	}
}
