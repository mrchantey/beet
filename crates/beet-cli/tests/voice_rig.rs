//! Spoken threads heard on the audio rig (`.agents/skills/audio-rig`) against
//! the live provider: a thread runs in this process, its agent's native
//! realtime connection on the rig's virtual microphone and speaker, the
//! person's side spoken into the microphone by espeak-ng, and the probe hears
//! both. Each scenario loads the rig and calls the OpenAI Realtime API, so the
//! suite is ignored by default and run with `just test-voice-rig`; recordings,
//! transcripts and measurements land in `.agents/tmp/rig/voice/`.
beet::test_main!();

use beet::prelude::*;

/// The scenarios share the rig's devices, so they run in turn.
#[ignore = "loads the audio rig's devices, and calls the OpenAI Realtime API"]
#[beet::test(timeout_ms = 900_000)]
async fn spoken_on_the_rig() {
	PrettyTracing::default().init();
	turn_based_answers().await;
	semi_duplex_yields(Rig::Dry).await;
	full_duplex_yields(Rig::Dry).await;
	semi_duplex_yields(Rig::Feedback).await;
	full_duplex_yields(Rig::Feedback).await;
	a_cut_silences_at_once().await;
}

/// A spoken question in a turn based thread gets a spoken answer that answers
/// it, by its transcript and by what the speaker played.
async fn turn_based_answers() {
	let _rig = AudioRig::up(&[]);
	let mut call = SpokenCall::new(Shape::TurnBased).await;
	let heard = Probe::during(Duration::from_secs(30), async {
		call.start().await;
		call.say("turn_question", "What is the capital of France?")
			.await;
		call.pump_until(
			"the agent answered",
			Duration::from_secs(20),
			|posts| {
				posts.iter().any(|post| post.is_agent() && post.completed())
			},
		)
		.await;
		call.pump_for(Duration::from_secs(3)).await;
	})
	.await;
	let mut report = call.report("turn_based", &heard);
	let answered = report.answered_after(&heard);
	report.measure(format!(
		"answered {}ms after the question ended",
		answered.as_millis()
	));
	report.save();
	report.transcript.to_lowercase().xpect_contains("paris");
	report
		.posts
		.iter()
		.any(|post| {
			post.is_agent() && post.text.to_lowercase().contains("paris")
		})
		.xpect_true();
}

/// Speech over the agent's reply silences it: in a semi duplex thread by
/// beet's own interrupt, in a call by the provider's. With the speaker fed
/// back into the microphone, the agent neither hears nor interrupts itself.
async fn semi_duplex_yields(rig: Rig) {
	interrupts(Shape::SemiDuplex, rig).await;
}

/// [`semi_duplex_yields`] with the provider deciding.
async fn full_duplex_yields(rig: Rig) {
	interrupts(Shape::FullDuplex, rig).await;
}

/// Ask for a long reply, let it play, then speak over it: the speaker falls
/// silent and the reply closes as interrupted, and the person's posts hold
/// only what the person said, none of the agent's words heard back.
async fn interrupts(shape: Shape, rig: Rig) {
	let name = format!("{}_{}", shape.name(), rig.name());
	let _rig = AudioRig::up(rig.args());
	let mut call = SpokenCall::new(shape).await;
	let mut interjected = None;
	let heard = Probe::during(Duration::from_secs(60), async {
		call.start().await;
		call.say(
			&format!("{name}_question"),
			"Please tell me a long story about a lighthouse keeper and her cat.",
		)
		.await;
		// well into the reply, long enough that an echo of it would have
		// been heard as speech; its text runs ahead of its audio, so the
		// reply is timed by what has played
		call.pump_until("the agent began", Duration::from_secs(20), |posts| {
			posts.iter().any(|post| post.is_agent())
		})
		.await;
		call.pump_for(SpokenCall::PLAYED).await;
		call.posts()
			.iter()
			.any(|post| post.is_agent() && post.interrupted())
			.xpect_false();
		interjected = Some(Instant::now());
		call.say(
			&format!("{name}_interjection"),
			"Stop. That is enough, thank you.",
		)
		.await;
		call.pump_until(
			"the reply was cut short",
			Duration::from_secs(10),
			|posts| {
				posts
					.iter()
					.any(|post| post.is_agent() && post.interrupted())
			},
		)
		.await;
		call.pump_for(Duration::from_secs(6)).await;
	})
	.await;
	let mut report = call.report(&name, &heard);
	let silenced = report.silenced_after(&heard, interjected.unwrap()).unwrap();
	report.measure(format!(
		"silenced {}ms after speech over the reply began",
		silenced.as_millis()
	));
	report.measure(format!(
		"then silent for {}ms, until the next reply",
		report
			.quiet_for(&heard, interjected.unwrap() + silenced)
			.as_millis()
	));
	report.save();
	silenced.xpect_less_than(Duration::from_secs(2));
	// one reply, cut short by the person and never before, holding what
	// had played of it
	let reply = report.posts.iter().find(|post| post.is_agent()).unwrap();
	reply.interrupted().xpect_true();
	(reply.words() >= SaidPost::TOLD).xpect_true();
	report.only_the_person_said(&call.said);
}

/// A reply cut short with nobody speaking, as the stop control cuts it,
/// silences at once: the provider holds what it has yet to send, so the
/// speaker would play on for seconds were it only cancelled.
async fn a_cut_silences_at_once() {
	let _rig = AudioRig::up(&[]);
	let mut call = SpokenCall::new(Shape::SemiDuplex).await;
	let mut cut = None;
	let heard = Probe::during(Duration::from_secs(30), async {
		call.start().await;
		call.say(
			"cut_question",
			"Please tell me a long story about a lighthouse keeper and her cat.",
		)
		.await;
		call.pump_until("the agent began", Duration::from_secs(20), |posts| {
			posts.iter().any(|post| post.is_agent())
		})
		.await;
		call.pump_for(SpokenCall::PLAYED).await;
		cut = Some(Instant::now());
		let world = call.app.world_mut();
		let agent = world
			.query_filtered::<Entity, With<RealtimeStreamer>>()
			.single(world)
			.unwrap();
		world.trigger(InterruptTurn::new(agent));
		call.pump_for(Duration::from_secs(6)).await;
	})
	.await;
	let mut report = call.report("cut", &heard);
	let silenced = report.silenced_after(&heard, cut.unwrap()).unwrap();
	report.measure(format!(
		"silenced {}ms after the turn was cut",
		silenced.as_millis()
	));
	report.save();
	silenced.xpect_less_than(Duration::from_millis(200));
	report
		.posts
		.iter()
		.find(|post| post.is_agent())
		.unwrap()
		.interrupted()
		.xpect_true();
}

/// Whether the rig feeds its speaker back into its microphone, as an open
/// speaker would.
#[derive(Clone, Copy)]
enum Rig {
	Dry,
	/// 50 ms late at a quarter of the level.
	Feedback,
}

impl Rig {
	fn args(self) -> &'static [&'static str] {
		match self {
			Self::Dry => &[],
			Self::Feedback => &["--feedback", "0.05", "0.25"],
		}
	}

	fn name(self) -> &'static str {
		match self {
			Self::Dry => "dry",
			Self::Feedback => "feedback",
		}
	}
}

/// The three shapes, each a template naming nothing about voice but its
/// agent's `RealtimeStreamer`.
#[derive(Clone, Copy)]
enum Shape {
	TurnBased,
	SemiDuplex,
	FullDuplex,
}

impl Shape {
	fn name(self) -> &'static str {
		match self {
			Self::TurnBased => "turn_based",
			Self::SemiDuplex => "semi_duplex",
			Self::FullDuplex => "full_duplex",
		}
	}

	/// The thread, the person speaking first.
	fn template(self) -> String {
		let system = r#"<CreateActor name="System" kind="System"><CreatePost text="You are a voice assistant on a call. Keep every answer to one short sentence, unless asked for a story, then tell a long one."/></CreateActor>"#;
		let person = r#"<CreateActor name="Ann" kind="User" {UserInput}/>"#;
		let voice = format!(
			r#"RealtimeStreamer{{voice:"marin", microphone:"{}", speaker:"{}"{}}}"#,
			AudioRig::MIC,
			AudioRig::SPEAKER,
			match self {
				Self::FullDuplex => ", respond:Provider",
				_ => "",
			}
		);
		let agent = |spread: &str| {
			format!(
				r#"<CreateActor name="Coach" kind="Agent" {{(ModelStreamer{{provider:OpenAi}}, {voice}{spread})}}/>"#
			)
		};
		match self {
			Self::TurnBased => format!(
				r#"<RepeatTimes total_times=1 {{RunThread}}>
	<Thread {{(Sequence, MountThreadStore{{path:"calls"}})}}>
		{system}
		{person}
		{agent}
	</Thread>
</RepeatTimes>"#,
				agent = agent("")
			),
			Self::SemiDuplex => format!(
				r#"<RepeatTimes total_times=2 {{RunThread}}>
	<Thread {{(Sequence, MountThreadStore{{path:"calls"}})}}>
		{system}
		{person}
		{agent}
	</Thread>
</RepeatTimes>"#,
				agent = agent(", InterruptOnPost")
			),
			Self::FullDuplex => format!(
				r#"<RepeatTimes total_times=1 {{RunThread}}>
	<Thread {{(Race, MountThreadStore{{path:"calls"}})}}>
		{system}
		<Parallel>
			{person}
			{agent}
		</Parallel>
	</Thread>
</RepeatTimes>"#,
				agent = agent("")
			),
		}
	}
}

/// One spoken thread in this process, its agent on the rig's devices, and a
/// mouth speaking into the rig's microphone as the person.
struct SpokenCall {
	app: App,
	root: Entity,
	mouth: AudioOutput,
	said: Vec<String>,
}

/// A post of the call, as the records hold it.
#[derive(Debug, Clone)]
struct SaidPost {
	author: String,
	text: String,
	status: PostStatus,
}

impl SaidPost {
	/// The fewest words five seconds of a reply holds.
	const TOLD: usize = 8;

	fn is_agent(&self) -> bool { self.author == "coach" }
	fn is_person(&self) -> bool { self.author == "ann" }
	fn words(&self) -> usize { self.text.split_whitespace().count() }
	fn completed(&self) -> bool { self.status == PostStatus::Completed }
	fn interrupted(&self) -> bool { self.status == PostStatus::Interrupted }
}

/// What a scenario heard, kept under the rig's output.
struct CallReport {
	name: String,
	posts: Vec<SaidPost>,
	/// What the speaker played, transcribed.
	transcript: String,
	measurements: Vec<String>,
}

impl SpokenCall {
	/// How long a reply plays before the person speaks over it.
	const PLAYED: Duration = Duration::from_secs(5);

	/// The app holding `shape`'s thread over a store of its own.
	async fn new(shape: Shape) -> Self {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		let store = BlobStore::temp();
		let body = BsxParser::body(
			app.world(),
			&format!("<Router>{}</Router>", shape.template()),
		)
		.unwrap();
		let router = app.world_mut().spawn_template(body).unwrap().id();
		app.world_mut()
			.entity_mut(router)
			.insert((store.clone(), JsonTableStore::over(store).unwrap()));
		let root = app
			.world_mut()
			.query_filtered::<Entity, With<RunThread>>()
			.single(app.world())
			.unwrap();
		fs_ext::create_dir_all(AudioRig::out_dir().join("voice")).unwrap();
		Self {
			app,
			root,
			mouth: AudioOutput::open(AudioRig::MIC).await.unwrap(),
			said: Vec::new(),
		}
	}

	/// Start the thread with voice on, once the connection is open.
	async fn start(&mut self) {
		let root = self.root;
		self.app.world_mut().run_async(
			async move |world: AsyncWorld| -> Result {
				world
					.entity(root)
					.call::<Request, Outcome>(
						Request::get("chat").with_param("voice", "true"),
					)
					.await?;
				Ok(())
			},
		);
		// the call opening and the provider's session settling
		self.pump_for(Duration::from_secs(4)).await;
	}

	/// Speak `text` into the microphone as the person, keeping it as
	/// `name.wav`, and wait for it to play out.
	async fn say(&mut self, name: &str, text: &str) {
		self.said.push(text.into());
		let samples = AudioRig::say(&format!("voice/{name}"), text);
		let format = self.mouth.format();
		let frame = AudioFrame::new(format.mono(), samples, Instant::now())
			.into_channels(format.channels);
		let accepted = self.mouth.write(&frame).unwrap();
		assert_eq!(accepted, frame.samples.len(), "the mouth's ring is full");
		let length = format.duration_of(frame.samples.len());
		self.pump_for(length).await;
	}

	/// Update the app for `duration`, yielding so the probe records.
	async fn pump_for(&mut self, duration: Duration) {
		let start = Instant::now();
		while start.elapsed() < duration {
			self.app.update();
			time_ext::sleep(Duration::from_millis(2)).await;
		}
	}

	/// Update the app until the call's posts hold `what`, failing past
	/// `limit`.
	async fn pump_until(
		&mut self,
		what: &str,
		limit: Duration,
		holds: impl Fn(&[SaidPost]) -> bool,
	) {
		let start = Instant::now();
		while start.elapsed() < limit {
			if holds(&self.posts()) {
				return;
			}
			self.app.update();
			time_ext::sleep(Duration::from_millis(2)).await;
		}
		panic!("never {what}: {:#?}", self.posts());
	}

	/// The call's posts that are not logs.
	fn posts(&mut self) -> Vec<SaidPost> {
		let world = self.app.world_mut();
		let mut threads =
			world.query_filtered::<&ThreadRecords, With<Thread>>();
		threads
			.iter(world)
			.flat_map(|records| {
				records
					.content_posts()
					.map(|view| SaidPost {
						author: view.post.author().to_string(),
						text: view.post.to_string(),
						status: view.post.status(),
					})
					.collect::<Vec<_>>()
			})
			.collect()
	}

	/// What the call posted and the speaker played, its recordings kept.
	fn report(&mut self, name: &str, heard: &Probe) -> CallReport {
		let speaker = heard.save(&format!("voice/{name}"));
		CallReport {
			name: name.into(),
			posts: self.posts(),
			transcript: AudioRig::transcribe(&speaker),
			measurements: self
				.said
				.iter()
				.map(|text| format!("said: {text}"))
				.collect(),
		}
	}
}

impl CallReport {
	/// The speaker's level below which it is silent.
	const QUIET: f32 = 0.005;
	/// How long a silence ends a reply.
	const CUT: Duration = Duration::from_millis(1500);

	/// How long after `at`, when the person began speaking over the reply,
	/// the speaker fell silent and stayed so for [`Self::CUT`], longer than
	/// any pause between a reply's sentences.
	fn silenced_after(&self, heard: &Probe, at: Instant) -> Option<Duration> {
		let format = AudioFormat::new(heard.rate, 1);
		let from =
			format.frames_in(at.saturating_duration_since(heard.started));
		let window = format.frames_in(Duration::from_millis(20));
		let quiet = |start: usize| {
			heard.speaker[start..(start + window).min(heard.speaker.len())]
				.xmap(signal_ext::rms)
				< Self::QUIET
		};
		let hold = Self::CUT.as_millis() as usize / 20;
		(from..heard.speaker.len().saturating_sub(window * hold))
			.step_by(window)
			.find(|start| (0..hold).all(|index| quiet(start + index * window)))
			.map(|start| format.frames_duration(start - from))
	}

	/// How long after the person stopped speaking the speaker began.
	fn answered_after(&self, heard: &Probe) -> Duration {
		let threshold = |samples: &[f32]| signal_ext::peak(samples) * 0.1;
		let mic = threshold(&heard.mic);
		let ended = heard
			.mic
			.iter()
			.rposition(|sample| sample.abs() > mic)
			.unwrap();
		let speaker = threshold(&heard.speaker);
		let began = heard.speaker[ended..]
			.iter()
			.position(|sample| sample.abs() > speaker)
			.unwrap();
		AudioFormat::new(heard.rate, 1).frames_duration(began)
	}

	/// How long the speaker stayed silent from `at`.
	fn quiet_for(&self, heard: &Probe, at: Instant) -> Duration {
		let format = AudioFormat::new(heard.rate, 1);
		let from =
			format.frames_in(at.saturating_duration_since(heard.started));
		let window = format.frames_in(Duration::from_millis(20));
		heard.speaker[from.min(heard.speaker.len())..]
			.chunks(window)
			.take_while(|chunk| signal_ext::rms(chunk) < Self::QUIET)
			.count()
			.xmap(|windows| format.frames_duration(windows * window))
	}

	/// The person's posts hold what the person said and nothing else, by
	/// their words: an echo of the agent heard as speech would add words of
	/// its own. Voice detection may split one utterance into two posts, so
	/// the posts are read together.
	fn only_the_person_said(&self, said: &[String]) {
		let words = |text: &str| {
			text.split_whitespace()
				.map(|word| {
					word.trim_matches(|c: char| !c.is_alphanumeric())
						.to_lowercase()
				})
				.filter(|word| !word.is_empty())
				.collect::<Vec<_>>()
		};
		let said = words(&said.join(" "));
		let heard = self
			.posts
			.iter()
			.filter(|post| post.is_person())
			.flat_map(|post| words(&post.text))
			.collect::<Vec<_>>();
		info!("{}: said {said:?}, heard {heard:?}", self.name);
		let foreign = heard
			.iter()
			.filter(|word| !said.contains(word))
			.collect::<Vec<_>>();
		// a word or two a transcription mishears, never a sentence
		foreign.len().xpect_less_or_equal_to(2);
		(heard.len() <= said.len() + 2).xpect_true();
	}

	fn measure(&mut self, measurement: String) {
		info!("{}: {measurement}", self.name);
		self.measurements.push(measurement);
	}

	/// Keep the posts, the transcript and the measurements as
	/// `voice/<name>.report.md`.
	fn save(&self) {
		let mut out = format!("# {}\n\n## Measured\n\n", self.name);
		for measurement in &self.measurements {
			out.push_str(&format!("- {measurement}\n"));
		}
		out.push_str("\n## Posts\n\n");
		for post in &self.posts {
			out.push_str(&format!(
				"- {} ({:?}): {}\n",
				post.author, post.status, post.text
			));
		}
		out.push_str(&format!(
			"\n## The speaker, transcribed\n\n{}\n",
			self.transcript
		));
		info!("{out}");
		fs_ext::write(
			AudioRig::out_dir().join(format!("voice/{}.report.md", self.name)),
			out,
		)
		.unwrap();
	}
}
