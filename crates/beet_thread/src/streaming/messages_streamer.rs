//! A [`PostStreamer`] over Anthropic's Messages API, the one Claude speaks.
use crate::o11s::ReasoningEffort;
use crate::prelude::*;
use crate::streaming::messages_mapper;
use crate::streaming::messages_mapper::MessagesPrompt;
use crate::streaming::messages_mapper::PrefixDigest;
use crate::streaming::messages_reader::MessagesReader;
use crate::streaming::messages_reader::MessagesSseStream;
use anthropic::Client;
use anthropic::types::beta::AnthropicBeta;
use anthropic::types::beta::messages::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Streams responses from a Messages endpoint, a thread mapped onto its
/// request by [`messages_mapper`].
///
/// Every request reads the whole thread, the endpoint storing none of it, and
/// asks for it to be cached, so a long thread is mostly read from cache. A
/// request the model's safety checks refuse is retried on another model where
/// the api offers one, the post's [`ResponseMeta`] naming the model that wrote
/// it, and only a refusal there too is posted.
#[derive(Debug, Clone, Component, Serialize, Deserialize, Reflect)]
#[reflect(Serialize, Deserialize, Component)]
#[require(Action<(),Outcome> = Self::default_action())]
pub struct MessagesStreamer {
	model: ModelDef,
	/// Whether to use streaming mode.
	stream: bool,
	/// System instructions to include with each request.
	instructions: Option<String>,
	/// Reasoning effort to send with each request, if pinned.
	effort: Option<ReasoningEffort>,
}

impl DefaultAction<(), Outcome> for MessagesStreamer {
	fn default_action() -> Action<(), Outcome> {
		Action::new_async(MessagesStreamer::action)
	}
}

impl IntoAction<Self> for MessagesStreamer {
	type In = ();
	type Out = Outcome;
	fn into_action(self) -> Action<(), Outcome> {
		Action::new_async(async move |cx: ActionContext| {
			Self::take_turn(cx.map_input(self)).await
		})
	}
}

/// A request and what reading its answer needs.
pub(crate) struct MessagesRequest {
	pub body: Value,
	pub prefix_digest: PrefixDigest,
	pub agent: ActorId,
	pub thread: ThreadId,
	pub read: Option<PostId>,
}

impl MessagesStreamer {
	/// The most a streamed response may write.
	const MAX_TOKENS_STREAMED: i64 = 64_000;
	/// The most a whole response may write, few enough that its connection is
	/// not left idle too long.
	const MAX_TOKENS_WHOLE: i64 = 16_000;

	pub fn new(model: ModelDef) -> Self {
		Self {
			model,
			stream: true,
			instructions: None,
			effort: None,
		}
	}

	/// Disables streaming mode, returning the full response as a single event.
	pub fn without_streaming(mut self) -> Self {
		self.stream = false;
		self
	}

	/// Sets system instructions for this streamer.
	pub fn with_instructions(
		mut self,
		instructions: impl Into<String>,
	) -> Self {
		self.instructions = Some(instructions.into());
		self
	}

	/// Pin the reasoning effort sent with each request,
	/// [`ReasoningEffort::None`] the lowest the api takes: its models cannot
	/// all stop thinking.
	pub fn with_reasoning_effort(mut self, effort: ReasoningEffort) -> Self {
		self.effort = Some(effort);
		self
	}

	/// Build the request of the agent at `caller` from its thread.
	pub(crate) async fn build_request(
		&self,
		caller: AsyncEntity,
	) -> Result<MessagesRequest> {
		let this = self.clone();
		let blobs = RequestBlobs::for_agent(&caller).await?;
		caller
			.with_state::<ThreadQuery, _>(
				move |entity, query| -> Result<MessagesRequest> {
					let (_, thread, records) =
						query.thread_and_records(entity)?;
					let agent = query.actor_id(entity)?;

					// 1. the thread as messages
					let tools = query
						.tools(entity)?
						.into_iter()
						.map(|(_entity, tool)| {
							messages_mapper::tool_to_messages_tool(
								&tool,
								this.stream,
							)
						})
						.collect::<Result<Vec<_>>>()?;
					let mut prompt =
						MessagesPrompt::new(&agent, &this.model, &blobs)
							.with_instructions(this.instructions.as_deref())
							.with_tools(tools);
					let shown = records.shown(..);
					for post in records.replayed_posts(&shown, &agent) {
						let response = post.post().and_then(|view| {
							records.response_of(view.post.id())
						});
						prompt.push(post, response)?;
					}
					let prompt = prompt.render()?;
					let prefix_digest = prompt.prefix_digest.clone();

					// 2. the request around them
					let choice = query.tool_choice(entity);
					MessagesRequest {
						body: this.body(prompt, choice)?,
						prefix_digest,
						agent,
						thread: thread.id(),
						read: records.read_through(),
					}
					.xok()
				},
			)
			.await
			.flatten()
	}

	/// The body sending `prompt`, with what this model takes.
	fn body(
		&self,
		prompt: messages_mapper::RenderedPrompt,
		choice: Option<&ToolChoice>,
	) -> Result<Value> {
		let model = ClaudeModel::new(&self.model.model_slug);
		let mut body = MessageCreateParams::new(
			self.model.model_slug.to_string(),
			prompt.messages,
			match self.stream {
				true => Self::MAX_TOKENS_STREAMED,
				false => Self::MAX_TOKENS_WHOLE,
			},
		)
		.cache_control(BetaCacheControlEphemeral::new());
		if !prompt.system.is_empty() {
			body = body.system(MessageCreateSystem::Blocks(prompt.system));
		}
		if !prompt.tools.is_empty() {
			body = body.tools(prompt.tools);
			if let Some(choice) = choice {
				body = body.tool_choice(
					messages_mapper::tool_choice_to_messages(choice, &model),
				);
			}
		}
		if let Some(effort) =
			self.effort.and_then(|effort| model.effort(effort))
		{
			body = body.output_config(BetaOutputConfig::new().effort(effort));
		}
		if model.thinks_adaptively() {
			let mut thinking = BetaThinkingConfigAdaptive::new()
				.display(BetaThinkingDisplayMode::Summarized);
			if model.binds_thinking() {
				thinking = thinking.block_binding(
					BetaThinkingBlockBinding::new().prefix_mismatch_behavior(
						BetaThinkingPrefixMismatchBehavior::DropBlock,
					),
				);
			}
			body = body.thinking(thinking);
		}
		if model.falls_back() {
			body = body.fallbacks(BetaFallbacksParam::Default);
		}
		let mut body = Value::from_serde(body)?;
		if self.stream {
			body.insert("stream", true)?;
		}
		body.xok()
	}

	/// The request sending `body`, under the version of the api and the betas
	/// it is written to.
	fn request(&self, body: &Value) -> Result<Request> {
		let model = ClaudeModel::new(&self.model.model_slug);
		let betas = [
			// retries a refused request on another model
			(
				model.falls_back(),
				AnthropicBeta::ServerSideFallback2026_07_01,
			),
			// drops thinking that no longer fits, not refusing the request
			(
				model.binds_thinking(),
				AnthropicBeta::ThinkingBindingControls2026_08_01,
			),
		]
		.into_iter()
		.filter_map(|(is_asked, beta)| is_asked.then(|| beta.to_string()))
		.collect::<Vec<_>>();
		let mut request = Request::post(self.model.url.as_str())
			.with_json_body(body)?
			.with_header_raw("anthropic-version", Client::API_VERSION);
		if !betas.is_empty() {
			request =
				request.with_header_raw("anthropic-beta", &betas.join(","));
		}
		// the api answers no page that has not said it knows its key is
		// readable there, see [`AnthropicProvider`]
		#[cfg(target_arch = "wasm32")]
		{
			request = request.with_header_raw(
				"anthropic-dangerous-direct-browser-access",
				"true",
			);
		}
		request.xok()
	}
}

impl PostStreamer for MessagesStreamer {
	fn provider_slug(&self) -> &str { &self.model.provider_slug }
	fn model_slug(&self) -> &str { &self.model.model_slug }

	fn stream_posts(
		&self,
		caller: AsyncEntity,
	) -> BoxedFuture<'_, Result<PostStream>> {
		Box::pin(async move {
			let MessagesRequest {
				body,
				prefix_digest,
				agent,
				thread,
				read,
			} = self.build_request(caller.clone()).await?;

			let request = self.request(&body)?;
			let response = self.model.send(&caller, request).await?;

			let reader = MessagesReader::new(&self.model, prefix_digest);
			let typed_stream: ResPartialStream = if self.stream {
				let raw_stream = response.event_source_raw().await?;
				Box::pin(MessagesSseStream::new(raw_stream, reader))
			} else {
				let message = response.json::<BetaMessage>().await?;
				trace!("Received full messages response: {message:#?}");
				Box::pin(futures_lite::stream::once(
					reader.read_whole(&message),
				))
			};
			PostStream::new(
				self.model.provider_slug.clone(),
				self.model.model_slug.clone(),
				agent,
				thread,
				typed_stream,
			)
			.with_read(read)
			.xok()
		})
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::streaming::request_test;
	use beet_net::exports::eventsource_stream::Event;
	use beet_router::prelude::*;
	use std::collections::VecDeque;
	use std::sync::Arc;
	use std::sync::Mutex;

	const ANN: ActorId = actor_id!("ann");
	const CLAUDE: ActorId = actor_id!("claude");

	/// A [`MessagesStreamer`] answered by a script rather than the api, each
	/// request it builds kept.
	#[derive(Clone, Component)]
	#[require(Action<(),Outcome> = Action::new_async(Self::action))]
	struct Scripted {
		streamer: MessagesStreamer,
		/// The server sent events of each answer in turn.
		answers: Arc<Mutex<VecDeque<String>>>,
		requests: Arc<Mutex<Vec<Value>>>,
	}

	impl PostStreamer for Scripted {
		fn provider_slug(&self) -> &str { self.streamer.provider_slug() }
		fn model_slug(&self) -> &str { self.streamer.model_slug() }
		fn stream_posts(
			&self,
			caller: AsyncEntity,
		) -> BoxedFuture<'_, Result<PostStream>> {
			Box::pin(async move {
				let request = self.streamer.build_request(caller).await?;
				self.requests.lock().unwrap().push(request.body);
				let events = self.answers.lock().unwrap().pop_front().unwrap();
				PostStream::new(
					self.provider_slug(),
					self.model_slug(),
					request.agent,
					request.thread,
					Box::pin(MessagesSseStream::new(
						futures_lite::stream::iter(sse(&events)),
						MessagesReader::new(
							&self.streamer.model,
							request.prefix_digest,
						),
					)),
				)
				.with_read(request.read)
				.xok()
			})
		}
	}

	/// The events of the server sent `text`.
	fn sse(text: &str) -> Vec<Result<Event, std::fmt::Error>> {
		text.lines()
			.filter_map(|line| line.trim().strip_prefix("data: "))
			.map(|data| {
				Ok(Event {
					data: data.to_string(),
					..default()
				})
			})
			.collect()
	}

	/// Claude Sonnet 5.6, which takes everything the api offers.
	fn sonnet() -> MessagesStreamer { AnthropicProvider::claude_sonnet_5_6() }

	/// A window of Ann and Claude, whose tools are `add` and a `boom` that
	/// fails, answering as `answers` say.
	struct Chat {
		app: App,
		window: Entity,
		claude: Entity,
		scripted: Scripted,
	}

	impl Chat {
		async fn new(
			streamer: MessagesStreamer,
			answers: impl IntoIterator<Item = String>,
		) -> Self {
			let mut app = App::new();
			app.add_plugins(MinimalPlugins)
				.install_types::<ThreadPlugin>();
			let scripted = Scripted {
				streamer,
				answers: Arc::new(Mutex::new(answers.into_iter().collect())),
				requests: default(),
			};
			let window = app
				.world_mut()
				.spawn((TableStore::new(InMemoryTableStore::new()), children![
					(
						Thread::default(),
						MountThreadStore::new(fwd_path!("threads")),
						children![
							ThreadActor::system(),
							ThreadActor::new("Ann", ThreadActorKind::User)
								.unwrap(),
							(
								ThreadActor::new(
									"Claude",
									ThreadActorKind::Agent
								)
								.unwrap(),
								scripted.clone(),
								children![tools()],
							),
						],
					)
				]))
				.id();
			let window =
				app.world().entity(window).get::<Children>().unwrap()[0];
			request_test::enter(&mut app, window).await;
			let claude = request_test::actor_entity(&mut app, &CLAUDE);
			Self {
				app,
				window,
				claude,
				scripted,
			}
		}

		fn thread(&self) -> ThreadId {
			self.app.world().get::<Thread>(self.window).unwrap().id()
		}

		fn records(&self) -> &ThreadRecords {
			self.app.world().get::<ThreadRecords>(self.window).unwrap()
		}

		fn push(&mut self, post: Post) -> PostId {
			let id = post.id();
			self.app
				.world_mut()
				.get_mut::<ThreadRecords>(self.window)
				.unwrap()
				.upsert_post(post);
			self.app.update();
			id
		}

		fn say(&mut self, author: ActorId, text: &str) -> PostId {
			let thread = self.thread();
			self.push(AgentPost::new_text(
				author,
				thread,
				text,
				PostStatus::Completed,
			))
		}

		/// Claude's turn, the request it made.
		async fn turn(&mut self) -> Value {
			self.app
				.world_mut()
				.entity_mut(self.claude)
				.call::<(), Outcome>(())
				.await
				.unwrap();
			self.app.update();
			self.scripted
				.requests
				.lock()
				.unwrap()
				.last()
				.unwrap()
				.clone()
		}

		/// The request `streamer` would now make for Claude.
		async fn request(&mut self, streamer: MessagesStreamer) -> Value {
			request_test::messages_request(&mut self.app, self.claude, streamer)
				.await
		}

		/// Claude's posts, each as its kind, text and status.
		fn claude_posts(&self) -> Vec<(PostKind, String, PostStatus)> {
			self.records()
				.posts()
				.iter()
				.filter(|post| post.author() == &CLAUDE && !post.is_log())
				.map(|post| {
					let text = match post.as_agent_post().unwrap() {
						AgentPost::FunctionCall(call) => {
							call.arguments().to_string()
						}
						_ => post.to_string(),
					};
					(post.kind().clone(), text, post.status())
				})
				.collect()
		}

		fn meta(&self, kind: PostKind) -> ResponseMeta {
			let records = self.records();
			let post = records
				.posts()
				.iter()
				.rev()
				.find(|post| post.author() == &CLAUDE && post.kind() == &kind)
				.unwrap();
			records.meta(post.id()).unwrap().clone()
		}
	}

	/// A router of `add`, answering what it was sent, and `boom`, which fails.
	fn tools() -> impl Bundle { (Router, children![tool("add"), tool("boom")]) }

	/// The tool `name`, answering what it was sent unless it is `boom`.
	fn tool(name: &'static str) -> impl Bundle {
		(
			route::new(
				name,
				Action::<Request, Response>::new_async(
					async move |cx: ActionContext<Request>| {
						if name == "boom" {
							bevybail!("it broke");
						}
						let sent = cx.input.deserialize::<Value>().await?;
						Response::ok_text(sent.to_json_string()).xok()
					},
				),
			),
			ToolDefinition::function(
				name,
				format!("runs {name}"),
				value!({
					"type": "object",
					"properties": {"a": {"type": "integer", "minimum": 0}}
				}),
			)
			.unwrap(),
		)
	}

	/// The events of an answer of `id` holding `blocks`, each a block's start
	/// and its deltas, ended by `stop`.
	fn answer(
		id: &str,
		blocks: impl IntoIterator<Item = (Value, Vec<Value>)>,
		stop: Value,
	) -> String {
		let mut events = vec![value!({
			"type": "message_start",
			"message": {
				"id": id, "type": "message", "role": "assistant",
				"content": [], "model": "claude-sonnet-5-6",
				"stop_reason": null, "stop_sequence": null,
				"usage": {"input_tokens": 25, "output_tokens": 1}
			}
		})];
		for (index, (block, deltas)) in blocks.into_iter().enumerate() {
			events.push(value!({
				"type": "content_block_start", "index": index, "content_block": block
			}));
			events.extend(deltas.into_iter().map(|delta| {
				value!({
					"type": "content_block_delta", "index": index, "delta": delta
				})
			}));
			events.push(value!({"type": "content_block_stop", "index": index}));
		}
		events.push(value!({
			"type": "message_delta", "delta": stop, "usage": {"output_tokens": 15}
		}));
		events.push(value!({"type": "message_stop"}));
		events
			.iter()
			.map(|event| format!("data: {}\n\n", event.to_json_string()))
			.collect()
	}

	fn text(text: &str) -> (Value, Vec<Value>) {
		(value!({"type": "text", "text": ""}), vec![
			value!({"type": "text_delta", "text": text}),
		])
	}

	fn thinking(text: &str, signature: &str) -> (Value, Vec<Value>) {
		(
			value!({"type": "thinking", "thinking": "", "signature": ""}),
			vec![
				value!({"type": "thinking_delta", "thinking": text}),
				value!({"type": "signature_delta", "signature": signature}),
			],
		)
	}

	fn call(id: &str, name: &str, arguments: &str) -> (Value, Vec<Value>) {
		(
			value!({"type": "tool_use", "id": id, "name": name, "input": {}}),
			vec![
				value!({"type": "input_json_delta", "partial_json": arguments}),
			],
		)
	}

	fn ended(reason: &str) -> Value { value!({"stop_reason": reason}) }

	/// The messages of `request`.
	fn messages(request: &Value) -> Vec<Value> {
		request
			.field("messages")
			.unwrap()
			.as_list()
			.unwrap()
			.to_vec()
	}

	/// The streaming page's own first example.
	#[beet_core::test]
	async fn streams_an_answer() {
		let mut chat = Chat::new(sonnet(), [r#"
event: message_start
data: {"type": "message_start", "message": {"id": "msg_1nZdL29xx5MUA1yADyHTEsnR8uuvGzszyY", "type": "message", "role": "assistant", "content": [], "model": "claude-opus-5-6", "stop_reason": null, "stop_sequence": null, "usage": {"input_tokens": 25, "output_tokens": 1}}}

event: content_block_start
data: {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}}

event: ping
data: {"type": "ping"}

event: content_block_delta
data: {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "Hello"}}

event: content_block_delta
data: {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": "!"}}

event: content_block_stop
data: {"type": "content_block_stop", "index": 0}

event: message_delta
data: {"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence":null}, "usage": {"output_tokens": 15}}

event: message_stop
data: {"type": "message_stop"}
"#
		.to_string()])
		.await;
		chat.say(ANN, "Hello");
		chat.turn().await;
		chat.claude_posts().xpect_eq(vec![(
			PostKind::Text,
			"Hello!".to_string(),
			PostStatus::Completed,
		)]);
		let meta = chat.meta(PostKind::Text);
		meta.response_id
			.xpect_eq("msg_1nZdL29xx5MUA1yADyHTEsnR8uuvGzszyY");
		let usage = meta.usage.unwrap();
		(usage.input_tokens, usage.output_tokens).xpect_eq((25, 15));
	}

	/// Everything one request holds.
	#[beet_core::test]
	async fn sends_a_whole_request() {
		let mut chat = Chat::new(sonnet(), []).await;
		chat.say(ActorId::SYSTEM, "be terse");
		chat.say(ANN, "hi");
		let request = chat
			.request(
				sonnet()
					.with_instructions("you are Claude")
					.with_reasoning_effort(ReasoningEffort::None),
			)
			.await;
		let joined = messages(&request)[0]
			.field("content")
			.unwrap()
			.as_list()
			.unwrap()[0]
			.clone();
		let add = |name: &str| {
			value!({
				"name": name,
				"description": format!("runs {name}"),
				"input_schema": {
					"type": "object",
					"properties": {"a": {"type": "integer", "minimum": 0}}
				},
				"eager_input_streaming": true
			})
		};
		request.xpect_eq(value!({
			"model": "claude-sonnet-5-6",
			"max_tokens": 64000,
			"stream": true,
			"cache_control": {"type": "ephemeral"},
			"fallbacks": "default",
			"output_config": {"effort": "low"},
			"thinking": {
				"type": "adaptive",
				"display": "summarized",
				"block_binding": {"prefix_mismatch_behavior": "drop_block"}
			},
			"system": [
				{"type": "text", "text": "you are Claude"},
				{"type": "text", "text": "be terse"}
			],
			"tools": [add("add"), add("boom")],
			"messages": [{"role": "user", "content": [
				joined,
				{
					"type": "text",
					"text": "<post author=\"Ann\" author_kind=\"human\" author_id=\"ann\">hi</post>"
				}
			]}]
		}));
	}

	/// Two calls in one answer are both run and answered in one user message,
	/// the failed one marked.
	#[beet_core::test]
	async fn answers_parallel_calls_together() {
		let mut chat = Chat::new(sonnet(), [
			answer(
				"msg_1",
				[
					text("Both."),
					call("toolu_1", "add", r#"{"a": 1}"#),
					call("toolu_2", "boom", ""),
				],
				ended("tool_use"),
			),
			answer("msg_2", [text("Done.")], ended("end_turn")),
		])
		.await;
		chat.say(ANN, "add and break");
		chat.turn().await;
		let messages = messages(&chat.turn().await);
		messages.len().xpect_eq(3);
		messages[1].clone().xpect_eq(value!({
			"role": "assistant",
			"content": [
				{"type": "text", "text": "Both."},
				{"type": "tool_use", "id": "toolu_1", "name": "add", "input": {"a": 1}},
				{"type": "tool_use", "id": "toolu_2", "name": "boom", "input": {}}
			]
		}));
		let outputs = messages[2]
			.field("content")
			.unwrap()
			.as_list()
			.unwrap()
			.clone();
		outputs.len().xpect_eq(2);
		outputs[0]
			.to_json_string()
			.xpect_contains("toolu_1")
			.xnot()
			.xpect_contains("is_error");
		outputs[1]
			.to_json_string()
			.xpect_contains("toolu_2")
			.xpect_contains("it broke")
			.xpect_contains(r#""is_error":true"#);
	}

	/// Thinking goes back word for word to the model it was asked of, and to
	/// no other.
	#[beet_core::test]
	async fn sends_thinking_back() {
		let mut chat = thought().await;
		let block = value!({
			"type": "thinking", "thinking": "One and one.", "signature": "EqQB"
		});
		let request = chat.request(sonnet()).await;
		messages(&request)[1]
			.field("content")
			.unwrap()
			.as_list()
			.unwrap()[0]
			.clone()
			.xpect_eq(block);
		holds_thinking(&request).xpect_true();
		// effort and the like are no part of the conversation
		chat.request(sonnet().with_reasoning_effort(ReasoningEffort::High))
			.await
			.xref()
			.xmap(holds_thinking)
			.xpect_true();
		chat.request(AnthropicProvider::claude_opus_5_6())
			.await
			.xref()
			.xmap(holds_thinking)
			.xpect_false();
	}

	/// A chat in which Claude thought, called a tool, thought again and
	/// answered, then Ann spoke.
	async fn thought() -> Chat {
		let mut chat = Chat::new(sonnet(), [
			answer(
				"msg_1",
				[
					thinking("One and one.", "EqQB"),
					call("toolu_1", "add", r#"{"a": 1}"#),
				],
				ended("tool_use"),
			),
			answer(
				"msg_2",
				[thinking("So two.", "EqQC"), text("Two.")],
				ended("end_turn"),
			),
		])
		.await;
		chat.say(ANN, "first");
		chat.say(ANN, "one and one?");
		chat.turn().await;
		chat.turn().await;
		chat.say(ANN, "thanks");
		// both thoughts stand while nothing has changed
		chat.request(sonnet())
			.await
			.to_json_string()
			.xpect_contains("EqQB")
			.xpect_contains("EqQC");
		chat
	}

	fn holds_thinking(request: &Value) -> bool {
		messages(request)
			.iter()
			.any(|message| message.to_json_string().contains("signature"))
	}

	/// Thinking written after a post since edited or deleted no longer stands,
	/// so it is left out, and the rest of the answer is still sent.
	#[beet_core::test]
	async fn leaves_out_thinking_behind_a_change() {
		for is_edit in [true, false] {
			let mut chat = thought().await;
			let first = chat
				.records()
				.posts()
				.iter()
				.find(|post| post.text() == Some("first"))
				.unwrap()
				.id();
			let window = chat.window;
			chat.app
				.world_mut()
				.run_async_local_then(async move |world: AsyncWorld| {
					let window = world.entity(window);
					match is_edit {
						true => {
							EditPost::new(ANN, first, "second")
								.apply(&window)
								.await
						}
						false => {
							DeletePost::new(ANN, first).apply(&window).await
						}
					}
				})
				.await
				.unwrap();
			let request = chat.request(sonnet()).await;
			holds_thinking(&request).xpect_false();
			request
				.to_json_string()
				.xpect_contains("toolu_1")
				.xpect_contains("Two.");
		}
	}

	/// Nor does thinking behind a compaction, or behind tools or instructions
	/// that have changed.
	#[beet_core::test]
	async fn leaves_out_thinking_behind_another_context() {
		let mut chat = thought().await;
		let request =
			chat.request(sonnet().with_instructions("be brief")).await;
		holds_thinking(&request).xpect_false();

		let tools = chat.app.world().get::<Children>(chat.claude).unwrap()[0];
		chat.app
			.world_mut()
			.entity_mut(tools)
			.with_child(tool("more"));
		chat.app.update();
		let request = chat.request(sonnet()).await;
		request.to_json_string().xpect_contains(r#""name":"more""#);
		holds_thinking(&request).xpect_false();

		let mut chat = thought().await;
		let thread = chat.thread();
		let posts = chat.records().posts();
		let from = posts.first().unwrap().id();
		let through = posts
			.iter()
			.find(|post| post.text() == Some("first"))
			.unwrap()
			.id();
		chat.push(
			Post::new_log(CLAUDE, thread, &Compaction {
				text: "Ann said first".into(),
				from: Some(from),
				..default()
			})
			.unwrap()
			.with_subject(through),
		);
		let request = chat.request(sonnet()).await;
		request.to_json_string().xpect_contains("Ann said first");
		holds_thinking(&request).xpect_false();
	}

	/// An answer cut short by its token limit runs none of its calls, though
	/// one of them is whole, and the next request answers each.
	#[beet_core::test]
	async fn never_runs_a_cut_call() {
		let mut chat = Chat::new(sonnet(), [answer(
			"msg_1",
			[
				text("Adding."),
				call("toolu_1", "add", r#"{"a": 1}"#),
				call("toolu_2", "add", r#"{"a": "#),
			],
			ended("max_tokens"),
		)])
		.await;
		chat.say(ANN, "add");
		chat.turn().await;
		let posts = chat.claude_posts();
		posts
			.iter()
			.map(|(kind, _, status)| (kind.clone(), *status))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(PostKind::Text, PostStatus::Completed),
				(PostKind::ToolCall, PostStatus::Interrupted),
				(PostKind::ToolCall, PostStatus::Interrupted),
				(PostKind::ToolOutput, PostStatus::Interrupted),
				(PostKind::ToolOutput, PostStatus::Interrupted),
			]);
		let messages = messages(&chat.request(sonnet()).await);
		let outputs = messages[2].to_json_string();
		outputs.matches(r#""is_error":true"#).count().xpect_eq(2);
		// the cut arguments are no object, so an empty one stands for them
		messages[1]
			.to_json_string()
			.xpect_contains(r#""id":"toolu_2","input":{},"name":"add""#);
	}

	/// An answer cut short while still thinking says so.
	#[beet_core::test]
	async fn says_an_unsaid_answer_was_cut() {
		let mut chat = Chat::new(sonnet(), [answer(
			"msg_1",
			[thinking("One and", "EqQB")],
			ended("max_tokens"),
		)])
		.await;
		chat.say(ANN, "one and one?");
		chat.turn().await;
		let (kind, text, status) = chat.claude_posts().pop().unwrap();
		kind.xpect_eq(PostKind::Text);
		text.xpect_eq("");
		status.xpect_eq(PostStatus::Interrupted);
	}

	/// REGRESSION: the text an answer ends on was finished as its block
	/// closed, then interrupted by how the answer ended, so a store writing it
	/// between the two refused the second. No post changes once finished.
	#[beet_core::test]
	fn a_text_is_open_until_what_follows_it() {
		let statuses = |blocks: Vec<(Value, Vec<Value>)>, stop: &str| {
			let mut reader = MessagesReader::new(&sonnet().model, default());
			let mut statuses = HashMap::<_, Vec<PostStatus>>::default();
			for event in sse(&answer("msg_1", blocks, ended(stop))) {
				let partial = reader.read(&event.unwrap().data).unwrap();
				for post in partial.into_iter().flat_map(|part| part.posts) {
					let seen = statuses.entry(post.key).or_default();
					if seen.last() != Some(&post.status) {
						seen.push(post.status);
					}
				}
			}
			let mut statuses = statuses.into_iter().collect::<Vec<_>>();
			statuses.sort_by(|(key, _), (other, _)| key.cmp(other));
			statuses
				.into_iter()
				.map(|(_, statuses)| statuses)
				.collect::<Vec<_>>()
		};
		let finished = vec![PostStatus::InProgress, PostStatus::Completed];
		let cut = vec![PostStatus::InProgress, PostStatus::Interrupted];
		statuses(vec![text("One.")], "end_turn")
			.xpect_eq(vec![finished.clone()]);
		statuses(vec![text("One.")], "max_tokens").xpect_eq(vec![cut.clone()]);
		statuses(vec![text("One."), text("Two.")], "max_tokens")
			.xpect_eq(vec![finished, cut]);
	}

	/// A text the answer went on from is finished, whatever cut the thinking
	/// after it.
	#[beet_core::test]
	async fn keeps_a_text_before_cut_thinking() {
		let mut chat = Chat::new(sonnet(), [answer(
			"msg_1",
			[text("One."), thinking("And", "EqQB")],
			ended("max_tokens"),
		)])
		.await;
		chat.say(ANN, "count");
		chat.turn().await;
		chat.claude_posts()
			.into_iter()
			.filter(|(kind, ..)| kind == &PostKind::Text)
			.map(|(_, text, status)| (text, status))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("One.".to_string(), PostStatus::Completed),
				(String::new(), PostStatus::Interrupted),
			]);
	}

	/// Thinking the api would not show is sent back as it came.
	#[beet_core::test]
	async fn returns_redacted_thinking() {
		let mut chat = Chat::new(sonnet(), [answer(
			"msg_1",
			[
				(
					value!({"type": "redacted_thinking", "data": "EmwK"}),
					vec![],
				),
				text("Two."),
			],
			ended("end_turn"),
		)])
		.await;
		chat.say(ANN, "one and one?");
		chat.turn().await;
		chat.say(ANN, "thanks");
		messages(&chat.request(sonnet()).await)[1]
			.field("content")
			.unwrap()
			.as_list()
			.unwrap()[0]
			.clone()
			.xpect_eq(value!({"type": "redacted_thinking", "data": "EmwK"}));
	}

	/// Arguments streamed whole that are still no json are answered as a
	/// failure, never given to the tool.
	#[beet_core::test]
	async fn refuses_arguments_that_are_not_json() {
		let mut chat = Chat::new(sonnet(), [answer(
			"msg_1",
			[call("toolu_1", "add", r#"{"a": 1"#)],
			ended("tool_use"),
		)])
		.await;
		chat.say(ANN, "add");
		chat.turn().await;
		messages(&chat.request(sonnet()).await)[2]
			.to_json_string()
			.xpect_contains("are not JSON")
			.xpect_contains(r#"They were: {\"a\": 1"#)
			.xpect_contains(r#""is_error":true"#);
	}

	/// A refusal is posted as one, saying why.
	#[beet_core::test]
	async fn posts_a_refusal() {
		let mut chat = Chat::new(sonnet(), [answer(
			"msg_1",
			[text("Well,")],
			value!({
				"stop_reason": "refusal",
				"stop_details": {
					"type": "refusal", "category": "cyber",
					"explanation": "This request was declined."
				}
			}),
		)])
		.await;
		chat.say(ANN, "no");
		chat.turn().await;
		chat.claude_posts().xpect_eq(vec![
			(PostKind::Text, "Well,".to_string(), PostStatus::Interrupted),
			(
				PostKind::Refusal,
				"This request was declined.".to_string(),
				PostStatus::Completed,
			),
		]);
	}

	/// Where another model takes a refused answer over, what each wrote names
	/// it, and the change goes back in its place without the first model's
	/// thinking or calls, none of which are run.
	#[beet_core::test]
	async fn records_which_model_answered() {
		let mut chat = Chat::new(sonnet(), [answer(
			"msg_1",
			[
				thinking("Hmm.", "EqQB"),
				text("Start"),
				call("toolu_1", "add", "{}"),
				(
					value!({
						"type": "fallback",
						"from": {"model": "claude-sonnet-5-6"},
						"to": {"model": "claude-sonnet-5"},
						"trigger": {"type": "refusal", "category": "cyber"}
					}),
					vec![],
				),
				thinking("Go on.", "EqQC"),
				text(" with bounds checks."),
				call("toolu_2", "add", r#"{"a": 2}"#),
			],
			ended("tool_use"),
		)])
		.await;
		chat.say(ANN, "how?");
		chat.turn().await;
		let records = chat.records();
		let model = |text: &str| {
			let post = records
				.posts()
				.iter()
				.find(|post| post.text() == Some(text))
				.unwrap();
			records.meta(post.id()).unwrap().model_slug.clone()
		};
		model("Start").xpect_eq("claude-sonnet-5-6");
		model(" with bounds checks.").xpect_eq("claude-sonnet-5");
		let change = records
			.posts()
			.iter()
			.find_map(|post| post.log::<ModelChanged>())
			.unwrap();
		(change.from.as_str(), change.to.as_str())
			.xpect_eq(("claude-sonnet-5-6", "claude-sonnet-5"));
		chat.claude_posts()
			.into_iter()
			.filter(|(kind, ..)| {
				matches!(kind, PostKind::ToolCall | PostKind::ToolOutput)
			})
			.map(|(kind, _, status)| (kind, status))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(PostKind::ToolCall, PostStatus::Interrupted),
				(PostKind::ToolCall, PostStatus::Completed),
				(PostKind::ToolOutput, PostStatus::Interrupted),
				(PostKind::ToolOutput, PostStatus::Completed),
			]);
		chat.say(ANN, "thanks");
		let messages = messages(&chat.request(sonnet()).await);
		messages.len().xpect_eq(3);
		messages[1]
			.field("content")
			.unwrap()
			.clone()
			.xpect_eq(value!([
				{"type": "text", "text": "Start"},
				{
					"type": "fallback",
					"from": {"model": "claude-sonnet-5-6"},
					"to": {"model": "claude-sonnet-5"},
					"trigger": {"type": "refusal", "category": "cyber"}
				},
				{"type": "thinking", "thinking": "Go on.", "signature": "EqQC"},
				{"type": "text", "text": " with bounds checks."},
				{"type": "tool_use", "id": "toolu_2", "name": "add", "input": {"a": 2}}
			]));
		messages[2]
			.to_json_string()
			.xpect_contains("toolu_2")
			.xnot()
			.xpect_contains("toolu_1");
	}

	/// An error partway through, or a stream that stops before its answer
	/// does, closes what was being written and is posted.
	#[beet_core::test]
	async fn posts_an_error_partway() {
		let whole = answer(
			"msg_1",
			[text("Hel"), call("toolu_1", "add", "{}")],
			ended("tool_use"),
		);
		let events = whole.lines().collect::<Vec<_>>();
		let cut = |count: usize| {
			let end = events.len() - count * 2;
			events[..end].join("\n")
		};
		let overloaded = r#"
data: {"type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}}"#;
		for (events, error) in [
			(cut(1), "ended before the response did"),
			(cut(3) + overloaded, "overloaded_error: Overloaded"),
		] {
			let mut chat = Chat::new(sonnet(), [events]).await;
			chat.say(ANN, "add");
			chat.turn().await;
			let posts = chat.claude_posts();
			posts
				.iter()
				.map(|(kind, _, status)| (kind.clone(), *status))
				.collect::<Vec<_>>()
				.xpect_eq(vec![
					(PostKind::Text, PostStatus::Completed),
					(PostKind::ToolCall, PostStatus::Interrupted),
					(PostKind::ToolOutput, PostStatus::Interrupted),
					(PostKind::Error, PostStatus::Completed),
				]);
			posts[3].1.as_str().xpect_contains(error);
		}
	}

	/// An instruction given partway stands as one where the api takes it, and
	/// as a note where it does not, no request ending on Claude's own words.
	#[beet_core::test]
	async fn places_later_instructions() {
		let mut chat = Chat::new(sonnet(), []).await;
		chat.say(ANN, "hi");
		chat.say(ActorId::SYSTEM, "speak French");
		let roles = |request: &Value| {
			messages(request)
				.iter()
				.map(|message| {
					message.field("role").unwrap().as_str().unwrap().to_string()
				})
				.collect::<Vec<_>>()
		};
		let request = chat.request(sonnet()).await;
		roles(&request).xpect_eq(["user", "system"].map(String::from).to_vec());
		// a model reading no such message is told in the user's
		let mut older = sonnet();
		older.model.model_slug = "claude-sonnet-4-6".into();
		let request = chat.request(older).await;
		roles(&request).xpect_eq(vec!["user".to_string()]);
		request
			.to_json_string()
			.xpect_contains("<system>speak French</system>");
		// nor may one stand before what a person says
		chat.say(ANN, "bonjour");
		chat.say(CLAUDE, "salut");
		let request = chat.request(sonnet()).await;
		roles(&request)
			.xpect_eq(["user", "assistant", "user"].map(String::from).to_vec());
		messages(&request)[2]
			.to_json_string()
			.xpect_contains("Nothing has been posted since.");
	}

	/// Each file goes as the block its type takes, one the api takes no bytes
	/// of as the line naming it.
	#[beet_core::test]
	async fn sends_each_file_as_its_kind() {
		let mut chat = Chat::new(sonnet(), []).await;
		let thread = chat.thread();
		for (media_type, bytes, stem) in [
			(MediaType::Png, "cat", "cat"),
			(MediaType::Pdf, "pdf", "paper"),
			(MediaType::Markdown, "# notes", "notes"),
			(MediaType::Bytes, "\0\u{1}", "blob"),
		] {
			chat.push(AgentPost::new_media(
				ANN,
				thread,
				media_type,
				bytes.as_bytes().to_vec(),
				Some(stem.into()),
				PostStatus::Completed,
			));
		}
		chat.push(AgentPost::new_url(
			ANN,
			thread,
			"https://example.com/cat.png",
			MediaType::Png,
			None,
			PostStatus::Completed,
		));
		let request = chat.request(sonnet()).await;
		let [message] = messages(&request).try_into().unwrap();
		// after the note of who joined
		let blocks = &message.field("content").unwrap().as_list().unwrap()[1..];
		blocks[0].clone().xpect_eq(value!({
			"type": "image",
			"source": {"type": "base64", "data": "Y2F0", "media_type": "image/png"}
		}));
		blocks[1].clone().xpect_eq(value!({
			"type": "document",
			"source": {
				"type": "base64", "data": "cGRm", "media_type": "application/pdf"
			},
			"title": "paper.pdf"
		}));
		blocks[2].to_json_string().xpect_contains("# notes");
		blocks[3]
			.to_json_string()
			.xpect_contains(r#""type":"text""#)
			.xpect_contains("blob");
		blocks[4].clone().xpect_eq(value!({
			"type": "image",
			"source": {"type": "url", "url": "https://example.com/cat.png"}
		}));
	}

	/// A tool's files go within its result, an empty text as the line naming
	/// it: the api refuses an empty text block.
	#[beet_core::test]
	async fn sends_a_tools_files_within_its_result() {
		let mut chat = Chat::new(sonnet(), []).await;
		let thread = chat.thread();
		chat.say(ANN, "look");
		let look = chat.push(AgentPost::new_function_call(
			CLAUDE,
			thread,
			"look",
			"toolu_1",
			"{}",
			PostStatus::Completed,
		));
		let file = |media_type: MediaType, bytes: &str, stem: &str| {
			(
				MediaBytes::new(media_type, bytes.as_bytes().to_vec()),
				Some(stem.to_string()),
			)
		};
		chat.push(AgentPost::new_function_call_output_files(
			CLAUDE,
			thread,
			look,
			"toolu_1",
			"",
			vec![
				file(MediaType::Png, "cat", "cat"),
				file(MediaType::Markdown, "", "empty"),
				file(MediaType::Png, &"x".repeat(8_000_000), "vast"),
			],
			PostStatus::Completed,
		));
		let request = chat.request(sonnet()).await;
		let messages = messages(&request);
		let result = messages
			.last()
			.unwrap()
			.field("content")
			.unwrap()
			.as_list()
			.unwrap()[0]
			.clone();
		let content = result.field("content").unwrap().as_list().unwrap();
		content.len().xpect_eq(2);
		content[0]
			.to_json_string()
			.xpect_contains("cat.png")
			.xpect_contains("empty.md")
			.xpect_contains("vast.png");
		content[1].clone().xpect_eq(value!({
			"type": "image",
			"source": {"type": "base64", "data": "Y2F0", "media_type": "image/png"}
		}));
	}

	/// Each model is sent what its own pages say it takes.
	#[beet_core::test]
	async fn sends_each_model_what_it_takes() {
		let mut chat = Chat::new(sonnet(), []).await;
		chat.say(ANN, "hi");
		for (model, thinks, effort) in [
			("claude-opus-4-7", true, Some("xhigh")),
			("claude-sonnet-4-6", true, Some("high")),
			("claude-haiku-4-5", false, None),
			("claude-to-come", false, Some("xhigh")),
		] {
			let mut streamer =
				sonnet().with_reasoning_effort(ReasoningEffort::Xhigh);
			streamer.model.model_slug = model.into();
			let request = chat.request(streamer).await;
			request.get("thinking").is_some().xpect_eq(thinks);
			request
				.get("output_config")
				.map(|config| config.field("effort").unwrap().clone())
				.xpect_eq(effort.map(Value::from));
			request.get("fallbacks").is_none().xpect_true();
		}
	}

	/// A page says it knows its key is readable, which the api asks of it.
	#[cfg(target_arch = "wasm32")]
	#[beet_core::test]
	fn a_page_says_its_key_is_readable() {
		sonnet()
			.request(&Value::Null)
			.unwrap()
			.headers
			.first_raw("anthropic-dangerous-direct-browser-access")
			.xpect_eq(Some("true"));
	}

	/// The request as it is sent, its answer read whole and streamed, and an
	/// answer refused before it began.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn speaks_to_a_server() {
		let received = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
		let heard = received.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let heard = heard.clone();
				async move {
					let header = |name: &str| {
						request
							.headers
							.first_raw(name)
							.unwrap_or_default()
							.to_string()
					};
					let headers = [
						"x-api-key",
						"authorization",
						"anthropic-version",
						"anthropic-beta",
					]
					.map(header)
					.join("|");
					let path = request.url().path_string();
					let body =
						request.deserialize::<Value>().await.unwrap();
					heard.lock().unwrap().push((headers, body.to_json_string()));
					match (path.as_str(), body.get("stream")) {
						("/refused", _) => Response::from_status_body(
							StatusCode::BAD_REQUEST,
							r#"{"type":"error","error":{"type":"invalid_request_error","message":"no such model"}}"#,
							MediaType::Json,
						),
						(_, Some(_)) => Response::ok_text(answer(
							"msg_1",
							[text("streamed")],
							ended("end_turn"),
						))
						.with_content_type(MediaType::EventStream),
						_ => Response::ok_text(WHOLE)
							.with_content_type(MediaType::Json),
					}
				}
			},
		))
		.await;
		let secrets = SecretStore::new(MemorySecretStore::default());
		secrets
			.overwrite(
				&SecretRef::new(AnthropicProvider::AUTH_ENV),
				"a-test-key",
				None,
				None,
			)
			.await
			.unwrap();
		let at = |path: &str| {
			let mut streamer = sonnet();
			streamer.model.url = format!("{url}{path}").into();
			streamer
		};
		for (streamer, kind, said) in [
			(at("/v1/messages"), PostKind::Text, "streamed"),
			(
				at("/v1/messages").without_streaming(),
				PostKind::Text,
				"Start with bounds checks on every copy into a buffer.",
			),
			(at("/refused"), PostKind::Error, "no such model"),
		] {
			let mut chat = Chat::new(sonnet(), []).await;
			chat.app
				.world_mut()
				.entity_mut(chat.claude)
				.remove::<(Scripted, Action<(), Outcome>)>()
				.insert((streamer, secrets.clone()));
			chat.say(ANN, "hi");
			chat.app
				.world_mut()
				.entity_mut(chat.claude)
				.call::<(), Outcome>(())
				.await
				.unwrap();
			let (last, text, _) = chat.claude_posts().pop().unwrap();
			last.xpect_eq(kind);
			text.xpect_contains(said);
		}
		let received = received.lock().unwrap();
		received.len().xpect_eq(3);
		for (headers, _) in received.iter() {
			headers.as_str().xpect_eq(
				"a-test-key||2026-10-21|server-side-fallback-2026-07-01,thinking-binding-controls-2026-08-01",
			);
		}
		received[1]
			.1
			.as_str()
			.xpect_contains(r#""max_tokens":16000"#)
			.xnot()
			.xpect_contains("eager_input_streaming");
	}

	/// The fallback page's own whole response, its cache counts filled in.
	const WHOLE: &str = r#"{
		"id": "msg_01XFDUDYJgAACzvnptvVoYEL",
		"type": "message",
		"role": "assistant",
		"model": "FALLBACK_MODEL_ID",
		"content": [
			{
				"type": "fallback",
				"from": { "model": "claude-opus-5-5" },
				"to": { "model": "FALLBACK_MODEL_ID" },
				"trigger": { "type": "refusal", "category": "cyber" }
			},
			{
				"type": "text",
				"text": "Start with bounds checks on every copy into a buffer."
			}
		],
		"stop_reason": "end_turn",
		"stop_sequence": null,
		"stop_details": null,
		"usage": {
			"input_tokens": 12,
			"output_tokens": 264,
			"cache_read_input_tokens": 300,
			"cache_creation_input_tokens": 100
		}
	}"#;

	/// A whole response is its posts in their final state, the tokens written
	/// to and read from the cache counted among its input.
	#[beet_core::test]
	fn reads_a_whole_response() {
		let partial = MessagesReader::new(&sonnet().model, default())
			.read_whole(&json_ext::from_str(WHOLE).unwrap())
			.unwrap();
		partial
			.model_slug
			.xpect_eq(Some("FALLBACK_MODEL_ID".into()));
		partial.token_usage.xpect_eq(Some(TokenUsage {
			input_tokens: 412,
			output_tokens: 264,
			total_tokens: 676,
			cached_input_tokens: Some(300),
			reasoning_tokens: None,
		}));
		partial.posts.len().xpect_eq(2);
		partial.posts[1]
			.content
			.clone()
			.xpect_eq(PartialContent::TextDone {
				text: "Start with bounds checks on every copy into a buffer."
					.into(),
				logprobs: Vec::new(),
			});
	}

	/// A streamed count left out or null stays as the response began with it.
	#[beet_core::test]
	fn keeps_a_streamed_cached_count() {
		let mut reader = MessagesReader::new(&sonnet().model, default());
		let mut usage = None;
		for event in [
			r#"{"type": "message_start", "message": {"id": "msg_1", "type": "message", "role": "assistant", "content": [], "model": "claude-sonnet-5-6", "stop_reason": null, "stop_sequence": null, "usage": {"input_tokens": 12, "cache_read_input_tokens": 300, "cache_creation_input_tokens": 100, "output_tokens": 1}}}"#,
			r#"{"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null}, "usage": {"input_tokens": 12, "cache_read_input_tokens": null, "output_tokens": 15}}"#,
			r#"{"type": "message_stop"}"#,
		] {
			usage = reader.read(event).unwrap().unwrap().token_usage;
		}
		usage.xpect_eq(Some(TokenUsage {
			input_tokens: 412,
			output_tokens: 15,
			total_tokens: 427,
			cached_input_tokens: Some(300),
			reasoning_tokens: None,
		}));
	}

	/// The streaming page's own thinking example, the usage it elides filled
	/// in.
	#[beet_core::test]
	fn keeps_thinking_as_it_was_written() {
		let mut reader = MessagesReader::new(&sonnet().model, default());
		let mut posts = Vec::new();
		for event in [
			r#"{"type": "message_start", "message": {"id": "msg_01...", "type": "message", "role": "assistant", "content": [], "model": "claude-opus-5-6", "stop_reason": null, "stop_sequence": null, "usage": {"input_tokens": 25, "output_tokens": 1}}}"#,
			r#"{"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "", "signature": ""}}"#,
			r#"{"type": "content_block_delta", "index": 0, "delta": {"type": "thinking_delta", "thinking": "I need to plan."}}"#,
			r#"{"type": "content_block_delta", "index": 0, "delta": {"type": "signature_delta", "signature": "EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiMOYds..."}}"#,
			r#"{"type": "content_block_stop", "index": 0}"#,
			r#"{"type": "message_delta", "delta": {"stop_reason": "end_turn", "stop_sequence": null}}"#,
			r#"{"type": "message_stop"}"#,
		] {
			posts.extend(
				reader
					.read(event)
					.unwrap()
					.map(|partial| partial.posts)
					.unwrap_or_default(),
			);
		}
		reader.is_done().xpect_true();
		let PartialContent::ReasoningContent {
			text,
			replay: Some(replay),
		} = posts.pop().unwrap().content
		else {
			panic!("the thinking was not kept");
		};
		text.xpect_eq("I need to plan.");
		replay.block.xpect_eq(value!({
			"type": "thinking",
			"thinking": "I need to plan.",
			"signature": "EqQBCgIYAhIM1gbcDa9GJwZA2b3hGgxBdjrkzLoky3dl1pkiMOYds..."
		}));
	}
}
