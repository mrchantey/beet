//! Heard and seen on the audio rig (`.agents/skills/audio-rig`): the native
//! backend and the whole pipeline on PipeWire devices of the rig's own,
//! measured off a probe holding the virtual microphone and the virtual
//! speaker on one clock, and the native camera on the rig's virtual one. Each
//! scenario loads the rig, so the suite is ignored by default and run with
//! `just test-av-rig`; its recordings, stills and transcripts land in
//! `.agents/tmp/rig/`.
beet_core::test_main!();

use beet_av::prelude::*;
use beet_core::exports::futures_lite::future;
use beet_core::prelude::*;

const MIC: &str = AudioRig::MIC;
const SPEAKER: &str = AudioRig::SPEAKER;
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
	the_camera_sees_its_pattern().await;
}

/// A tone through the loopback, echo cancellation alone since noise
/// suppression fades a steady tone, comes back at its frequency and level.
async fn a_tone_loops_back_as_itself() {
	let _rig = AudioRig::up(&[]);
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
			AudioRig::play(&mut mic, tone),
		)
		.await
	})
	.await;
	heard.save("tone");
	// the tone's abrupt cut bends its last cycle through the canceller, so
	// its frequency is read inside its edges
	let active = signal_ext::active(&heard.speaker);
	let edge = heard.rate as usize / 100;
	let frequency =
		signal_ext::frequency(&active[edge..active.len() - edge], heard.rate);
	info!(
		"tone: {frequency:.2} Hz, {:+.1} dB, {:?} late",
		heard.speaker_gain(),
		heard.delay_by_onset()
	);

	// a dropout of even a few milliseconds reads a hertz or more low
	frequency.xpect_close_within(440., 0.5);
	heard.speaker_gain().xpect_close_within(0., 1.5);
	let delay = heard.delay_by_onset();
	delay.xpect_greater_than(Duration::ZERO);
	delay.xpect_less_than(Duration::from_millis(150));
}

/// Speech through the full loopback comes back, by its transcript, as what
/// was said.
async fn a_sentence_loops_back_as_itself() {
	let _rig = AudioRig::up(&[]);
	let sentence = AudioRig::say("sentence", SENTENCE);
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
		future::zip(loopback.run(listen), AudioRig::play(&mut mic, sentence))
			.await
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
	AudioRig::transcribe(&speaker)
		.to_lowercase()
		.xpect_contains("the quick brown fox jumps over the lazy dog");
}

/// The rig's feedback plays the speaker into the microphone as late and as
/// quiet as it was asked.
async fn the_feedback_is_late_and_quieter() {
	let _rig = AudioRig::up(&["--feedback", "0.05", "0.25"]);
	let mut speaker = AudioOutput::open(SPEAKER).await.unwrap();
	let tone =
		signal_ext::tone(440., speaker.format().rate, Duration::from_secs(2));
	let heard = Probe::during(Duration::from_secs(3), async {
		AudioRig::play(&mut speaker, tone).await;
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

/// The native camera's still of the virtual camera is the pattern it was
/// shown, cell by cell.
async fn the_camera_sees_its_pattern() {
	let _rig = AudioRig::up(&["--camera"]);
	let pattern = AudioRig::pattern().into_rgb8().unwrap();
	let mut camera = VideoInput::open(AudioRig::CAMERA).await.unwrap();
	let still = camera.still(default()).await.unwrap();
	fs_ext::write(
		AudioRig::out_dir().join("camera.jpg"),
		still.bytes().to_vec(),
	)
	.unwrap();
	let seen = VideoFrame::from_jpeg(still.bytes().to_vec(), Instant::now())
		.unwrap()
		.into_rgb8()
		.unwrap();
	(seen.format.width, seen.format.height)
		.xpect_eq((pattern.format.width, pattern.format.height));
	// the bars and the gradient, cell by cell, within what two jpeg encodes
	// and a yuyv round trip blur
	let (seen, shown) = (cells(&seen), cells(&pattern));
	let worst = seen
		.iter()
		.zip(&shown)
		.flat_map(|(seen, shown)| {
			(0..3).map(move |channel| (seen[channel] - shown[channel]).abs())
		})
		.fold(0f32, f32::max);
	info!("camera: worst cell off by {worst:.1} of 255");
	worst.xpect_less_than(24.);
}

/// The mean color of each cell of an 8 by 6 grid over `frame`.
fn cells(frame: &VideoFrame) -> Vec<[f32; 3]> {
	let (width, height) =
		(frame.format.width as usize, frame.format.height as usize);
	let mut cells = Vec::new();
	for row in 0..6 {
		for column in 0..8 {
			let mut sum = [0f32; 3];
			let mut count = 0.;
			for y in row * height / 6..(row + 1) * height / 6 {
				for x in column * width / 8..(column + 1) * width / 8 {
					let pixel = &frame.data[(y * width + x) * 3..][..3];
					for channel in 0..3 {
						sum[channel] += pixel[channel] as f32;
					}
					count += 1.;
				}
			}
			cells.push(sum.map(|total| total / count));
		}
	}
	cells
}
