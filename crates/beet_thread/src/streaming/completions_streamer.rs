//! A [`PostStreamer`] implementation targeting the OpenAI Chat Completions API.
//!
//! Used by providers that support the completions endpoint but not
//! the OpenResponses protocol, ie Gemini.
use crate::o11s::ReasoningEffort;
use crate::prelude::*;
use crate::streaming::completions_mapper;
use async_openai::types::chat::CreateChatCompletionRequest;
use async_openai::types::chat::CreateChatCompletionResponse;
use async_openai::types::chat::CreateChatCompletionStreamResponse;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use futures_lite::Stream;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;

/// Streams responses from an OpenAI-compatible Chat Completions endpoint,
/// mapping them into [`PostStream`] values via
/// [`completions_mapper`].
#[derive(Debug, Clone, Component, Serialize, Deserialize, Reflect)]
#[reflect(Serialize, Deserialize, Component)]
#[require(Action<(),Outcome> = Self::default_action())]
pub struct CompletionsStreamer {
	model: ModelDef,
	/// Whether to use streaming mode.
	stream: bool,
	/// System instructions to include with each request.
	instructions: Option<String>,
	/// Reasoning effort to send with each request, if pinned.
	effort: Option<ReasoningEffort>,
}

impl DefaultAction<(), Outcome> for CompletionsStreamer {
	fn default_action() -> Action<(), Outcome> {
		Action::new_async(CompletionsStreamer::action)
	}
}

impl IntoAction<Self> for CompletionsStreamer {
	type In = ();
	type Out = Outcome;
	fn into_action(self) -> Action<(), Outcome> {
		Action::new_async(async move |cx: ActionContext| {
			Self::take_turn(cx.map_input(self)).await
		})
	}
}

impl CompletionsStreamer {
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

	/// Pin the reasoning effort sent with each request.
	pub fn with_reasoning_effort(mut self, effort: ReasoningEffort) -> Self {
		self.effort = Some(effort);
		self
	}

	/// Builds a [`CreateChatCompletionRequest`] from the current ECS state.
	pub(crate) async fn build_request(
		&self,
		caller: AsyncEntity,
	) -> Result<(
		CreateChatCompletionRequest,
		ActorId,
		ThreadId,
		Option<PostId>,
	)> {
		let this = self.clone();
		let blobs = RequestBlobs::for_agent(&caller).await?;

		caller
			.with_state::<ThreadQuery, _>(
				move |actor_entity,
				      query|
				      -> Result<(
					CreateChatCompletionRequest,
					ActorId,
					ThreadId,
					Option<PostId>,
				)> {
					let (_, thread, records) =
						query.thread_and_records(actor_entity)?;
					let agent_id = query.actor_id(actor_entity)?;

					let mut messages = Vec::new();

					// Inject system instructions as the first message
					if let Some(instructions) = &this.instructions {
						use async_openai::types::chat::*;
						messages.push(
							ChatCompletionRequestMessage::System(
								ChatCompletionRequestSystemMessage {
									content:
										ChatCompletionRequestSystemMessageContent::Text(
											instructions.clone(),
										),
									name: None,
								},
							),
						);
					}

					// Convert the thread's posts to completions messages
					let shown = records.shown(..);
					for post in records.request_posts(&shown, &agent_id, None) {
						messages.extend(
							completions_mapper::post_to_completions_message(
								&agent_id, post, &blobs,
							)?,
						);
					}

					// Collect tools
					let tools = query
						.tools(actor_entity)?
						.into_iter()
						.map(|(_entity, tool_def)| {
							completions_mapper::tool_to_completions_tool(
								&tool_def,
							)
						})
						.collect::<Result<Vec<_>>>()?;

					let tool_choice =
						query.tool_choice(actor_entity).map(|choice| {
							completions_mapper::tool_choice_to_completions(
								choice,
							)
						});

					#[allow(deprecated)]
					let req = CreateChatCompletionRequest {
						model: this.model.model_slug.to_string(),
						messages,
						stream: Some(this.stream),
						tools: if tools.is_empty() {
							None
						} else {
							Some(tools)
						},
						tool_choice,
						stream_options: if this.stream {
							Some(
									async_openai::types::chat::ChatCompletionStreamOptions {
										include_usage: Some(true),
										include_obfuscation: None,
									},
								)
						} else {
							None
						},
						// Defaults for the rest
						modalities: None,
						verbosity: None,
						reasoning_effort: this
							.effort
							.map(completions_mapper::reasoning_effort),
						max_completion_tokens: None,
						frequency_penalty: None,
						presence_penalty: None,
						web_search_options: None,
						top_logprobs: None,
						response_format: None,
						audio: None,
						store: None,
						stop: None,
						logit_bias: None,
						logprobs: None,
						max_tokens: None,
						n: None,
						prediction: None,
						seed: None,
						service_tier: None,
						temperature: None,
						top_p: None,
						parallel_tool_calls: None,
						user: None,
						safety_identifier: None,
						prompt_cache_key: None,
						function_call: None,
						functions: None,
						metadata: None,
					};

					(req, agent_id, thread.id(), records.read_through()).xok()
				},
			)
			.await
			.flatten()
	}
}

impl PostStreamer for CompletionsStreamer {
	fn provider_slug(&self) -> &str { &self.model.provider_slug }
	fn model_slug(&self) -> &str { &self.model.model_slug }

	fn stream_posts(
		&self,
		caller: AsyncEntity,
	) -> BoxedFuture<'_, Result<PostStream>> {
		Box::pin(async move {
			let (req_body, agent, thread, read) =
				self.build_request(caller.clone()).await?;

			let request = Request::post(self.model.url.as_str())
				.with_json_body(&req_body)?;
			let response = self.model.send(&caller, request).await?;

			let typed_stream: ResPartialStream = if self.stream {
				let raw_stream = response.event_source_raw().await?;
				Box::pin(CompletionsSseStream::new(raw_stream))
			} else {
				let res: CreateChatCompletionResponse =
					response.json::<CreateChatCompletionResponse>().await?;
				trace!("Received full completions response: {:#?}", res);
				let partial = completions_mapper::response_to_partial(res)?;
				Box::pin(futures_lite::stream::once(Ok(partial)))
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

// ═══════════════════════════════════════════════════════════════════════
// SSE -> ResponsePartial stream adapter
// ═══════════════════════════════════════════════════════════════════════

/// Parses raw SSE events from a completions streaming endpoint into
/// [`ResponsePartial`] values.
struct CompletionsSseStream<S> {
	inner: S,
	done: bool,
	accumulator: StreamAccumulator,
}

impl<S> CompletionsSseStream<S> {
	fn new(inner: S) -> Self {
		Self {
			inner,
			done: false,
			accumulator: StreamAccumulator::new(),
		}
	}
}

impl<S, E> Stream for CompletionsSseStream<S>
where
	S: Stream<
			Item = std::result::Result<
				beet_net::exports::eventsource_stream::Event,
				E,
			>,
		> + Unpin
		+ Send,
	E: std::fmt::Display,
{
	type Item = Result<ResponsePartial>;

	fn poll_next(
		mut self: Pin<&mut Self>,
		cx: &mut Context<'_>,
	) -> Poll<Option<Self::Item>> {
		if self.done {
			return Poll::Ready(None);
		}
		match Pin::new(&mut self.inner).poll_next(cx) {
			Poll::Ready(Some(Ok(event))) => {
				trace!("Received completions SSE event: {:#?}", event);
				if event.data.trim() == "[DONE]" {
					self.done = true;
					return Poll::Ready(None);
				}

				let chunk = match json_ext::from_str::<
					CreateChatCompletionStreamResponse,
				>(&event.data)
				{
					Ok(chunk) => chunk,
					Err(err) => {
						return Poll::Ready(Some(Err(bevyhow!(
							"Failed to parse completions stream chunk: {}\nRaw: {}",
							err,
							event.data
						))));
					}
				};

				let partial = completions_mapper::stream_chunk_to_partial(
					chunk,
					&mut self.accumulator,
				);

				// Mark done if the response is final
				if let Ok(ref res) = partial {
					if res.is_final() {
						self.done = true;
					}
				}

				Poll::Ready(Some(partial))
			}
			Poll::Ready(Some(Err(err))) => Poll::Ready(Some(Err(bevyhow!(
				"Completions SSE error: {}",
				err
			)))),
			Poll::Ready(None) => Poll::Ready(None),
			Poll::Pending => Poll::Pending,
		}
	}
}

/// What a streamed response has written so far, across its chunks.
/// Each tool call arrives incrementally: the first chunk carries `id`
/// and `name`, subsequent chunks append to `arguments`.
#[derive(Debug, Clone, Default)]
pub struct StreamAccumulator {
	/// The text so far.
	pub text: String,
	/// The refusal so far.
	pub refusal: String,
	/// In-flight tool calls keyed by chunk index.
	pub tool_calls: Vec<AccumulatedToolCall>,
}

/// A single in-progress tool call being assembled from stream deltas.
#[derive(Debug, Clone, Default)]
pub struct AccumulatedToolCall {
	/// The tool call index within the response.
	pub index: u32,
	/// Tool call ID, provided in the first chunk.
	pub id: String,
	/// Function name, provided in the first chunk.
	pub name: String,
	/// Arguments accumulated across deltas.
	pub arguments: String,
	/// Whether its post has been made.
	pub is_open: bool,
}

impl StreamAccumulator {
	pub fn new() -> Self { Self::default() }

	/// Resets state for a new response stream.
	pub fn reset(&mut self) { *self = default(); }

	pub fn get_or_insert(&mut self, index: u32) -> &mut AccumulatedToolCall {
		if let Some(pos) =
			self.tool_calls.iter().position(|tc| tc.index == index)
		{
			&mut self.tool_calls[pos]
		} else {
			self.tool_calls.push(AccumulatedToolCall {
				index,
				..Default::default()
			});
			self.tool_calls.last_mut().unwrap()
		}
	}
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod test {
	use super::*;
	use crate::streaming::request_test;

	/// The posts an agent makes of the streamed `chunks`, each a choice's
	/// `delta` and `finish_reason`.
	async fn answered(
		chunks: impl IntoIterator<Item = (Value, Value)>,
	) -> Vec<(PostKind, String, PostStatus)> {
		let mut events = chunks
			.into_iter()
			.map(|(delta, finish_reason)| {
				let chunk = value!({
					"id": "chatcmpl-1", "object": "chat.completion.chunk",
					"created": 1, "model": "model",
					"choices": [{
						"index": 0, "delta": delta,
						"finish_reason": finish_reason
					}]
				});
				format!("data: {}\n\n", chunk.to_json_string())
			})
			.collect::<String>();
		events.push_str("data: [DONE]\n\n");
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |_: Request| {
				let events = events.clone();
				async move {
					Response::ok_text(events)
						.with_content_type(MediaType::EventStream)
				}
			},
		))
		.await;
		let streamer = CompletionsStreamer::new(ModelDef {
			url: url.into(),
			..request_test::model()
		});
		Post::run_oneshot(children![
			(ThreadActor::user(), children![Post::spawn("hi")]),
			(ThreadActor::agent(), streamer),
		])
		.await
		.unwrap()
		.into_iter()
		.map(|post| {
			(
				post.kind().clone(),
				post.text().unwrap_or_default().to_string(),
				post.status(),
			)
		})
		.collect()
	}

	/// The delta of a call's fragment, named by the first.
	fn call(id: &str, arguments: &str) -> Value {
		match id.is_empty() {
			true => value!({"tool_calls": [
				{"index": 0, "function": {"arguments": arguments}}
			]}),
			false => value!({"tool_calls": [{
				"index": 0, "id": id, "type": "function",
				"function": {"name": "add", "arguments": arguments}
			}]}),
		}
	}

	#[beet_core::test]
	async fn completes_a_finished_answer() {
		answered([
			(value!({"role": "assistant", "content": "Hel"}), Value::Null),
			(value!({"content": "lo"}), Value::Null),
			(value!({}), value!("stop")),
		])
		.await
		.xpect_eq(vec![(
			PostKind::Text,
			"Hello".into(),
			PostStatus::Completed,
		)]);
	}

	#[beet_core::test]
	async fn completes_a_refusal_as_a_refusal() {
		answered([
			(value!({"refusal": "I "}), Value::Null),
			(value!({"refusal": "won't"}), Value::Null),
			(value!({}), value!("stop")),
		])
		.await
		.xpect_eq(vec![(
			PostKind::Refusal,
			"I won't".into(),
			PostStatus::Completed,
		)]);
	}

	/// A call whose arguments arrive in fragments is whole once the response
	/// stops for it, and answered.
	#[beet_core::test]
	async fn gathers_a_call() {
		let posts = answered([
			(call("call_1", ""), Value::Null),
			(call("", r#"{"a":"#), Value::Null),
			(call("", "1}"), Value::Null),
			(value!({}), value!("tool_calls")),
		])
		.await;
		posts[0].clone().xpect_eq((
			PostKind::ToolCall,
			r#"{"a":1}"#.into(),
			PostStatus::Completed,
		));
		posts[1].0.xpect_eq(PostKind::ToolOutput);
	}

	/// A response cut by its token limit leaves its text and its calls
	/// interrupted, whatever of their arguments arrived.
	#[beet_core::test]
	async fn never_runs_a_cut_call() {
		answered([
			(value!({"content": "Adding."}), Value::Null),
			(call("call_1", ""), Value::Null),
			(value!({}), value!("length")),
		])
		.await
		.into_iter()
		.map(|(kind, _, status)| (kind, status))
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			(PostKind::Text, PostStatus::Interrupted),
			(PostKind::ToolCall, PostStatus::Interrupted),
			(PostKind::ToolOutput, PostStatus::Interrupted),
		]);
	}
}
