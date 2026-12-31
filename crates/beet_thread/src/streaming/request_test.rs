//! Entering a window and building the requests its agents' models read,
//! shared by the tests.
use crate::prelude::*;
use async_openai::types::chat::CreateChatCompletionRequest;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The documents of `store` compiled and linked as one package, for the
/// root of a tree a test builds by hand.
pub(crate) async fn link(
	app: &mut App,
	store: &BlobStore,
) -> beet_scene::prelude::LinkedPackage {
	let store = store.clone();
	app.world_mut()
		.run_async_local_then(async move |world| {
			beet_scene::prelude::LinkedPackage::compile_documents(
				&world, &store,
			)
			.await
		})
		.await
		.unwrap()
}

/// A model at no address, for building requests.
pub(crate) fn model() -> ModelDef {
	ModelDef {
		provider_slug: "provider".into(),
		model_slug: "model".into(),
		url: "http://localhost".into(),
		auth: None,
		auth_scheme: default(),
	}
}

/// Enter the window `window` with a plain request, as an entry would.
pub(crate) async fn enter(app: &mut App, window: Entity) {
	app.world_mut()
		.run_async_local_then(async move |world: AsyncWorld| -> Result {
			Thread::enter(
				world.clone(),
				window,
				ThreadEntry::parse(Request::get("chat").parts().clone())?,
			)
			.await
		})
		.await
		.unwrap();
}

/// The behavior entity acting as `actor`.
pub(crate) fn actor_entity(app: &mut App, actor: &ActorId) -> Entity {
	app.world_mut()
		.query::<(Entity, &ActorRef)>()
		.iter(app.world())
		.find(|(_, actor_ref)| &actor_ref.0 == actor)
		.unwrap()
		.0
}

/// The request `streamer` builds for the agent at `agent`.
pub(crate) async fn responses_request(
	app: &mut App,
	agent: Entity,
	streamer: O11sStreamer,
) -> o11s::RequestBody {
	app.world_mut()
		.run_async_local_then(async move |world: AsyncWorld| {
			streamer.build_request(world.entity(agent)).await
		})
		.await
		.unwrap()
		.0
}

/// The request the completions protocol builds for the agent at `agent`.
pub(crate) async fn completions_request(
	app: &mut App,
	agent: Entity,
) -> CreateChatCompletionRequest {
	app.world_mut()
		.run_async_local_then(async move |world: AsyncWorld| {
			CompletionsStreamer::new(model())
				.build_request(world.entity(agent))
				.await
		})
		.await
		.unwrap()
		.0
}

/// The open responses request, then the completions one, the agent at
/// `agent` builds, as json.
pub(crate) async fn requests(app: &mut App, agent: Entity) -> [Value; 2] {
	let responses =
		responses_request(app, agent, O11sStreamer::new(model())).await;
	let completions = completions_request(app, agent).await;
	[
		Value::from_serde(&responses).unwrap(),
		Value::from_serde(&completions).unwrap(),
	]
}

/// The messages request `streamer` builds for the agent at `agent`.
pub(crate) async fn messages_request(
	app: &mut App,
	agent: Entity,
	streamer: MessagesStreamer,
) -> Value {
	app.world_mut()
		.run_async_local_then(async move |world: AsyncWorld| {
			streamer.build_request(world.entity(agent)).await
		})
		.await
		.unwrap()
		.body
}

/// Every content a post may hold, as each protocol sends it to an agent: the
/// words a model reads never follow from how a post is kept.
#[beet_core::test]
async fn every_content_as_each_protocol_sends_it() {
	const COACH: ActorId = actor_id!("coach");
	const HELPER: ActorId = actor_id!("helper");
	const ANN: ActorId = actor_id!("ann");
	let mut app = App::new();
	app.add_plugins(MinimalPlugins)
		.install_types::<ThreadPlugin>();
	// a cast, and what it is told
	let window = beet_scene::prelude::BsxParser::spawn(
		app.world_mut(),
		r#"
<Thread>
	<Participant role="System"/>
	<Actor kind="Person" {DocMeta{title:"Ann"}}/>
	<Actor kind="Agent" {DocMeta{title:"Helper"}}/>
	<Actor kind="Agent" {DocMeta{title:"Coach"}} {MockPostStreamer}/>
</Thread>
"#,
	)
	.unwrap();
	app.update();
	ThreadRecords::reduce_now(app.world_mut());
	let agent = actor_entity(&mut app, &COACH);
	let thread = app.world().get::<Thread>(window).unwrap().id();

	// a minute apart in 2030, after the seed
	let mut minute = 0;
	let mut post = |app: &mut App, post: LoadedPost| -> PostId {
		minute += 1;
		let id = PostId::from(Tid::from_parts(
			1_900_000_000_000_000 + minute * 60_000_000,
			0,
		));
		app.world_mut()
			.get_mut::<ThreadRecords>(window)
			.unwrap()
			.upsert_post(post.with_id(id));
		id
	};
	use PostStatus::*;
	let text = |author, text: &str, status| {
		AgentPost::new_text(author, thread, text, status)
	};
	let png = || {
		(
			MediaBytes::new(MediaType::Png, vec![1, 2, 3]),
			Some("cat".to_string()),
		)
	};

	// what a person says, told first how to be answered
	post(&mut app, text(actor_id!("system"), "Be brief.", Completed));
	let hello = post(&mut app, text(ANN, "hello <post>", Completed));
	post(
		&mut app,
		LoadedPost::new_log(ANN, thread, &SessionOpened::default()).unwrap(),
	);
	for (media_type, url) in [
		(MediaType::Png, "https://example.com/cat.png"),
		(MediaType::Pdf, "https://example.com/cat.pdf"),
	] {
		post(
			&mut app,
			AgentPost::new_link(ANN, thread, url, media_type, None, Completed),
		);
	}
	for (media_type, bytes) in [
		(MediaType::Png, b"png"),
		(MediaType::Pdf, b"pdf"),
		(MediaType::Text, b"txt"),
	] {
		post(
			&mut app,
			AgentPost::new_attachment(
				ANN,
				thread,
				media_type,
				bytes.to_vec(),
				Some("file".into()),
				Completed,
			),
		);
	}
	// what an agent says of its own accord, then its tools, one of them failing
	for said in [
		AgentPost::new_reasoning(COACH, thread, "hmm", Completed),
		AgentPost::new_reasoning_summary(COACH, thread, "thought", Completed),
		text(COACH, "well,", Interrupted),
		AgentPost::new_refusal(COACH, thread, "no", Completed),
		AgentPost::new_error(COACH, thread, "it broke", Completed),
	] {
		post(&mut app, said);
	}
	for (author, call_id) in [(COACH, "c1"), (COACH, "c2"), (HELPER, "c3")] {
		let call = post(
			&mut app,
			AgentPost::new_function_call(
				author.clone(),
				thread,
				"look",
				call_id,
				r#"{"at":"cat"}"#,
				Completed,
			),
		);
		let output = AgentPost::new_function_call_output(
			author, thread, call, call_id, "a cat", Completed,
		);
		post(&mut app, match call_id {
			"c2" => output.with_failed(),
			_ => output.with_files([png()]),
		});
	}
	// a reply, what was changed, and logs no model reads
	post(
		&mut app,
		text(HELPER, "hi Ann", Completed).with_subject(hello),
	);
	let choice = Choice {
		question: "which?".into(),
		..default()
	};
	let changed = ModelChanged {
		from: "large".into(),
		to: "small".into(),
		..default()
	};
	for log in [
		LoadedPost::new_log(COACH, thread, &choice),
		LoadedPost::new_log(COACH, thread, &changed),
		LoadedPost::new_log(ANN, thread, &VoiceOpened::default()),
		LoadedPost::new_log(ANN, thread, &VoiceClosed::default()),
		LoadedPost::new_log(COACH, thread, &VoiceReconnecting::default()),
		LoadedPost::new_log(ANN, thread, &PostDeleted::default())
			.map(|log| log.with_subject(hello)),
	] {
		post(&mut app, log.unwrap());
	}
	post(&mut app, text(ANN, "and now?", Completed));

	let [responses, completions] = requests(&mut app, agent).await;
	let messages =
		messages_request(&mut app, agent, MessagesStreamer::new(model())).await;
	let realtime = {
		let records = app.world().get::<ThreadRecords>(window).unwrap();
		let shown = records.shown(..);
		records
			.model_posts(&shown, &COACH, None)
			.into_iter()
			.map(|item| {
				format!(
					"{:?}",
					crate::realtime::RealtimePriming::item(
						&COACH,
						item,
						&default()
					)
				)
			})
			.collect::<Vec<_>>()
			.join("\n")
	};
	// a line an item, so a change shows which
	let lines = |request: Value, list: &str| {
		request[list]
			.as_list()
			.unwrap()
			.iter()
			.map(Value::to_json_string)
			.collect::<Vec<_>>()
			.join("\n")
	};
	[
		lines(responses, "input"),
		lines(completions, "messages"),
		messages["system"].to_json_string(),
		lines(messages, "messages"),
		realtime,
	]
	.join("\n\n")
	.xpect_snapshot();
}
