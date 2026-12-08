use crate::o11s::ReasoningEffort;
use crate::o11s::request::Input;
use crate::o11s::request::ReasoningParam;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use futures::Stream;

use std::pin::Pin;
use std::task::Context;
use std::task::Poll;

#[derive(Debug, Clone, Component, Serialize, Deserialize, Reflect)]
#[reflect(Serialize, Deserialize, Component)]
#[require(Action<(),Outcome> = Self::default_action())]
pub struct O11sStreamer {
	model: ModelDef,
	/// Whether to use streaming mode.
	stream: bool,
	/// Whether to find the previous response if it exists in the thread,
	/// and attempt to pick up where it left off. This should be disabled
	/// for providers who ignore it or are stateless between calls, like ollama.
	use_previous_response_id: bool,
	/// System instructions to include with each request.
	instructions: Option<String>,
	reasoning: Option<ReasoningParam>,
}

impl DefaultAction<(), Outcome> for O11sStreamer {
	fn default_action() -> Action<(), Outcome> {
		Action::new_async(O11sStreamer::action)
	}
}

impl IntoAction<Self> for O11sStreamer {
	type In = ();
	type Out = Outcome;
	fn into_action(self) -> Action<(), Outcome> {
		Action::new_async(async move |cx: ActionContext| {
			Self::take_turn(cx.map_input(self)).await
		})
	}
}

impl O11sStreamer {
	pub fn new(model: ModelDef) -> Self {
		Self {
			model,
			stream: true,
			use_previous_response_id: false,
			instructions: None,
			reasoning: None,
		}
	}

	/// Disables streaming mode, returning the full response as a single event.
	pub fn without_streaming(mut self) -> Self {
		self.stream = false;
		self
	}

	/// Sets the instructions for this streamer.
	pub fn with_instructions(
		mut self,
		instructions: impl Into<String>,
	) -> Self {
		self.instructions = Some(instructions.into());
		self
	}

	/// The system instructions sent with each request, if any.
	pub fn instructions(&self) -> Option<&str> { self.instructions.as_deref() }

	pub fn without_reasoning(self) -> Self {
		self.with_reasoning_effort(ReasoningEffort::None)
	}

	/// Pin the reasoning effort sent with each request.
	pub fn with_reasoning_effort(mut self, effort: ReasoningEffort) -> Self {
		self.reasoning = Some(ReasoningParam {
			effort: Some(effort),
			summary: None,
		});
		self
	}

	pub fn with_use_previous_response_id(mut self) -> Self {
		self.use_previous_response_id = true;
		self
	}

	/// Builds an [`o11s::RequestBody`] from the current ECS state.
	pub(crate) async fn build_request(
		&self,
		caller: AsyncEntity,
	) -> Result<(o11s::RequestBody, ActorId, ThreadId, Option<PostId>)> {
		// with_state takes a 'static FnOnce, so move a clone in
		let this = self.clone();
		let blobs = RequestBlobs::for_agent(&caller).await?;

		caller
			.with_state::<ThreadQuery, _>(
				move |actor_entity,
				      query|
				      -> Result<(
					o11s::RequestBody,
					ActorId,
					ThreadId,
					Option<PostId>,
				)> {
					let (_, thread, records) =
						query.thread_and_records(actor_entity)?;
					let agent_id = query.actor_id(actor_entity)?;

					// get last received response meta
					let last_received = if this.use_previous_response_id {
						records.stored_response(
							&agent_id,
							&this.model.provider_slug,
							&this.model.model_slug,
						)
					} else {
						None
					};

					// get input items (from last received if caching)
					let shown = records.shown(..);
					let items = records
						.request_posts(
							&shown,
							&agent_id,
							last_received.map(|(_, meta)| meta),
						)
						.into_iter()
						.xtry_map(|post| {
							o11s_mapper::post_to_o11s_input(
								&agent_id, post, &blobs,
							)
						})?;

					trace!("openresponses items: \n{items:#?}");

					let tools = query
						.tools(actor_entity)?
						.into_iter()
						.map(|(_entity, tool_def)| {
							o11s_mapper::tool_to_function_param(&tool_def)
						})
						.collect::<Vec<_>>();

					// 4. build request body
					let mut req_body = o11s::RequestBody::new(
						this.model.model_slug.to_string(),
					)
					.with_input(Input::Items(items))
					.with_tools(tools)
					.with_stream(this.stream);

					if let Some(tool_choice) = query.tool_choice(actor_entity) {
						req_body = req_body.with_tool_choice(
							o11s_mapper::tool_choice(tool_choice),
						);
					}

					if let Some((_, last)) = last_received {
						req_body = req_body.with_previous_response_id(
							last.response_id.to_string(),
						);
					}
					if let Some(reasoning) = this.reasoning {
						req_body = req_body.with_reasoning(reasoning);
					}

					if let Some(instructions) = this.instructions {
						req_body = req_body.with_instructions(instructions);
					}
					(req_body, agent_id, thread.id(), records.read_through())
						.xok()
				},
			)
			.await
			.flatten()
	}
}

impl PostStreamer for O11sStreamer {
	fn provider_slug(&self) -> &str { &self.model.provider_slug }
	fn model_slug(&self) -> &str { &self.model.model_slug }

	fn stream_posts(
		&self,
		caller: AsyncEntity,
	) -> BoxedFuture<'_, Result<PostStream>> {
		Box::pin(async move {
			let bearer = self.model.bearer(&caller).await?;
			let (req_body, agent, thread, read) =
				self.build_request(caller).await?;

			// 5. build and send request
			let mut request = Request::post(self.model.url.as_str())
				.with_json_body::<o11s::RequestBody>(&req_body)?;
			if let Some(token) = bearer {
				request = request.with_auth_bearer(token.expose());
			}
			let response = request.send().await?.into_result().await?;

			// 6. unify streaming and non-streaming into a single typed stream
			let typed_stream: ResPartialStream = if self.stream {
				let raw_stream = response.event_source_raw().await?;
				Box::pin(O11sSseStream::new(raw_stream))
			} else {
				let res_body = response.json::<o11s::ResponseBody>().await?;
				trace!("Received full response body: {:#?}", res_body);
				// coherse a oneshot into a 'completed' sse event
				let res_partial = o11s_mapper::response_to_partial(res_body)?;
				Box::pin(futures::stream::once(async move { Ok(res_partial) }))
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

/// Parses raw SSE events into typed [`StreamingEvent`](o11s::StreamingEvent) values.
///
/// Handles the `[DONE]` sentinel by cleanly terminating the stream.
struct O11sSseStream<S> {
	inner: S,
	done: bool,
	prev_state: Option<ResponsePartial>,
}

impl<S> O11sSseStream<S> {
	fn new(inner: S) -> Self {
		Self {
			inner,
			done: false,
			prev_state: None,
		}
	}

	/// The message of an `error` event, the provider refusing the request,
	/// ie a tool schema it cannot read.
	fn refusal(event: &Value) -> Option<String> {
		if event.get("type").and_then(|kind| kind.as_str().ok())
			!= Some("error")
		{
			return None;
		}
		event
			.get("error")
			.and_then(|error| error.get("message"))
			.or_else(|| event.get("message"))
			.and_then(|message| message.as_str().ok())
			.unwrap_or("no message")
			.to_string()
			.xsome()
	}
}

impl<S, E> Stream for O11sSseStream<S>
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
				trace!("Received raw SSE event: {:#?}", event);
				if event.data.trim() == "[DONE]" {
					// do not attempt reconnect
					self.done = true;
					return Poll::Ready(None);
				}
				match event.event.as_str().trim() {
					"response.completed"
					| "response.failed"
					| "response.incomplete" => {
						self.done = true;
					}
					_ev => {}
				}
				let ev_result =
					json_ext::from_str::<StreamingEventOrUnknown>(&event.data)
						.map_err(|err| {
							bevyhow!(
								"Failed to parse streaming event: {}\nRaw: {}",
								err,
								event.data
							)
						});

				let ev_result = match ev_result {
					Ok(StreamingEventOrUnknown::Known(ev)) => Ok(ev),
					Ok(StreamingEventOrUnknown::Unknown(ev))
						if let Some(message) = Self::refusal(&ev) =>
					{
						// the provider refused the request and ends the stream
						self.done = true;
						return Poll::Ready(Some(Err(bevyhow!(
							"the provider refused the request: {message}"
						))));
					}
					Ok(StreamingEventOrUnknown::Unknown(ev)) => {
						debug!("Ignoring unknown streaming event: {:#?}", ev);
						// wake immediately: a bare Pending would stall the
						// stream until the transport happens to wake it.
						cx.waker().wake_by_ref();
						return Poll::Pending;
					}
					Err(err) => Err(err),
				};

				// if matches!(ev_result,Ok(o11s::StreamingEvent::ResponseCreated(_)))

				let res_partial = ev_result
					.map(|ev| {
						o11s_mapper::ev_to_response_partial(
							self.prev_state.take(),
							ev,
						)
					})
					.flatten();

				if let Ok(ref partial) = res_partial {
					self.prev_state = Some(partial.clone());
				}

				Poll::Ready(Some(res_partial))
			}
			Poll::Ready(Some(Err(err))) => {
				Poll::Ready(Some(Err(bevyhow!("SSE parse error: {}", err))))
			}
			Poll::Ready(None) => Poll::Ready(None),
			Poll::Pending => Poll::Pending,
		}
	}
}

// handle other events like keepalive
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum StreamingEventOrUnknown {
	Known(o11s::StreamingEvent),
	Unknown(Value),
}

#[cfg(test)]
mod test {
	use super::*;

	/// An event the api documents parses as known, any other json as unknown,
	/// so a keepalive is skipped rather than failing the stream.
	#[beet_core::test]
	fn parses_known_and_unknown_events() {
		json_ext::from_str::<StreamingEventOrUnknown>(
			r#"{"type":"response.output_text.delta","item_id":"msg_1","output_index":0,"content_index":0,"delta":"Hi","sequence_number":3,"logprobs":[]}"#,
		)
		.unwrap()
		.xmap(|ev| matches!(ev, StreamingEventOrUnknown::Known(_)))
		.xpect_true();
		json_ext::from_str::<StreamingEventOrUnknown>(
			r#"{"type":"keepalive","sequence_number":4}"#,
		)
		.unwrap()
		.xmap(|ev| match ev {
			StreamingEventOrUnknown::Unknown(value) => value,
			StreamingEventOrUnknown::Known(_) => Value::Null,
		})
		.xpect_eq(value!({ "type": "keepalive", "sequence_number": 4 }));
	}

	/// A provider's `error` event fails the stream with its message, so a
	/// turn reports the refusal rather than ending empty and being taken
	/// again.
	#[beet_core::test]
	fn an_error_event_fails_the_stream() {
		let event = |data: &str| {
			Ok::<_, String>(beet_net::exports::eventsource_stream::Event {
				event: "error".into(),
				data: data.into(),
				id: String::new(),
				retry: None,
			})
		};
		let mut stream = O11sSseStream::new(futures::stream::iter([event(
			r#"{"type":"error","error":{"message":"Invalid schema for function 'eval__rows'","type":"invalid_request_error"}}"#,
		)]));
		async_ext::block_on(futures::StreamExt::next(&mut stream))
			.unwrap()
			.unwrap_err()
			.to_string()
			.xpect_contains("Invalid schema for function 'eval__rows'");
		async_ext::block_on(futures::StreamExt::next(&mut stream)).xpect_none();
	}
}
