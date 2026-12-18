//! A timeline's sound heard on the audio rig (`.agents/skills/audio-rig`):
//! `<PlayAudio>` runs in this process, playing live on the rig's virtual
//! speaker through the live mixer, and the probe hears what played. Each
//! scenario loads the rig, and one calls a local Kokoro, so the suite is
//! ignored by default and run with `just test-vector-rig`; its recordings,
//! transcripts and the lines it derives land in `.agents/tmp/rig/`.
beet::test_main!();

use beet::prelude::*;

/// The rate each clip is written at.
const RATE: u32 = 48_000;

/// The lines spoken, each derived apart.
const LINES: [(&str, &str); 2] = [
	("first", "Beet grows here, in your own garden."),
	("second", "Every line was made on its own."),
];

/// The scenarios share the rig's devices, so they run in turn.
#[ignore = "loads the audio rig's devices, and calls Kokoro"]
#[beet::test(timeout_ms = 180_000)]
async fn played_on_the_rig() {
	PrettyTracing::default().init();
	a_timeline_plays_as_written().await;
	lines_made_apart_play_together().await;
}

/// Two tones in turn, the first faded in and out, are heard at their
/// pitches, for as long as they were written, faded as they were, and with
/// no dropout between the live mixer's writes.
async fn a_timeline_plays_as_written() {
	let _rig = AudioRig::up(&[]);
	let store = BlobStore::temp();
	for (path, pitch, millis) in [
		(fwd_path!("low.wav"), 440., 1000),
		(fwd_path!("high.wav"), 660., 500),
	] {
		let samples =
			signal_ext::tone(pitch, RATE, Duration::from_millis(millis));
		store.insert(&path, wav(samples)).await.unwrap();
	}
	let mut world = world(store).await;
	let root = world
		.spawn((Sequence::new(), children![
			PlayAudio::new(fwd_path!("low.wav"))
				.with_fade_in(Duration::from_millis(250))
				.with_fade_out(Duration::from_millis(250)),
			PlayAudio::new(fwd_path!("high.wav")),
		]))
		.id();
	TemplatePending::settle_owned(&mut world).await;
	let heard = Probe::during(Duration::from_secs(3), async {
		play(&mut world, root, Duration::from_millis(2500)).await;
	})
	.await;
	heard.save("vector-timeline");

	let rate = heard.rate;
	let at = |millis: u64| {
		AudioFormat::new(rate, 1).frames_in(Duration::from_millis(millis))
	};
	let active = signal_ext::active_range(&heard.speaker);
	let start = active.start;
	let sound = &heard.speaker[active.clone()];
	let lasted = Duration::from_secs_f32(sound.len() as f32 / rate as f32);
	let low = signal_ext::frequency(&sound[at(300)..at(700)], rate);
	let high = signal_ext::frequency(&sound[at(1100)..at(1400)], rate);
	// halfway through its fade in, half the level it holds
	let faded = signal_ext::rms(&sound[at(115)..at(135)])
		/ signal_ext::rms(&sound[at(400)..at(600)]);
	let dropout = longest_silence(sound, rate);
	info!(
		"timeline: lasted {lasted:?} from {:?}, {low:.2} Hz then {high:.2} Hz, \
		 faded to {faded:.2} halfway in, longest silence {dropout:?}",
		Duration::from_secs_f32(start as f32 / rate as f32),
	);

	lasted.xpect_greater_than(Duration::from_millis(1440));
	lasted.xpect_less_than(Duration::from_millis(1560));
	low.xpect_close_within(440., 1.);
	high.xpect_close_within(660., 1.);
	faded.xpect_close_within(0.5, 0.1);
	// the first tone's fade out ends in a few milliseconds of near silence,
	// the only quiet a dropout would add to
	dropout.xpect_less_than(Duration::from_millis(20));
}

/// Two lines Kokoro speaks apart, each derived as its own clip and cue,
/// play in turn as one passage, heard by their transcript, and the
/// recording is kept for an ear to judge that they sound natural together.
async fn lines_made_apart_play_together() {
	let _rig = AudioRig::up(&[]);
	let store = BlobStore::temp();
	derive_lines(&store).await;
	let mut world = world(store.clone()).await;
	let lines = LINES.map(|(name, _)| {
		(
			PlayAudio::new(line(name, "wav")),
			Cues::src(line(name, "vtt")),
		)
	});
	let [first, second] = lines;
	let root = world
		.spawn((Sequence::new(), children![first, second]))
		.id();
	TemplatePending::settle_owned(&mut world).await;
	let heard = Probe::during(Duration::from_secs(10), async {
		play(&mut world, root, Duration::from_secs(9)).await;
	})
	.await;
	let speaker = heard.save("vector-lines");
	let transcript = AudioRig::transcribe(&speaker).to_lowercase();
	info!("lines: heard {transcript:?}, kept in {}", speaker.display());

	transcript.clone().xpect_contains("beet grows here");
	transcript.xpect_contains("made on its own");
}

/// Each of [`LINES`] spoken by Kokoro through a `<SpeechDerivation/>` into
/// `lines/` in `store`, each cue ending where its clip's last sound does.
async fn derive_lines(store: &BlobStore) {
	let synth = OpenAiSpeechSynth::kokoro("am_michael");
	let mut world = (AsyncPlugin, RouterPlugin, VectorPlugin).into_world();
	let parent = world.spawn((store.clone(), synth)).id();
	// a cold Kokoro loads its model on its first line
	world
		.get::<SpeechSynth>(parent)
		.unwrap()
		.clone()
		.synthesize("warming up")
		.await
		.unwrap();
	for (name, text) in LINES {
		let declared = world
			.spawn((
				ChildOf(parent),
				SpeechDerivation::new(text, fwd_path!("lines"), name),
			))
			.flush();
		let ensured = store.clone();
		world
			.run_async_local_then(async move |world| {
				Derivation::ensure(&world, declared, &ensured).await
			})
			.await
			.unwrap()
			.xpect_eq(Freshness::Missing);
		let clip = AudioClip::Encoded(MediaBytes::new(
			MediaType::Wav,
			store.get(&line(name, "wav")).await.unwrap().to_vec(),
		))
		.into_pcm()
		.unwrap();
		let cues = store.get(&line(name, "vtt")).await.unwrap();
		let cues = Cues::parse_webvtt(str::from_utf8(&cues).unwrap()).unwrap();
		let duration = clip.duration();
		info!("line {name}: {duration:?}, its cue {:?}", cues.cues[0]);
		// a line ends in a little silence its cue leaves out
		cues.cues[0]
			.end
			.xpect_less_than(duration + Duration::from_millis(1));
		cues.cues[0].end.xpect_greater_than(
			duration.saturating_sub(Duration::from_secs(1)),
		);
		AudioRig::write_wav(
			&AudioRig::out_dir().join(format!("vector-line-{name}.wav")),
			clip.format.rate,
			&clip.into_mono().samples,
		);
	}
}

/// The file `lines/<name>.<extension>` a line is derived as.
fn line(name: &str, extension: &str) -> FwdPath {
	fwd_path!("lines")
		.try_join(format!("{name}.{extension}"))
		.unwrap()
}

/// A world playing timelines in real time, `store` and a speaker on the
/// rig's virtual speaker declared on its global entity, once the speaker
/// has opened.
async fn world(store: BlobStore) -> World {
	let mut world = (MinimalPlugins, VectorPlugin).into_world();
	world
		.global_mut()
		.insert((store, Speaker::new(AudioRig::SPEAKER)));
	while !world.global().contains::<HeldSpeaker>() {
		step(&mut world).await;
	}
	world
}

/// Calls `root` and plays the world in real time for `duration`.
async fn play(world: &mut World, root: Entity, duration: Duration) {
	world.commands().entity(root).call(
		(),
		OutHandler::<Outcome>::new(|_, result| {
			result?;
			Ok(())
		}),
	);
	let end = Instant::now() + duration;
	while Instant::now() < end {
		step(world).await;
	}
}

/// One update, its tasks let run, then a frame's rest.
async fn step(world: &mut World) {
	world.update_local();
	AsyncRunner::tick(world).await;
	time_ext::sleep(Duration::from_millis(10)).await;
}

/// `samples`, mono at [`RATE`], as a wav.
fn wav(samples: Vec<f32>) -> Vec<u8> {
	AudioClip::Pcm(AudioFrame::new(
		AudioFormat::new(RATE, 1),
		samples,
		Instant::now(),
	))
	.into_wav()
	.unwrap()
	.bytes()
	.to_vec()
}

/// The longest run of samples in `samples` below a hundredth of full scale.
fn longest_silence(samples: &[f32], rate: u32) -> Duration {
	let (mut longest, mut run) = (0, 0);
	for sample in samples {
		run = if sample.abs() < 0.01 { run + 1 } else { 0 };
		longest = longest.max(run);
	}
	Duration::from_secs_f32(longest as f32 / rate as f32)
}
