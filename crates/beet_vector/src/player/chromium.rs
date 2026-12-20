//! A [`StaticPlayer`] played in headless Chromium: its files rendered as its
//! derivations render them, its page served over http, pressed, paused and
//! seeked as a person would, its picture held to its sound within the
//! bounds of the report's script, its captions drawn, its reduced motion
//! undone on play and its console clean.
//!
//! Smoketests needing chromedriver, run by `just test-browser`, the browser
//! with no audio output, so nothing reaches a speaker and the sound plays on
//! a timer of its own whatever the machine's devices are doing.
use crate::prelude::*;
use crate::tween::test::*;
use beet_av::prelude::*;
use beet_net::prelude::webdriver::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A dot growing over two seconds, a hum as long, captioned in two halves.
const GARDEN: &str = r##"<ShapeView size=[2, 2]>
	<CircleShape radius=0.2 bx:ref="dot"/>
</ShapeView>
<Tween field="CircleShape.radius" to=0.8 duration="2s"
	ease=EaseFunction::Linear {(RunOnReady, ActionOf($entity:dot))}/>
<PlayAudio src="hum.wav" {(RunOnReady, Cues{src:"words.vtt"})}/>"##;

/// The cues of the hum, one a second.
const WORDS: &str = "WEBVTT

00:00:00.000 --> 00:00:01.000
first

00:00:01.000 --> 00:00:02.000
second
";

/// The files a player of [`GARDEN`] plays, as its derivations write them:
/// the css form of its animated svg, its sound as Ogg Opus and its cues.
struct Files {
	svg: String,
	sound: MediaBytes,
	cues: String,
}

impl Files {
	/// [`GARDEN`] baked and rendered as each derivation renders it.
	async fn new() -> Self {
		let mut world = world();
		let store = BlobStore::temp();
		// a quiet 220 Hz hum, two seconds at 48 kHz
		let hum = (0..96_000)
			.map(|i| {
				(i as f32 / 48_000. * 220. * core::f32::consts::TAU).sin() * 0.2
			})
			.collect();
		let hum = AudioClip::Pcm(AudioFrame::new(
			AudioFormat::VOICE,
			hum,
			Instant::now(),
		))
		.into_wav()
		.unwrap();
		store
			.insert(&fwd_path!("hum.wav"), hum.bytes().to_vec())
			.await
			.unwrap();
		store.insert(&fwd_path!("words.vtt"), WORDS).await.unwrap();
		let site = load(&mut world, store, GARDEN).await;
		let baked = bake(&mut world, site).await.unwrap();
		world.entity_mut(site).insert(baked);
		let mut render = |media_type: MediaType| {
			let parts = Request::get("/")
				.with_header::<header::Accept>(vec![media_type])
				.with_param(
					SvgAnimationParams::KEY,
					SvgAnimation::Css.keyword(),
				)
				.parts()
				.clone();
			DocRenderers::render(&mut world, site, &parts).unwrap()
		};
		let svg = render(MediaType::Svg);
		let sound = render(MediaType::Ogg);
		let cues = render(MediaType::Vtt);
		Self {
			svg: String::from_utf8(svg.bytes().to_vec()).unwrap(),
			sound,
			cues: String::from_utf8(cues.bytes().to_vec()).unwrap(),
		}
	}

	/// The page the player `markup` of `garden.bsx` renders beside the svg.
	async fn page(&self, markup: &str) -> String {
		let mut world = world_ext::ui_app()
			.add_plugins(VectorPlugin)
			.world_mut()
			.xmap(core::mem::take);
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("assets/garden/garden.svg"), self.svg.clone())
			.await
			.unwrap();
		let body = BsxParser::body(&world, markup).unwrap();
		let root = world.spawn_template(body).unwrap().insert(store).id();
		AsyncRunner::settle_async_tasks(&mut world).await;
		let player = HtmlRenderer::new()
			.render(&mut RenderContext::new(
				&mut world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string();
		format!(
			"<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>\
			 svg{{display:block;width:400px;height:400px}}\
			 </style></head><body>{player}</body></html>"
		)
	}
}

/// The player of [`GARDEN`], showing its finished picture until played.
const PLAYER: &str =
	r#"<StaticPlayer src="garden.bsx" folder="assets/garden"/>"#;

/// The player of [`GARDEN`] showing its first frame until played.
const POSTED_AT_START: &str = r#"<StaticPlayer src="garden.bsx" folder="assets/garden" poster=PlayerPoster::Start/>"#;

/// A browser on the served player `markup` of [`GARDEN`], launched with
/// `args`, its console collected from the start. A test browser has no audio
/// output.
async fn served(
	args: &[&str],
	markup: &str,
) -> (PageHarness, Collector<ConsoleEntry>) {
	let files = Files::new().await;
	let page = files.page(markup).await;
	let Files { sound, cues, .. } = files;
	let args = args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>();
	let mut harness = PageHarness::serve_with_opts(
		(),
		exchange_ext::handler(move |cx| {
			match cx.input.path_string().as_str() {
				// seekable, as a static host serves it
				"/assets/garden/garden.ogg" => {
					Response::ok().with_media(sound).with_range(
						cx.input
							.headers()
							.get::<headers::Range>()
							.and_then(Result::ok),
					)
				}
				"/assets/garden/garden.vtt" => {
					Response::ok_body(cues, MediaType::Vtt)
				}
				_ => Response::ok_body(page, MediaType::Html),
			}
		}),
		NewSessionOptions::default().with_extra_args(args),
	)
	.await
	.unwrap();
	let console = harness.console().await.unwrap();
	harness.goto("/").await.unwrap();
	// the sound loaded, so its duration is known
	harness
		.evaluate(
			"new Promise(done => { const audio = document.querySelector('audio');\
			 audio.readyState > 2 ? done() : audio.addEventListener('canplaythrough', done, { once: true }) })",
		)
		.await
		.unwrap();
	(harness, console)
}

/// Evaluates `expression` on `harness`'s page, answering its number.
async fn number(harness: &PageHarness, expression: &str) -> f64 {
	harness
		.evaluate_value(expression)
		.await
		.unwrap()
		.as_f64()
		.unwrap()
}

/// The page's player parts, and `until(test)`, resolving on the first frame
/// `test` holds, so a scenario is timed by the page's own clocks rather
/// than by the round trips of the driver.
const PARTS: &str = "const audio = document.querySelector('audio');\
	const toggle = document.querySelector('button');\
	const seek = document.querySelector('input[type=range]');\
	const caption = document.querySelector('figcaption');\
	const shown = () => document.querySelector('svg').getAnimations({ subtree: true })[0].currentTime / 1000;\
	const until = test => new Promise(done => { const check = () => test() ? done() : requestAnimationFrame(check); check(); });\
	const frames = () => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done)));\
	const seekTo = seconds => { const seeked = new Promise(done => audio.addEventListener('seeked', done, { once: true }));\
		seek.value = seconds; seek.dispatchEvent(new Event('input')); return seeked; };";

/// Runs `scenario`, the body of an async function over [`PARTS`], from the
/// moment a person's press plays the sound, answering what it returns.
async fn on_play(harness: &PageHarness, scenario: &str) -> Value {
	harness
		.evaluate(&format!(
			"{{ {PARTS} window.scenario = new Promise(done => audio.addEventListener('play',\
			 () => (async () => {{ {scenario} }})().then(done), {{ once: true }})); }} 0"
		))
		.await
		.unwrap();
	harness.find("button").await.click().await.unwrap();
	harness.evaluate_value("window.scenario").await.unwrap()
}

/// Asserts the page logged no error or warning.
fn xpect_clean(console: &Collector<ConsoleEntry>) {
	console
		.drain()
		.into_iter()
		.filter(|entry| entry.is_warning() || entry.is_error())
		.map(|entry| entry.text)
		.collect::<Vec<_>>()
		.xpect_empty();
}

/// The player waits for a press, plays, pauses where it was and seeks, the
/// picture following the sound and the captions the cues.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn plays_pauses_and_seeks() {
	let (harness, console) = served(&[], POSTED_AT_START).await;
	// never on load, the picture at its start
	harness
		.evaluate_value(&format!(
			"(() => {{ {PARTS} return [audio.paused, shown() === 0]; }})()"
		))
		.await
		.unwrap()
		.xpect_eq(Value::List(vec![Value::Bool(true), Value::Bool(true)]));
	let seen = on_play(
		&harness,
		"await until(() => audio.currentTime >= 0.3);\
		 const playing = toggle.textContent;\
		 toggle.click();\
		 await frames();\
		 const paused = [toggle.textContent, audio.currentTime, Math.abs(shown() - audio.currentTime)];\
		 await seekTo(1.5);\
		 await frames();\
		 return [playing, paused, audio.currentTime, Math.abs(shown() - audio.currentTime), caption.textContent];",
	)
	.await;
	harness.kill().await.unwrap();
	let seen = seen.as_list().unwrap();
	seen[0].xpect_eq(Value::Str("Pause".into()));
	let paused = seen[1].as_list().unwrap();
	paused[0].xpect_eq(Value::Str("Play".into()));
	(paused[1].as_f64().unwrap() >= 0.3).xpect_true();
	// paused, the picture shows the time heard
	paused[2].as_f64().unwrap().xpect_less_than(0.001);
	// the slider seeks, into the second cue
	seen[2].as_f64().unwrap().xpect_close_within(1.5, 0.01);
	seen[3].as_f64().unwrap().xpect_less_than(0.001);
	seen[4].xpect_eq(Value::Str("second".into()));
	xpect_clean(&console);
}

/// While it plays the picture holds to the sound within 50ms from half a
/// second after a play, a resume or a seek, 150ms before that, and within
/// 1ms while paused.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn holds_to_the_sound() {
	let (harness, console) = served(&[], PLAYER).await;
	// each frame's offset, how long since the last play, resume or seek,
	// and whether it was paused, through a pause, a resume and a seek
	let offsets = on_play(
		&harness,
		"const offsets = [];\
		 let since = performance.now(), measuring = true;\
		 for (const name of ['play', 'seeked']) audio.addEventListener(name, () => since = performance.now());\
		 const measure = now => {\
		 	offsets.push([now - since, Math.abs(shown() - audio.currentTime), audio.paused]);\
		 	if (measuring) requestAnimationFrame(measure);\
		 };\
		 requestAnimationFrame(measure);\
		 await until(() => audio.currentTime >= 0.9);\
		 toggle.click();\
		 await new Promise(done => setTimeout(done, 200));\
		 toggle.click();\
		 const resumed = audio.currentTime;\
		 await until(() => audio.currentTime >= resumed + 0.3);\
		 await seekTo(0.2);\
		 await until(() => audio.currentTime >= 1.0);\
		 measuring = false;\
		 return offsets;",
	)
	.await;
	harness.kill().await.unwrap();
	let offsets = offsets.as_list().unwrap();
	(offsets.len() > 60).xpect_true();
	let strays = offsets
		.iter()
		.filter_map(|offset| {
			let offset = offset.as_list().unwrap();
			let since = offset[0].as_f64().unwrap();
			let off = offset[1].as_f64().unwrap();
			let paused = offset[2].as_bool().unwrap();
			let bound = match (paused, since >= 500.) {
				(true, _) => 0.001,
				(false, true) => 0.05,
				(false, false) => 0.15,
			};
			(off > bound)
				.then(|| format!("{off}s off at {since}ms, paused {paused}"))
		})
		.collect::<Vec<_>>();
	strays.xpect_empty();
	xpect_clean(&console);
}

/// Its poster, the finished picture, shows until play is pressed, which
/// plays from the start.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn shows_its_poster_until_played() {
	xpect_finished_until_played(served(&[], PLAYER).await).await;
}

/// With reduced motion the picture is its finished one until play is
/// pressed, whatever its poster, which undoes the file's own query so it
/// plays.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "smoketest: chromedriver"]
async fn plays_with_reduced_motion() {
	xpect_finished_until_played(
		served(&["--force-prefers-reduced-motion"], POSTED_AT_START).await,
	)
	.await;
}

/// Asserts the served player shows its finished picture, no animation
/// running, until a press plays it from its start.
async fn xpect_finished_until_played(
	(harness, console): (PageHarness, Collector<ConsoleEntry>),
) {
	let radius =
		"parseFloat(getComputedStyle(document.querySelector('circle')).r)";
	number(
		&harness,
		"document.querySelector('svg').getAnimations({ subtree: true }).length",
	)
	.await
	.xpect_eq(0.);
	let finished = number(&harness, radius).await;
	finished.xpect_close_within(0.8, 1e-3);
	let seen = on_play(
		&harness,
		&format!(
			"await until(() => audio.currentTime >= 0.5);\
			 toggle.click();\
			 await frames();\
			 return [Math.abs(shown() - audio.currentTime), {radius}];"
		),
	)
	.await;
	harness.kill().await.unwrap();
	let seen = seen.as_list().unwrap();
	seen[0].as_f64().unwrap().xpect_less_than(0.001);
	// part way, smaller than the finished dot
	(seen[1].as_f64().unwrap() < finished).xpect_true();
	xpect_clean(&console);
}
