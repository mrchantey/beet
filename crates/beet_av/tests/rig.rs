//! Heard on the audio rig (`.agents/skills/audio-rig`): the native backend
//! and the whole pipeline on PipeWire devices of the rig's own, measured off
//! a probe holding the virtual microphone and the virtual speaker on one
//! clock. Each scenario loads the rig, so the suite is ignored by default and
//! run with `just test-av-rig`; its recordings and transcripts land in
//! `.agents/tmp/rig/`.
beet_core::test_main!();

use beet_av::prelude::*;
use beet_core::exports::futures_lite::future;
use beet_core::prelude::*;
use std::path::PathBuf;
use std::process::Command;

const MIC: &str = "beet-rig-mic";
const SPEAKER: &str = "beet-rig-speaker";
const PROBE: &str = "beet-rig-probe";
const SENTENCE: &str = "The quick brown fox jumps over the lazy dog, then naps in the warm afternoon sun.";

/// The scenarios share the rig's devices, so they run in turn.
#[ignore = "loads the audio rig's devices into PipeWire"]
#[beet_core::test(timeout_ms = 120_000)]
async fn heard_on_the_rig() {
	// each scenario logs what it measured
	PrettyTracing::default().init();
	a_tone_loops_back_as_itself().await;
	a_sentence_loops_back_as_itself().await;
	the_feedback_is_late_and_quieter().await;
}

/// A tone through the loopback, echo cancellation alone since noise
/// suppression fades a steady tone, comes back at its frequency and level.
async fn a_tone_loops_back_as_itself() {
	let _rig = Rig::up(&[]);
	let mut loopback = Loopback::new(
		AudioInput::open(MIC).await.unwrap(),
		AudioOutput::open(SPEAKER).await.unwrap(),
		EchoConfig::ECHO_ONLY,
	)
	.unwrap();
	let mut mic = AudioOutput::open(MIC).await.unwrap();
	let tone =
		signal_ext::tone(440., mic.format().rate, Duration::from_secs(2));
	let heard = Probe::during(Duration::from_secs(3), async {
		future::zip(
			loopback.run(Duration::from_secs(3)),
			Rig::play(&mut mic, tone),
		)
		.await
	})
	.await;
	heard.save("tone");
	info!(
		"tone: {:.1} Hz, {:+.1} dB, {:?} late",
		signal_ext::frequency(signal_ext::active(&heard.speaker), heard.rate),
		heard.speaker_gain(),
		heard.delay_by_onset()
	);

	// a dropout of even a few milliseconds reads a hertz or more low
	signal_ext::frequency(signal_ext::active(&heard.speaker), heard.rate)
		.xpect_close_within(440., 0.5);
	heard.speaker_gain().xpect_close_within(0., 1.5);
	let delay = heard.delay_by_onset();
	delay.xpect_greater_than(Duration::ZERO);
	delay.xpect_less_than(Duration::from_millis(150));
}

/// Speech through the full loopback comes back, by its transcript, as what
/// was said.
async fn a_sentence_loops_back_as_itself() {
	let _rig = Rig::up(&[]);
	let sentence = Rig::say(SENTENCE);
	let mut loopback = Loopback::new(
		AudioInput::open(MIC).await.unwrap(),
		AudioOutput::open(SPEAKER).await.unwrap(),
		EchoConfig::default(),
	)
	.unwrap();
	let mut mic = AudioOutput::open(MIC).await.unwrap();
	let length =
		AudioFormat::new(mic.format().rate, 1).frames_duration(sentence.len());
	let listen = length + Duration::from_secs(1);
	let heard = Probe::during(listen, async {
		future::zip(loopback.run(listen), Rig::play(&mut mic, sentence)).await
	})
	.await;
	let speaker = heard.save("sentence");

	let (lag, correlation) = heard.correlate();
	info!(
		"sentence: {:?} late, correlation {correlation:.3}",
		AudioFormat::new(heard.rate, 1).frames_duration(lag)
	);
	correlation.xpect_greater_than(0.4);
	AudioFormat::new(heard.rate, 1)
		.frames_duration(lag)
		.xpect_less_than(Duration::from_millis(150));
	Rig::transcribe(&speaker)
		.to_lowercase()
		.xpect_contains("the quick brown fox jumps over the lazy dog");
}

/// The rig's feedback plays the speaker into the microphone as late and as
/// quiet as it was asked.
async fn the_feedback_is_late_and_quieter() {
	let _rig = Rig::up(&["--feedback", "0.05", "0.25"]);
	let mut speaker = AudioOutput::open(SPEAKER).await.unwrap();
	let tone =
		signal_ext::tone(440., speaker.format().rate, Duration::from_secs(2));
	let heard = Probe::during(Duration::from_secs(3), async {
		Rig::play(&mut speaker, tone).await;
	})
	.await;
	heard.save("feedback");

	// a quarter is -12 dB, heard on the microphone this time
	(-heard.speaker_gain()).xpect_close_within(-12., 1.);
	// PipeWire's graph adds a quantum or so to the delay asked
	let delay = signal_ext::onset(&heard.mic).unwrap() as f32
		- signal_ext::onset(&heard.speaker).unwrap() as f32;
	info!(
		"feedback: {:+.1} dB, {:.1} ms late",
		-heard.speaker_gain(),
		delay * 1000. / heard.rate as f32
	);
	(delay * 1000. / heard.rate as f32).xpect_close_within(60., 15.);
}

/// The rig's devices, loaded for as long as this lives.
struct Rig;

impl Rig {
	/// Load the devices, `args` as `rig.sh up` takes them.
	fn up(args: &[&str]) -> Self {
		// a crashed run may have left its devices behind
		Self::run(&["down"]);
		Self::run(&[&["up"], args].concat());
		Self
	}

	fn script() -> PathBuf {
		fs_ext::workspace_root().join(".agents/skills/audio-rig/rig.sh")
	}

	/// Where the recordings and transcripts land.
	fn out_dir() -> PathBuf {
		let dir = fs_ext::workspace_root().join(".agents/tmp/rig");
		fs_ext::create_dir_all(&dir).unwrap();
		dir
	}

	fn run(args: &[&str]) {
		let status = Command::new(Self::script()).args(args).status().unwrap();
		assert!(status.success(), "`rig.sh {}` failed", args.join(" "));
	}

	/// Play mono `samples` on `output`, a moment after the listening began.
	async fn play(output: &mut AudioOutput, samples: Vec<f32>) {
		time_ext::sleep(Duration::from_millis(300)).await;
		let format = output.format();
		let frame = AudioFrame::new(format.mono(), samples, Instant::now())
			.into_channels(format.channels);
		output.play(&frame).await.unwrap();
	}

	/// `text` spoken by espeak-ng, 48 kHz mono.
	fn say(text: &str) -> Vec<f32> {
		let path = Self::out_dir().join("sentence.wav");
		Self::run(&["say", text, path.to_str().unwrap()]);
		let (rate, channels, samples) = Wav::read(&path);
		assert_eq!((rate, channels), (48_000, 1));
		samples
	}

	/// What faster-whisper heard in the wav at `path`.
	fn transcribe(path: &PathBuf) -> String {
		Self::run(&["transcribe", path.to_str().unwrap()]);
		fs_ext::read_to_string(path.with_extension("md"))
			.unwrap()
			.lines()
			.filter(|line| line.starts_with("**["))
			.collect::<Vec<_>>()
			.join(" ")
	}
}

impl Drop for Rig {
	fn drop(&mut self) { Self::run(&["down"]); }
}

/// What the probe heard: the microphone and the speaker on one clock.
struct Probe {
	rate: u32,
	mic: Vec<f32>,
	speaker: Vec<f32>,
}

impl Probe {
	/// Record the probe for `duration` while `play` runs.
	async fn during(duration: Duration, play: impl Future) -> Self {
		let mut probe = AudioInput::open(PROBE).await.unwrap();
		let format = probe.format();
		assert_eq!(format.channels, 2, "the probe is stereo");
		let record = async {
			let mut samples = Vec::new();
			let start = Instant::now();
			while start.elapsed() < duration {
				samples.extend(probe.next().await.unwrap().unwrap().samples);
			}
			samples
		};
		let (samples, _) = future::zip(record, play).await;
		Self {
			rate: format.rate,
			mic: samples.iter().step_by(2).copied().collect(),
			speaker: samples.iter().skip(1).step_by(2).copied().collect(),
		}
	}

	/// The speaker's level against the microphone's, in decibels.
	fn speaker_gain(&self) -> f32 {
		signal_ext::decibels(
			signal_ext::rms(signal_ext::active(&self.speaker)),
			signal_ext::rms(signal_ext::active(&self.mic)),
		)
	}

	/// How long after the microphone's onset the speaker's came.
	fn delay_by_onset(&self) -> Duration {
		let mic = signal_ext::onset(&self.mic).unwrap();
		let speaker = signal_ext::onset(&self.speaker).unwrap();
		AudioFormat::new(self.rate, 1)
			.frames_duration(speaker.saturating_sub(mic))
	}

	/// The lag and correlation of a second of the speaker against the
	/// microphone from its onset. A tone's repeats every period, speech's
	/// does not.
	fn correlate(&self) -> (usize, f32) {
		let onset = signal_ext::onset(&self.mic).unwrap();
		let window =
			&self.mic[onset..(onset + self.rate as usize).min(self.mic.len())];
		signal_ext::correlate(
			window,
			&self.speaker[onset..],
			self.rate as usize / 2,
		)
	}

	/// Keep both sides under `.agents/tmp/rig/`, answering the speaker's.
	fn save(&self, name: &str) -> PathBuf {
		let dir = Rig::out_dir();
		Wav::write(&dir.join(format!("{name}.mic.wav")), self.rate, &self.mic);
		let speaker = dir.join(format!("{name}.speaker.wav"));
		Wav::write(&speaker, self.rate, &self.speaker);
		speaker
	}
}

/// Mono wav files: 16 bit PCM or 32 bit float in, 32 bit float out.
struct Wav;

impl Wav {
	/// A wav's rate, channels and interleaved samples.
	fn read(path: &PathBuf) -> (u32, u16, Vec<f32>) {
		let bytes = fs_ext::read(path).unwrap();
		let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
		let u32_at = |i: usize| {
			u32::from_le_bytes([
				bytes[i],
				bytes[i + 1],
				bytes[i + 2],
				bytes[i + 3],
			])
		};
		assert_eq!(&bytes[0..4], b"RIFF");
		let (mut format, mut channels, mut rate, mut bits) = (0, 0, 0, 0);
		let mut offset = 12;
		while offset + 8 <= bytes.len() {
			let len = u32_at(offset + 4) as usize;
			let body = offset + 8;
			match &bytes[offset..offset + 4] {
				b"fmt " => {
					format = u16_at(body);
					channels = u16_at(body + 2);
					rate = u32_at(body + 4);
					bits = u16_at(body + 14);
					// extensible: the sub format's first two bytes
					if format == 0xFFFE {
						format = u16_at(body + 24);
					}
				}
				b"data" => {
					let data = &bytes[body..(body + len).min(bytes.len())];
					let samples = match (format, bits) {
						(1, 16) => data
							.chunks_exact(2)
							.map(|pair| {
								i16::from_le_bytes([pair[0], pair[1]]) as f32
									/ 32768.
							})
							.collect(),
						(3, 32) => data
							.chunks_exact(4)
							.map(|quad| {
								f32::from_le_bytes([
									quad[0], quad[1], quad[2], quad[3],
								])
							})
							.collect(),
						other => panic!("unsupported wav format {other:?}"),
					};
					return (rate, channels, samples);
				}
				_ => {}
			}
			offset = body + len + len % 2;
		}
		panic!("{} has no data", path.display());
	}

	/// Write mono `samples` at `rate`.
	fn write(path: &PathBuf, rate: u32, samples: &[f32]) {
		let data = samples.len() as u32 * 4;
		let mut bytes = Vec::with_capacity(44 + data as usize);
		bytes.extend(b"RIFF");
		bytes.extend((36 + data).to_le_bytes());
		bytes.extend(b"WAVEfmt ");
		bytes.extend(16u32.to_le_bytes());
		// float, mono, the rate, bytes per second, block align, bits
		bytes.extend(3u16.to_le_bytes());
		bytes.extend(1u16.to_le_bytes());
		bytes.extend(rate.to_le_bytes());
		bytes.extend((rate * 4).to_le_bytes());
		bytes.extend(4u16.to_le_bytes());
		bytes.extend(32u16.to_le_bytes());
		bytes.extend(b"data");
		bytes.extend(data.to_le_bytes());
		for sample in samples {
			bytes.extend(sample.to_le_bytes());
		}
		fs_ext::write(path, bytes).unwrap();
	}
}
