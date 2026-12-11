//! [`AudioRig`], this workspace's virtual devices, and the [`Probe`] hearing
//! them.
use crate::prelude::*;
use beet_core::exports::futures_lite::future;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;

/// The audio rig's devices (`.agents/skills/audio-rig`), loaded for as long
/// as this lives: a virtual microphone, a virtual speaker, a probe hearing
/// both on one clock and, asked for, a virtual camera. Its script and its
/// recordings are the workspace holding this crate's, whichever crate's test
/// loads it, so a downstream crate depending on beet by path runs one too.
pub struct AudioRig;

/// What the probe heard: the microphone and the speaker on one clock.
pub struct Probe {
	/// The rate of both sides.
	pub rate: u32,
	/// When the first sample was captured, so an instant maps to a sample.
	pub started: Instant,
	/// What the virtual microphone heard.
	pub mic: Vec<f32>,
	/// What the virtual speaker played.
	pub speaker: Vec<f32>,
}

impl AudioRig {
	/// The virtual microphone: code plays into it as a person would speak,
	/// and opens it as an input.
	pub const MIC: &str = "beet-rig-mic";
	/// The virtual speaker code plays to.
	pub const SPEAKER: &str = "beet-rig-speaker";
	/// The stereo probe, the microphone left and the speaker right.
	pub const PROBE: &str = "beet-rig-probe";
	/// The virtual camera, a v4l2loopback device fed [`Self::pattern`].
	pub const CAMERA: &str = "beet-rig-camera";

	/// Load the devices, `args` as `rig.sh up` takes them, ie
	/// `["--feedback", "0.05", "0.25"]` or `["--camera"]`.
	pub fn up(args: &[&str]) -> Self {
		// a crashed run may have left its devices behind
		Self::run(&["down"]);
		Self::run(&[&["up"], args].concat());
		Self
	}

	/// The workspace holding this crate, its `.agents/` the rig's and its
	/// `secrets.toml` the credentials a rig test calls a provider with.
	pub fn workspace() -> PathBuf {
		Path::new(env!("CARGO_MANIFEST_DIR"))
			.ancestors()
			.nth(2)
			.unwrap()
			.to_path_buf()
	}

	fn script() -> PathBuf {
		Self::workspace().join(".agents/skills/audio-rig/rig.sh")
	}

	/// Where recordings, stills and transcripts land.
	pub fn out_dir() -> PathBuf {
		let dir = Self::workspace().join(".agents/tmp/rig");
		fs_ext::create_dir_all(&dir).unwrap();
		dir
	}

	/// Run `rig.sh` with `args`, panicking on failure: a rig test's setup.
	pub fn run(args: &[&str]) {
		let status = Command::new(Self::script()).args(args).status().unwrap();
		assert!(status.success(), "`rig.sh {}` failed", args.join(" "));
	}

	/// Play mono `samples` on `output`, a moment after the listening began.
	pub async fn play(output: &mut AudioOutput, samples: Vec<f32>) {
		time_ext::sleep(Duration::from_millis(300)).await;
		let format = output.format();
		let frame = AudioFrame::new(format.mono(), samples, Instant::now())
			.into_channels(format.channels);
		output.play(&frame).await.unwrap();
	}

	/// `text` spoken by espeak-ng, 48 kHz mono, kept as `name.wav`.
	pub fn say(name: &str, text: &str) -> Vec<f32> {
		let path = Self::out_dir().join(format!("{name}.wav"));
		Self::run(&["say", text, path.to_str().unwrap()]);
		let frame = Self::read_wav(&path);
		assert_eq!(frame.format, AudioFormat::new(48_000, 1));
		frame.samples
	}

	/// The test pattern the virtual camera shows, as `rig.sh pattern` renders
	/// it.
	pub fn pattern() -> VideoFrame {
		let path = Self::out_dir().join("pattern.jpg");
		Self::run(&["pattern", path.to_str().unwrap()]);
		VideoFrame::from_jpeg(fs_ext::read(&path).unwrap(), Instant::now())
			.unwrap()
	}

	/// What faster-whisper heard in the wav at `path`.
	pub fn transcribe(path: &PathBuf) -> String {
		Self::run(&["transcribe", path.to_str().unwrap()]);
		fs_ext::read_to_string(path.with_extension("md"))
			.unwrap()
			.lines()
			.filter(|line| line.starts_with("**["))
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// The wav at `path`.
	pub fn read_wav(path: &PathBuf) -> AudioFrame {
		AudioClip::Encoded(MediaBytes::new(
			MediaType::Wav,
			fs_ext::read(path).unwrap(),
		))
		.into_pcm()
		.unwrap()
	}

	/// Write mono `samples` at `rate` to `path`.
	pub fn write_wav(path: &PathBuf, rate: u32, samples: &[f32]) {
		let clip = AudioClip::Pcm(AudioFrame::new(
			AudioFormat::new(rate, 1),
			samples.to_vec(),
			Instant::now(),
		));
		fs_ext::write(path, clip.into_wav().unwrap().bytes().to_vec()).unwrap();
	}
}

impl Drop for AudioRig {
	fn drop(&mut self) { Self::run(&["down"]); }
}

impl Probe {
	/// Record the probe for `duration` while `play` runs.
	pub async fn during(duration: Duration, play: impl Future) -> Self {
		let mut probe = AudioInput::open(AudioRig::PROBE).await.unwrap();
		let format = probe.format();
		assert_eq!(format.channels, 2, "the probe is stereo");
		let record = async {
			let mut samples = Vec::new();
			let mut started = None;
			let start = Instant::now();
			while start.elapsed() < duration {
				let frame = probe.next().await.unwrap().unwrap();
				started.get_or_insert(frame.start);
				samples.extend(frame.samples);
			}
			(samples, started.unwrap_or(start))
		};
		let ((samples, started), _) = future::zip(record, play).await;
		Self {
			rate: format.rate,
			started,
			mic: samples.iter().step_by(2).copied().collect(),
			speaker: samples.iter().skip(1).step_by(2).copied().collect(),
		}
	}

	/// The speaker's level against the microphone's, in decibels.
	pub fn speaker_gain(&self) -> f32 {
		signal_ext::decibels(
			signal_ext::rms(signal_ext::active(&self.speaker)),
			signal_ext::rms(signal_ext::active(&self.mic)),
		)
	}

	/// How long after the microphone's onset the speaker's came.
	pub fn delay_by_onset(&self) -> Duration {
		let mic = signal_ext::onset(&self.mic).unwrap();
		let speaker = signal_ext::onset(&self.speaker).unwrap();
		AudioFormat::new(self.rate, 1)
			.frames_duration(speaker.saturating_sub(mic))
	}

	/// The lag and correlation of a second of the speaker against the
	/// microphone from its onset. A tone's repeats every period, speech's
	/// does not.
	pub fn correlate(&self) -> (usize, f32) {
		let onset = signal_ext::onset(&self.mic).unwrap();
		let window =
			&self.mic[onset..(onset + self.rate as usize).min(self.mic.len())];
		signal_ext::correlate(
			window,
			&self.speaker[onset..],
			self.rate as usize / 2,
		)
	}

	/// Keep both sides under [`AudioRig::out_dir`], answering the speaker's
	/// path.
	pub fn save(&self, name: &str) -> PathBuf {
		let dir = AudioRig::out_dir();
		AudioRig::write_wav(
			&dir.join(format!("{name}.mic.wav")),
			self.rate,
			&self.mic,
		);
		let speaker = dir.join(format!("{name}.speaker.wav"));
		AudioRig::write_wav(&speaker, self.rate, &self.speaker);
		speaker
	}
}
