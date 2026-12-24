//! Heard and seen on the audio rig (`.agents/skills/audio-rig`): speech through
//! `beet_av`'s seam and the perceive-act demo on the rig's own devices. Each scenario
//! loads the rig, so the suite is ignored by default and run with `just test-cli-rig`;
//! its recordings, stills and transcripts land in `.agents/tmp/rig/`.
beet::test_main!();

use beet::prelude::*;
use beet_core::exports::futures_lite::future;
use std::process::Command;
use std::process::Stdio;

const SENTENCE: &str =
	"A small robot rolls across the kitchen floor looking for crumbs.";

/// The scenarios share the rig's devices, so they run in turn.
#[ignore = "loads the audio rig's devices, and calls Kokoro and OpenAI"]
#[beet::test(timeout_ms = 300_000)]
async fn heard_on_the_rig() {
	PrettyTracing::default().init();
	kokoro_comes_back_as_itself().await;
	openai_hears_the_microphone().await;
	perceive_act_speaks_and_sees().await;
}

/// The synthesizer and recognizer `declaration` lands, ie an audio api provider.
fn declared<T: Clone + Component>(declaration: impl Bundle) -> T {
	let mut world = World::new();
	let entity = world.spawn(declaration).id();
	world.flush();
	world.get::<T>(entity).unwrap().clone()
}

/// A line synthesized by a local Kokoro and played on the rig's virtual speaker comes
/// back, by its transcript, as itself.
async fn kokoro_comes_back_as_itself() {
	let _rig = AudioRig::up(&[]);
	let synth = declared::<SpeechSynth>(ModelSpeechSynth::default());
	// a cold Kokoro loads its model on the first line, which would land after
	// the probe stops listening
	synth.synthesize("warming up").await.unwrap();
	let heard = Probe::during(Duration::from_secs(8), async {
		synth
			.speak_on(SENTENCE, Some(AudioRig::SPEAKER))
			.await
			.unwrap();
	})
	.await;
	let speaker = heard.save("kokoro");
	let transcript = AudioRig::transcribe(&speaker).to_lowercase();
	info!("kokoro: heard {transcript:?}");
	transcript.xpect_contains("robot rolls across the kitchen floor");
}

/// A sentence played into the rig's virtual microphone is recognized as itself by the
/// OpenAI audio api, a small paid call.
async fn openai_hears_the_microphone() {
	let _rig = AudioRig::up(&[]);
	let sentence = AudioRig::say("recognized", SENTENCE);
	let mut microphone = AudioInput::open(AudioRig::MIC).await.unwrap();
	let mut mouth = AudioOutput::open(AudioRig::MIC).await.unwrap();
	let format = microphone.format();
	let length = AudioFormat::new(48_000, 1).frames_duration(sentence.len());
	let listen = async {
		let mut samples = Vec::new();
		let started = Instant::now();
		while started.elapsed() < length + Duration::from_secs(1) {
			samples.extend(microphone.next().await.unwrap().unwrap().samples);
		}
		samples
	};
	let (samples, _) =
		future::zip(listen, AudioRig::play(&mut mouth, sentence)).await;
	let clip = AudioClip::Pcm(AudioFrame::new(format, samples, Instant::now()));
	let recognizer =
		declared::<SpeechRecognizer>(ModelSpeechRecognizer::default());
	let transcript = recognizer.transcribe(clip).await.unwrap().text;
	info!("openai: heard {transcript:?}");
	transcript
		.to_lowercase()
		.xpect_contains("robot rolls across the kitchen floor");
}

/// Perceive-act v1, its model mocked to say one line a cycle, speaks each line on the
/// rig's virtual speaker and, with the rig's virtual camera named, posts its stills.
async fn perceive_act_speaks_and_sees() {
	let _rig = AudioRig::up(&["--camera"]);
	let entry = PerceiveActRig::write();
	let heard = Probe::during(Duration::from_secs(40), async {
		let mut beet = Command::new(env!("CARGO_BIN_EXE_beet"))
			.arg(format!("--entry={}", entry.display()))
			.env("RUST_LOG", "info,beet_net=warn")
			.stdout(Stdio::null())
			.stderr(Stdio::from(
				fs_ext::create_file(
					AudioRig::out_dir().join("perceive_act.log"),
				)
				.unwrap(),
			))
			.spawn()
			.unwrap();
		time_ext::sleep(Duration::from_secs(38)).await;
		beet.kill().unwrap();
		beet.wait().unwrap();
	})
	.await;
	let speaker = heard.save("perceive_act");
	let log =
		fs_ext::read_to_string(AudioRig::out_dir().join("perceive_act.log"))
			.unwrap();
	// once the head binds, each cycle posts a still of the virtual camera, a
	// size no fixture has; before it, the agent's own handler plays them
	let fixtures = ReadDir::all(
		fs_ext::workspace_root().join(beet_extra::prelude::TakePhoto::FIXTURES),
	)
	.unwrap()
	.into_iter()
	.map(|path| format!("({}KB", fs_ext::read(path).unwrap().len() / 1024))
	.collect::<Vec<_>>();
	let stills = log
		.lines()
		.filter(|line| line.contains("photo captured"))
		.filter(|line| {
			!fixtures.iter().any(|size| line.contains(size.as_str()))
		})
		.count();
	info!("perceive-act: {stills} stills of the virtual camera posted");
	stills.xpect_greater_or_equal_to(2);
	let transcript = AudioRig::transcribe(&speaker).to_lowercase();
	info!("perceive-act: heard {transcript:?}");
	transcript.xpect_contains("crumbs");
}

/// The perceive-act v1 entry the rig runs: the shared agent with its model mocked, and
/// the in-process head on the rig's camera and speaker.
struct PerceiveActRig;

impl PerceiveActRig {
	/// `source` with `from` replaced by `to`, refusing a `from` it lacks, so a
	/// change to the shipped agent never silently lets it speak on the
	/// operator's own speaker.
	fn rewrite(source: &str, from: &str, to: &str) -> String {
		assert!(
			source.contains(from),
			"the perceive-act agent no longer holds `{from}`: update the rig's rewrite"
		);
		source.replace(from, to)
	}

	/// The line the mocked model says each cycle.
	const LINE: &str = "I smell crumbs under the table.";

	/// Write the entry and its agent under the rig's output, answering the entry,
	/// whose package root is the workspace four directories up.
	fn write() -> std::path::PathBuf {
		let dir = AudioRig::out_dir().join("perceive_act");
		fs_ext::create_dir_all(&dir).unwrap();
		let call = format!(
			r#"Call{{tool:"respond-multi-modal", arguments:{{image:"joy", say:"{}", drive:{{drive:{{linear:0, angular:0}}, duration:"100ms"}}}}}}"#,
			Self::LINE
		);
		// one call a cycle, more than the run lasts
		let script = vec![call; 20].join(", ");
		// the agent's own fallback speaks before the head binds, so it too is
		// pointed at the rig's speaker, never the default
		let agent = include_str!("../../../examples/perceive_act/agent.bsx")
			.xmap(|agent| {
				Self::rewrite(
					agent,
					"RobotStreamer{effort:ReasoningEffort::None}",
					&format!("MockPostStreamer{{script:[{script}]}}"),
				)
			})
			.xmap(|agent| {
				Self::rewrite(
					&agent,
					r#"<Route path="speak-text" {SpeakText}/>"#,
					&format!(
						r#"<Route path="speak-text" {{SpeakText{{speaker:"{}"}}}}/>"#,
						AudioRig::SPEAKER
					),
				)
			});
		fs_ext::write(dir.join("agent.bsx"), agent).unwrap();
		let entry = dir.join("main-rig.bsx");
		fs_ext::write(
			&entry,
			format!(
				r#"<Entity>
	<PackageRoot src="../../../.."/>
	<Instance document="agent.bsx"/>
	<MockHead url="ws://127.0.0.1:8338" camera="{camera}" speaker="{speaker}"/>
	<MockBody url="ws://127.0.0.1:8338"/>
</Entity>
"#,
				camera = AudioRig::CAMERA,
				speaker = AudioRig::SPEAKER,
			),
		)
		.unwrap();
		entry
	}
}
