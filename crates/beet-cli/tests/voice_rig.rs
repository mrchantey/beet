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
	let mut call = Call::new(Shape::TurnBased).await;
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
	let mut call = Call::new(shape).await;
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
	report.only_the_person_said(call.person.said());
}

/// A reply cut short with nobody speaking, as the stop control cuts it,
/// silences at once: the provider holds what it has yet to send, so the
/// speaker would play on for seconds were it only cancelled.
async fn a_cut_silences_at_once() {
	let _rig = AudioRig::up(&[]);
	let mut call = Call::new(Shape::SemiDuplex).await;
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
		let system = r#"<Participant role="System"><PostText text="You are a voice assistant on a call. Keep every answer to one short sentence, unless asked for a story, then tell a long one."/></Participant>"#;
		let person =
			r#"<Actor kind="Person" {DocMeta{title:"Ann"}} {UserInput}/>"#;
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
				r#"<Actor kind="Agent" {{DocMeta{{title:"Coach"}}}} {{(ModelStreamer{{provider:OpenAi}}, {voice}{spread})}}/>"#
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

/// One spoken thread of a [`Shape`] in this process, its agent on the rig's
/// devices, and the person's side of it.
struct Call {
	app: App,
	root: Entity,
	person: SpokenCall,
}

impl Call {
	/// The `App` holding `shape`'s thread over a store of its own.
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
			.insert(DocStore::new(TableDocStore::temp()));
		let kept = app
			.world_mut()
			.spawn((
				ChildOf(router),
				store.clone(),
				JsonTableStore::over(store).unwrap(),
			))
			.id();
		app.world_mut().spawn((ChildOf(router), DocFolder {
			path: fwd_path!("calls"),
			store: Some(kept),
			partition: DocPartition::Child,
			backup: Duration::ZERO,
			..default()
		}));
		let root = app
			.world_mut()
			.query_filtered::<Entity, With<RunThread>>()
			.single(app.world())
			.unwrap();
		Self {
			app,
			root,
			person: SpokenCall::new().await,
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

	async fn say(&mut self, name: &str, text: &str) {
		self.person.say(&mut self.app, name, text).await;
	}

	async fn pump_for(&mut self, duration: Duration) {
		SpokenCall::pump_for(&mut self.app, duration).await;
	}

	async fn pump_until(
		&mut self,
		what: &str,
		limit: Duration,
		holds: impl Fn(&[SaidPost]) -> bool,
	) {
		SpokenCall::pump_until(&mut self.app, what, limit, holds).await;
	}

	fn posts(&mut self) -> Vec<SaidPost> {
		SpokenCall::posts(self.app.world_mut())
	}

	fn report(&mut self, name: &str, heard: &Probe) -> CallReport {
		self.person.report(self.app.world_mut(), name, heard)
	}
}
