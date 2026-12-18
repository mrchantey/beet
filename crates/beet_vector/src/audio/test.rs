//! Sound and cues authored in a document, baked, mixed down and played live.
use crate::prelude::*;
use crate::tween::test::*;
use beet_action::prelude::*;
use beet_av::prelude::*;
use beet_net::prelude::*;
use core::time::Duration;

/// The rate of a test clip, the mix down's own, so none is resampled.
const RATE: u32 = 48_000;

/// A mono clip at [`RATE`] holding `level` for `duration`, as a wav.
fn wav(level: f32, duration: Duration) -> Vec<u8> {
	let format = AudioFormat::new(RATE, 1);
	let samples = vec![level; format.frames_in(duration)];
	AudioClip::Pcm(AudioFrame::new(format, samples, Instant::now()))
		.into_wav()
		.unwrap()
		.bytes()
		.to_vec()
}

/// The cues of `words.vtt`.
const WORDS: &str = "WEBVTT

00:00:00.000 --> 00:00:00.200
Beet

00:00:00.200 --> 00:00:00.400
grows here
";

/// The cue of `late.vtt`, beginning after `words.vtt`'s first.
const LATE: &str = "WEBVTT

00:00:00.300 --> 00:00:00.450
later
";

/// The site of `document`, beside `loud.wav`, a full scale clip of 500ms,
/// `soft.wav`, one at half scale, `short.wav`, one of 250ms, `words.vtt`
/// and `late.vtt`.
async fn document(world: &mut World, document: &'static str) -> Entity {
	let store = BlobStore::temp();
	for (path, bytes) in [
		(fwd_path!("loud.wav"), wav(1., millis(500))),
		(fwd_path!("soft.wav"), wav(0.5, millis(500))),
		(fwd_path!("short.wav"), wav(1., millis(250))),
		(fwd_path!("words.vtt"), WORDS.as_bytes().to_vec()),
		(fwd_path!("late.vtt"), LATE.as_bytes().to_vec()),
	] {
		store.insert(&path, bytes).await.unwrap();
	}
	load(world, store, document).await
}

/// A document baked and mixed down.
async fn mixed(
	document_text: &'static str,
) -> (World, BakedTimeline, AudioFrame) {
	let mut world = world();
	let site = document(&mut world, document_text).await;
	let baked = bake(&mut world, site).await.unwrap();
	let mix = AudioMixer::of_timeline(&baked, &SampleTypes::of(&world))
		.unwrap()
		.mix_down();
	(world, baked, mix)
}

/// The mix's level at `time`.
fn level(mix: &AudioFrame, time: u64) -> f32 {
	mix.samples[mix.format.frames_in(millis(time))]
}

/// A clip plays for as long as it lasts, its gain and fades applied as it
/// is mixed down.
#[beet_core::test]
async fn bakes_a_clip_with_its_fades() {
	let (_, baked, mix) = mixed(
		r#"<PlayAudio src="loud.wav" gain=0.5 fade_in="100ms" fade_out="100ms" {RunOnReady}/>"#,
	)
	.await;
	baked.timeline().duration().xpect_eq(millis(500));
	mix.format.xpect_eq(AudioFormat::new(RATE, 1));
	mix.samples.len().xpect_eq(24_000);
	level(&mix, 0).xpect_close(0.);
	level(&mix, 50).xpect_close_within(0.25, 1e-2);
	level(&mix, 250).xpect_close(0.5);
	level(&mix, 450).xpect_close_within(0.25, 1e-2);
	mix.samples.last().unwrap().xpect_close_within(0., 1e-2);
}

/// Clips play in turn and together, and the mix down lasts as long as the
/// timeline, the silence after the last sound included.
#[beet_core::test]
async fn mixes_down_the_whole_timeline() {
	let (_, baked, mix) = mixed(
		r#"<rect bx:ref="leaf"/>
<Sequence {RunOnReady}>
	<PlayAudio src="loud.wav"/>
	<Parallel>
		<PlayAudio src="soft.wav" gain=0.5/>
		<PlayAudio src="soft.wav"/>
		<Tween field="@width" from="0" to="10" duration="1s" ease=EaseFunction::Linear {ActionOf($entity:leaf)}/>
	</Parallel>
</Sequence>"#,
	)
	.await;
	baked.timeline().duration().xpect_eq(millis(1500));
	mix.samples.len().xpect_eq(72_000);
	level(&mix, 250).xpect_close(1.);
	// a quarter and a half, mixed
	level(&mix, 750).xpect_close(0.75);
	level(&mix, 1250).xpect_eq(0.);
}

/// A clip cut short by a `Race` stops there, its fade out withdrawn, so the
/// timeline holds no change past the cut.
#[beet_core::test]
async fn a_race_cuts_a_clip_and_its_fade_out() {
	let (_, baked, mix) = mixed(
		r#"<rect bx:ref="leaf"/>
<Race {RunOnReady}>
	<PlayAudio src="loud.wav" fade_out="200ms"/>
	<Tween field="@width" from="0" to="10" duration="200ms" ease=EaseFunction::Linear {ActionOf($entity:leaf)}/>
</Race>"#,
	)
	.await;
	baked.timeline().duration().xpect_eq(millis(200));
	mix.samples.len().xpect_eq(9600);
	level(&mix, 199).xpect_close(1.);
	baked
		.timeline()
		.edits()
		.iter()
		.all(|(start, _)| *start <= millis(200))
		.xpect_true();
}

/// A clip cut during its fade in holds the gain it reached.
#[beet_core::test]
async fn a_cut_holds_a_fade_in_where_it_reached() {
	let (world, baked, mix) = mixed(
		r#"<rect bx:ref="leaf"/>
<Race {RunOnReady}>
	<PlayAudio src="loud.wav" fade_in="400ms"/>
	<Tween field="@width" from="0" to="10" duration="200ms" ease=EaseFunction::Linear {ActionOf($entity:leaf)}/>
</Race>"#,
	)
	.await;
	level(&mix, 100).xpect_close_within(0.25, 1e-2);
	let sampler = baked.sampler(&world).unwrap();
	let (gain, _) = sampler
		.tracks()
		.find(|(target, _)| target.to_string().ends_with("gain"))
		.unwrap();
	sampler
		.sample(millis(300))
		.unwrap()
		.read::<f32>(gain, &SampleTypes::of(&world))
		.unwrap()
		.unwrap()
		.xpect_close_within(0.5, 1e-2);
}

/// Cues read from WebVTT beside a clip are timed from each call of it, and
/// the timeline's cues round trip through WebVTT.
#[beet_core::test]
async fn cues_round_trip_through_a_bake() {
	let (_, baked, _) = mixed(
		r#"<Sequence {RunOnReady}>
	<PlayAudio src="loud.wav" {Cues{src:"words.vtt"}}/>
	<PlayAudio src="soft.wav" {Cues{src:"words.vtt"}}/>
</Sequence>"#,
	)
	.await;
	let cues = Cues::of_timeline(&baked);
	cues.cues
		.iter()
		.map(|cue| {
			(
				cue.start.as_millis(),
				cue.end.as_millis(),
				cue.text.as_str(),
			)
		})
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			(0, 200, "Beet"),
			(200, 400, "grows here"),
			(500, 700, "Beet"),
			(700, 900, "grows here"),
		]);
	Cues::parse_webvtt(&cues.to_webvtt())
		.unwrap()
		.xpect_eq(cues);
}

/// The text `baked` shows on the subtitle keyed `subs`, at each of `times`
/// in milliseconds.
#[cfg(feature = "player")]
fn subtitles(
	world: &World,
	baked: &BakedTimeline,
	times: &[u64],
) -> Vec<String> {
	let registry = world.resource::<AppTypeRegistry>().read();
	let text = world
		.resource::<DefIds>()
		.of(&registry, core::any::TypeId::of::<TextShape>())
		.unwrap()
		.xmap(SceneAddress::of_component)
		.with_place([EntityKey::parse("subs").unwrap()])
		.with_field(FieldPath::parse("text"));
	drop(registry);
	let sampler = baked.sampler(world).unwrap();
	let types = SampleTypes::of(world);
	times
		.iter()
		.map(|time| {
			sampler
				.sample(millis(*time))
				.unwrap()
				.read::<SmolStr>(&text, &types)
				.unwrap()
				.unwrap_or_default()
				.to_string()
		})
		.collect()
}

/// Subtitles show each cue as it runs, and nothing between.
#[cfg(feature = "player")]
#[beet_core::test]
async fn subtitles_show_the_cues_of_what_runs() {
	let (world, baked, _) = mixed(
		r#"<svg><Subtitles bx:ref="subs"/></svg>
<PlayAudio src="loud.wav" {(RunOnReady, Cues{src:"words.vtt"})}/>"#,
	)
	.await;
	subtitles(&world, &baked, &[100, 300, 450])
		.xpect_eq(["Beet", "grows here", ""].map(String::from).to_vec());
}

/// A captioned run ending clears its own words and leaves another's,
/// overlapping it on the same subtitle, to show.
#[cfg(feature = "player")]
#[beet_core::test]
async fn subtitles_keep_what_another_run_scheduled() {
	let (world, baked, _) = mixed(
		r#"<svg><Subtitles bx:ref="subs"/></svg>
<Parallel {RunOnReady}>
	<PlayAudio src="short.wav" {Cues{src:"words.vtt"}}/>
	<PlayAudio src="loud.wav" {Cues{src:"late.vtt"}}/>
</Parallel>"#,
	)
	.await;
	// the short run's second cue cut at its end, the long run's shown after
	subtitles(&world, &baked, &[100, 225, 275, 350, 475]).xpect_eq(
		["Beet", "grows here", "", "later", ""]
			.map(String::from)
			.to_vec(),
	);
}

/// A clip that is not a wav is refused as the document builds.
#[beet_core::test]
async fn refuses_what_is_not_a_wav() {
	let mut world = world();
	RaisedErrors::record(&mut world);
	let store = BlobStore::temp();
	store
		.insert(&fwd_path!("loud.mp3"), vec![0u8; 16])
		.await
		.unwrap();
	load(&mut world, store, r#"<PlayAudio src="loud.mp3"/>"#).await;
	RaisedErrors::take()
		.xfmt_debug()
		.xpect_contains("which beet_av does not decode");
}

/// A run plays on the speaker declared above it, heard whole behind a
/// cushion of silence, and a pause drops what the speaker has queued.
#[beet_core::test]
async fn plays_live_on_a_declared_speaker() {
	let mut world = world();
	let format = AudioFormat::new(1000, 1);
	let (output, mut speaker) = AudioOutput::scripted(format);
	let store = BlobStore::temp();
	let clip = AudioFrame::new(format, vec![1.; 100], Instant::now());
	store
		.insert(
			&fwd_path!("loud.wav"),
			AudioClip::Pcm(clip).into_wav().unwrap().bytes().to_vec(),
		)
		.await
		.unwrap();
	world.global_mut().insert((store, output.hold()));
	let root = world
		.spawn(PlayAudio::new(fwd_path!("loud.wav")).with_gain(0.5))
		.id();
	TemplatePending::settle_owned(&mut world).await;
	let ended = call(&mut world, root);
	step(&mut world, 10).await;
	ended.get().xpect_eq(Some(Outcome::PASS));
	let heard = speaker.render(400).samples;
	// the cushion, then the clip whole
	let first = heard.iter().position(|sample| *sample != 0.).unwrap();
	(first >= 50).xpect_true();
	// within the 16 bit wav the clip was stored as
	heard[first..first + 100]
		.iter()
		.all(|sample| (sample - 0.5).abs() < 1e-4)
		.xpect_true();
	heard[first + 100..]
		.iter()
		.all(|sample| *sample == 0.)
		.xpect_true();
	// played again then paused, the speaker is left with nothing queued
	let ended = call(&mut world, root);
	step(&mut world, 2).await;
	world.global_mut().get_mut::<RunClock>().unwrap().speed = 0.;
	step(&mut world, 2).await;
	time_ext::sleep(millis(20)).await;
	speaker
		.render(200)
		.samples
		.iter()
		.all(|sample| *sample == 0.)
		.xpect_true();
	ended.get().xpect_none();
}

/// A request accepting `media_type`.
#[cfg(feature = "ui")]
fn request(media_type: MediaType) -> RequestParts {
	Request::get("/garden")
		.with_header::<header::Accept>(vec![media_type])
		.parts()
		.clone()
}

/// A baked tree answers `audio/wav` with its mix down and `text/vtt` with
/// its cues, and a tree baked into no timeline refuses both with `406`.
#[cfg(feature = "ui")]
#[beet_core::test]
async fn answers_its_sound_and_words() {
	let mut world = world();
	let site = document(
		&mut world,
		r#"<PlayAudio src="soft.wav" {(RunOnReady, Cues{src:"words.vtt"})}/>"#,
	)
	.await;
	let baked = bake(&mut world, site).await.unwrap();
	world.entity_mut(site).insert(baked);
	let wav = DocRenderers::render(&mut world, site, &request(MediaType::Wav))
		.unwrap();
	let mix = AudioClip::Encoded(wav).into_pcm().unwrap();
	mix.samples.len().xpect_eq(24_000);
	mix.samples[100].xpect_close_within(0.5, 1e-4);
	let vtt = DocRenderers::render(&mut world, site, &request(MediaType::Vtt))
		.unwrap();
	vtt.media_type().xpect_eq(MediaType::Vtt);
	Cues::parse_webvtt(core::str::from_utf8(vtt.bytes()).unwrap())
		.unwrap()
		.xpect_eq(Cues::parse_webvtt(WORDS).unwrap());
	let bare = world.spawn(Element::new("p")).id();
	for media_type in [MediaType::Wav, MediaType::Vtt] {
		DocRenderers::render(&mut world, bare, &request(media_type))
			.unwrap_err()
			.xmap(HttpError::from)
			.status_code
			.xpect_eq(StatusCode::NOT_ACCEPTABLE);
	}
}
