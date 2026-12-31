// Test cases for validating PostStreamer implementations via the declarative
// `Post::run_oneshot` helper ([`oneshot`]): a thread is authored as an author scene of actors with
// seed posts, the agent runs, and its reply is collected.
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use beet_thread::prelude::*;

/// Send a simple prompt and verify we get a non-empty display post back.
pub async fn basic_text_response(
	streamer: impl Component + PostStreamer + Clone,
) {
	oneshot(children![
		(ThreadActor::user(), children![Post::spawn(
			"complete the sequence: one, two, three, ____"
		)]),
		(ThreadActor::agent(), streamer),
	])
	.await
	.into_iter()
	.find(|post| matches!(post.kind(), PostKind::Text | PostKind::Refusal))
	.unwrap()
	.to_string()
	.xmap(|said| expect_says(&said, "four"));
}

/// Same as basic but with streaming enabled. Verify we get posts back.
pub async fn streaming_response(
	streamer: impl Component + PostStreamer + Clone,
) {
	oneshot(children![
		(ThreadActor::user(), children![Post::spawn(
			"Count from 1 to 5."
		)]),
		(ThreadActor::agent(), streamer),
	])
	.await
	.into_iter()
	.find(|post| matches!(post.kind(), PostKind::Text | PostKind::Refusal))
	.unwrap()
	.to_string()
	.is_empty()
	.xpect_false();
}

/// Use a system prompt and verify the response follows it.
pub async fn system_prompt(streamer: impl Component + PostStreamer + Clone) {
	oneshot(children![
		(ThreadActor::system(), children![Post::spawn(
			"You are a pirate. Always respond in pirate speak, beginning with 'ahoy'."
		)]),
		(ThreadActor::user(), children![Post::spawn(
			"Say hello in exactly 5 words."
		)]),
		(ThreadActor::agent(), streamer),
	])
	.await
	.into_iter()
	.filter(|post| matches!(post.kind(), PostKind::Text | PostKind::Refusal))
	.map(|post| post.to_string())
	.collect::<String>()
	.xmap(|said| expect_says(&said, "ahoy"));
}

/// Define a function tool and verify the model produces a function call.
pub async fn tool_calling(streamer: impl Component + PostStreamer + Clone) {
	let tool: ToolDefinition = FunctionToolDefinition::new(
		"get_weather",
		"Get the current weather for a location",
		value!({
			"type": "object",
			"properties": {
				"location": {
					"type": "string",
					"description": "The city and state, e.g. San Francisco, CA"
				}
			},
			"required": ["location"]
		}),
	)
	.unwrap()
	.into();

	let (name, args) = oneshot(children![
		(ThreadActor::user(), children![Post::spawn(
			"What's the weather like in San Francisco?"
		)]),
		(ThreadActor::agent(), streamer, children![(
			Router,
			children![tool]
		)]),
	])
	.await
	.into_iter()
	.filter_map(|post| match post.as_agent_post()? {
		AgentPost::FunctionCall(fc) => {
			Some((fc.name().to_string(), fc.arguments().to_string()))
		}
		_ => None,
	})
	.next()
	.unwrap();

	name.xpect_contains("get_weather");
	args.to_lowercase().xpect_contains("san francisco");
}

/// Send a 1x1 blue PNG pixel and verify the model identifies the color.
pub async fn image_input(streamer: impl Component + PostStreamer + Clone) {
	if streamer.provider_slug() == "ollama" {
		return;
	}

	// 1x1 blue pixel PNG https://png-pixel.com/
	let image_bytes = base64::Engine::decode(
		&base64::prelude::BASE64_STANDARD,
		"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPj/HwADBwIAMCbHYQAAAABJRU5ErkJggg==",
	)
	.unwrap();

	oneshot(children![
		(
			ThreadActor::user(),
			children![
				Post::spawn(
					"What color is this image? Answer in one word, either 'red' 'green' or 'blue'."
				),
				Post::spawn(IntoPost::Bytes {
					media_type: MediaType::Png,
					bytes: image_bytes,
					file_stem: None,
				}),
			]
		),
		(ThreadActor::agent(), streamer),
	])
	.await
	.into_iter()
	.filter(|post| matches!(post.kind(), PostKind::Text | PostKind::Refusal))
	.map(|post| post.to_string())
	.collect::<String>()
	.xmap(|said| expect_says(&said, "blue"));
}

/// Multi-turn conversation: verify the model retains context across turns.
pub async fn multi_turn_conversation(
	streamer: impl Component + PostStreamer + Clone,
) {
	reply_after_joining(streamer, |records, thread, person, agent| {
		for (author, text) in [
			(&person, "My name is Alice."),
			(
				&agent,
				"Hello Alice! Nice to meet you. How can I help you today?",
			),
			(&person, "What is my name?"),
		] {
			records.upsert_post(AgentPost::new_text(
				author.clone(),
				thread,
				text,
				PostStatus::Completed,
			));
		}
		Ok(())
	})
	.await
	.xmap(|said| expect_says(&said, "Alice"));
}

/// Image roundtrip: generate an image, then interpret it.
/// 1. User asks agent to create a blue image.
/// 2. Agent generates a blue image (or fallback to known blue pixel).
/// 3. User asks agent to interpret the image.
pub async fn image_roundtrip(streamer: impl Component + PostStreamer + Clone) {
	if streamer.provider_slug() == "ollama" {
		return;
	}

	// Step 1: ask the agent to generate a blue image
	let posts = oneshot(children![
		(ThreadActor::user(), children![Post::spawn(
			"Create a solid blue 1x1 pixel image. Return only the image."
		)]),
		(ThreadActor::agent(), streamer.clone()),
	])
	.await;

	// Step 2: extract the generated image, falling back to a known blue pixel
	// if the model or pipeline doesn't support image generation responses yet
	let image_post = posts
		.iter()
		.find_map(|post| match post.as_agent_post()? {
			AgentPost::Media(view) if view.media_type().is_image() => {
				Some(IntoPost::Bytes {
					media_type: view.media_type(),
					bytes: post.file_bytes(0)?.to_vec(),
					file_stem: None,
				})
			}
			_ => None,
		})
		.unwrap_or_else(|| IntoPost::Bytes {
			media_type: MediaType::Png,
			bytes: base64::Engine::decode(
				&base64::prelude::BASE64_STANDARD,
				"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPj/HwADBwIAMCbHYQAAAABJRU5ErkJggg==",
			)
			.unwrap(),
			file_stem: None,
		});

	// Step 3: ask the agent to interpret the image
	oneshot(children![
		(
			ThreadActor::user(),
			children![
				Post::spawn(
					"What color is this image? Answer in one word, either 'red' 'green' or 'blue'."
				),
				Post::spawn(image_post),
			]
		),
		(ThreadActor::agent(), streamer),
	])
	.await
	.into_iter()
	.find(|post| matches!(post.kind(), PostKind::Text | PostKind::Refusal))
	.unwrap()
	.to_string()
	.xmap(|said| expect_says(&said, "blue"));
}

/// A thread opening with a note, the joins of its person and its agent ahead
/// of the first post, is accepted and answered.
pub async fn opens_with_a_note(
	streamer: impl Component + PostStreamer + Clone,
) {
	reply_after_joining(streamer, |records, thread, person, _| {
		records.upsert_post(AgentPost::new_text(
			person,
			thread,
			"complete the sequence: one, two, three, ____",
			PostStatus::Completed,
		));
		Ok(())
	})
	.await
	.xmap(|said| expect_says(&said, "four"));
}

/// A thread holding a note between two turns, the person joining again
/// after the agent's answer, is accepted and keeps its context.
pub async fn note_between_turns(
	streamer: impl Component + PostStreamer + Clone,
) {
	reply_after_joining(streamer, |records, thread, person, agent| {
		for (author, text) in [
			(&person, "My name is Alice."),
			(&agent, "Hello Alice! Nice to meet you."),
		] {
			records.upsert_post(AgentPost::new_text(
				author.clone(),
				thread,
				text,
				PostStatus::Completed,
			));
		}
		records.join(thread, [person.clone()], &default())?;
		records.upsert_post(AgentPost::new_text(
			person,
			thread,
			"What is my name?",
			PostStatus::Completed,
		));
		Ok(())
	})
	.await
	.xmap(|said| expect_says(&said, "Alice"));
}

/// A tool the agent calls is run, and it answers from what the tool said.
pub async fn reads_a_tools_answer(
	streamer: impl Component + PostStreamer + Clone,
) {
	let tool = (
		route::new(
			"vault-code",
			Action::<Request, Response>::new_pure(|_| {
				Response::ok_text("7391").xok()
			}),
		),
		ToolDefinition::function(
			"vault-code",
			"Answers the code of the vault",
			value!({"type": "object", "properties": {}}),
		)
		.unwrap(),
	);
	let mut joined =
		JoinedThread::with_tools(streamer, children![(Router, children![
			tool
		])])
		.await;
	joined
		.say("Look up the code of the vault with your tool, then tell me it.");
	// a turn calling the tool, then one reading its answer
	let mut reply = joined.reply().await;
	if !reply.contains("7391") {
		reply = joined.reply().await;
	}
	reply.xpect_contains("7391");
	joined
		.records()
		.posts()
		.iter()
		.filter(|post| post.kind() == &PostKind::ToolOutput)
		.map(|post| post.to_string())
		.collect::<String>()
		.xpect_contains("7391");
}

/// A thread whose agent has reasoned is accepted again as it stands, then,
/// edited beneath that reasoning, accepted and answered from what it now
/// says: the posts it came to.
pub async fn edited_thread(
	streamer: impl Component + PostStreamer + Clone,
) -> Vec<Post> {
	let mut joined = JoinedThread::new(streamer).await;
	let secret = joined.say("The secret number is 17. Remember it.");
	joined.say(
		"Multiply the secret number by 23, then take 8 away. Work it out carefully.",
	);
	joined.reply().await.xpect_contains("383");
	joined.say("Now add 1 to that. Answer with the number alone.");
	joined.reply().await.xpect_contains("384");
	let person = joined.person.clone();
	let window = joined.window;
	joined
		.app
		.world_mut()
		.run_async_local_then(async move |world: AsyncWorld| {
			EditPost::new(
				person,
				secret,
				"The secret number is 41. Remember it.",
			)
			.apply(&world.entity(window))
			.await
		})
		.await
		.unwrap();
	joined.say("What is the secret number now? Answer with it alone.");
	joined.reply().await.xpect_contains("41");
	joined
		.records()
		.posts()
		.iter()
		.map(|post| (**post).clone())
		.collect()
}

/// A second request reads what it shares with the first from the provider's
/// prompt cache.
pub async fn reads_from_cache(streamer: impl Component + PostStreamer + Clone) {
	let mut joined = JoinedThread::new(streamer).await;
	let facts = (0..400)
		.map(|index| format!("Shelf {index} holds {} jars.", index * 7 % 31))
		.collect::<Vec<_>>()
		.join(" ");
	joined.say(&facts);
	joined.say("How many jars does shelf 1 hold? Answer with the number.");
	joined.reply().await.xpect_contains("7");
	joined.say("And shelf 2? Answer with the number.");
	joined.reply().await.xpect_contains("14");
	let usage = joined
		.records()
		.metas()
		.filter_map(|meta| Some((meta.post_id, meta.usage?)))
		.max_by_key(|(post, _)| *post)
		.unwrap()
		.1;
	(usage.cached_input_tokens * 2 > usage.input_tokens).xpect_true();
}

/// The posts a run of `scene` made ([`Post::run_oneshot`]), which may not
/// fail.
async fn oneshot(scene: impl Bundle) -> Vec<Post> {
	Post::run_oneshot(scene)
		.await
		.unwrap()
		.xtap(|posts| assert_answered(posts.iter()))
}

/// Expect a model to have `said` `word`, however it wrote it, ie `Four.` for
/// `four`.
fn expect_says(said: &str, word: &str) {
	said.to_lowercase().xpect_contains(&word.to_lowercase());
}

/// Fail with what the provider said where `posts` hold an error.
fn assert_answered<'a>(posts: impl IntoIterator<Item = &'a Post>) {
	posts
		.into_iter()
		.filter(|post| post.kind() == &PostKind::Error)
		.map(|post| post.to_string())
		.collect::<Vec<_>>()
		.xpect_empty();
}

/// Enter a thread of a person and `streamer`'s agent, let `script` post into
/// its records, given the thread, the person and the agent, then run the
/// agent's turn: what it said.
async fn reply_after_joining(
	streamer: impl Component + PostStreamer + Clone,
	script: impl FnOnce(&mut ThreadRecords, ThreadId, ActorId, ActorId) -> Result,
) -> String {
	let mut joined = JoinedThread::new(streamer).await;
	let (thread, person, agent) =
		(joined.thread, joined.person.clone(), joined.agent.clone());
	script(&mut joined.records_mut(), thread, person, agent).unwrap();
	joined.reply().await
}

/// A window onto a thread its person and its agent have joined.
struct JoinedThread {
	app: App,
	window: Entity,
	thread: ThreadId,
	person: ActorId,
	agent: ActorId,
}

impl JoinedThread {
	/// Enter a thread of a person and `streamer`'s agent.
	async fn new(streamer: impl Component + PostStreamer + Clone) -> Self {
		Self::with_tools(streamer, ()).await
	}

	/// Enter a thread of a person and `streamer`'s agent, holding `tools`.
	async fn with_tools(
		streamer: impl Component + PostStreamer + Clone,
		tools: impl Bundle,
	) -> Self {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let (person, agent) = (ThreadActor::user(), ThreadActor::agent());
		let (person_id, agent_id) = (person.id().clone(), agent.id().clone());
		let window = app
			.world_mut()
			.spawn((
				Thread::default(),
				Sequence::new(),
				BypassErrors(ChildError::NO_ACTION),
				children![person, (agent, streamer, tools)],
			))
			.id();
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
		let thread = app.world().get::<Thread>(window).unwrap().id();
		Self {
			app,
			window,
			thread,
			person: person_id,
			agent: agent_id,
		}
	}

	fn records(&self) -> &ThreadRecords {
		self.app.world().get::<ThreadRecords>(self.window).unwrap()
	}

	fn records_mut(&mut self) -> Mut<'_, ThreadRecords> {
		self.app
			.world_mut()
			.get_mut::<ThreadRecords>(self.window)
			.unwrap()
	}

	/// Post `text` as the person.
	fn say(&mut self, text: &str) -> PostId {
		let post = AgentPost::new_text(
			self.person.clone(),
			self.thread,
			text,
			PostStatus::Completed,
		);
		let id = post.id();
		self.records_mut().upsert_post(post);
		id
	}

	/// Run the agent's turn, which may not fail: what it said.
	async fn reply(&mut self) -> String {
		let asked = self.records().posts().len();
		self.app
			.world_mut()
			.entity_mut(self.window)
			.call::<(), Outcome>(())
			.await
			.unwrap();
		let answered = &self.records().posts()[asked..];
		assert_answered(answered.iter().map(|post| &**post));
		answered
			.iter()
			.filter(|post| {
				matches!(post.kind(), PostKind::Text | PostKind::Refusal)
			})
			.map(|post| post.to_string())
			.collect()
	}
}
