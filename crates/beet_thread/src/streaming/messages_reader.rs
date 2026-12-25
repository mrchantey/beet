//! Reads the answer of Anthropic's Messages API, streamed or whole, into the
//! posts it wrote ([`MessagesReader`]).
use crate::prelude::*;
use crate::streaming::messages_mapper;
use crate::streaming::messages_mapper::PromptPrefix;
use anthropic::types::beta::messages::*;
use beet_core::prelude::*;
use futures_lite::Stream;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;

/// The state of one response as its events arrive, each read into the posts it
/// made or changed ([`Self::read`]).
///
/// How a response ends decides what becomes of its posts, and only its
/// `message_stop` says it has:
///
/// | ended by | posts |
/// | --- | --- |
/// | its turn, or a stop sequence | completed |
/// | tool calls | the calls completed, so they are run |
/// | a limit, of tokens, context or time | the last text and every call interrupted, an empty text where neither was written |
/// | a refusal | the same, then a `refusal` post saying why |
/// | an `error` event, or no `message_stop` | an error, which the turn posts |
pub(crate) struct MessagesReader {
	provider_slug: SmolStr,
	/// The model the request asked.
	model_slug: SmolStr,
	/// What the response was written behind.
	prefix: PromptPrefix,
	response_id: String,
	/// The model writing the response now.
	answering: Option<SmolStr>,
	usage: Option<TokenUsage>,
	/// The blocks being written, by index.
	open: HashMap<i64, OpenBlock>,
	/// The blocks written, as they are sent back.
	written: Vec<BetaContentBlockParam>,
	/// The calls written, none run before the response ends.
	calls: Vec<PostPartial>,
	/// The last post written, if a text.
	last_text: Option<PostPartial>,
	stop: Option<(BetaStopReason, Option<BetaStopDetails>)>,
	is_done: bool,
}

/// A block partway through being written.
enum OpenBlock {
	Text(String),
	Thinking {
		thinking: String,
		signature: String,
	},
	Call {
		id: String,
		name: String,
		arguments: String,
	},
}

impl MessagesReader {
	/// A reader of the answer to the request `model` was sent, holding
	/// `prefix`.
	pub fn new(model: &ModelDef, prefix: PromptPrefix) -> Self {
		Self {
			provider_slug: model.provider_slug.clone(),
			model_slug: model.model_slug.clone(),
			prefix,
			response_id: default(),
			answering: None,
			usage: None,
			open: default(),
			written: default(),
			calls: default(),
			last_text: None,
			stop: None,
			is_done: false,
		}
	}

	/// Read a whole response, each of its posts in its final state.
	pub fn read_whole(mut self, message: &Value) -> Result<ResponsePartial> {
		let message = message.clone().into_serde::<BetaMessage>()?;
		let mut posts = Vec::<PostPartial>::new();
		self.begin(&message);
		for (index, block) in message.content.iter().enumerate() {
			let index = index as i64;
			posts.extend(self.start(index, &Value::from_serde(block)?)?);
			posts.extend(self.close(index)?);
		}
		self.stop = message
			.stop_reason
			.clone()
			.map(|reason| (reason, message.stop_details.clone()));
		// the end settles a post already written
		for post in self.end()? {
			match posts.iter_mut().find(|other| other.key == post.key) {
				Some(other) => *other = post,
				None => posts.push(post),
			}
		}
		self.partial(posts).xok()
	}

	/// Read one event of a streamed response, `None` for one that changes
	/// nothing, ie a `ping`.
	pub fn read(&mut self, event: &str) -> Result<Option<ResponsePartial>> {
		let event = Value::parse_json(event)?;
		if messages_mapper::kind_of(&event) == Some("error") {
			let error = event.get("error");
			let field = |name: &str| {
				error?.get(name)?.as_str().ok().map(str::to_string)
			};
			bevybail!(
				"{}: {}",
				field("type").unwrap_or_else(|| "error".into()),
				field("message").unwrap_or_else(|| "no message".into())
			);
		}
		let posts =
			match event.clone().into_serde::<BetaMessageStreamEvent>()? {
				BetaMessageStreamEvent::MessageStart(start) => {
					self.begin(&start.message);
					Vec::new()
				}
				BetaMessageStreamEvent::ContentBlockStart(start) => {
					self.start(start.index, event.field("content_block")?)?
				}
				BetaMessageStreamEvent::ContentBlockDelta(delta) => {
					self.append(delta.index, &delta.delta)
				}
				BetaMessageStreamEvent::ContentBlockStop(stop) => {
					self.close(stop.index)?
				}
				BetaMessageStreamEvent::MessageDelta(delta) => {
					if let Some(usage) = &delta.usage {
						self.update_usage(usage);
					}
					if let Some(reason) = &delta.delta.stop_reason {
						self.stop = Some((
							reason.clone(),
							delta.delta.stop_details.clone(),
						));
					}
					Vec::new()
				}
				BetaMessageStreamEvent::MessageStop(_) => self.end()?,
				_ => return Ok(None),
			};
		self.partial(posts).xsome().xok()
	}

	/// Whether the response has ended.
	pub fn is_done(&self) -> bool { self.is_done }

	fn begin(&mut self, message: &BetaMessage) {
		self.response_id = message.id.clone();
		self.answering = Some(message.model.to_string().into());
		let usage = &message.usage;
		self.usage = Self::usage(
			usage.input_tokens,
			usage.cache_creation_input_tokens,
			usage.cache_read_input_tokens,
			usage.output_tokens,
			usage
				.output_tokens_details
				.as_ref()
				.map(|details| details.thinking_tokens),
		)
		.xsome();
	}

	/// Begin the block at `index`, or write one that arrives whole.
	fn start(&mut self, index: i64, block: &Value) -> Result<Vec<PostPartial>> {
		let text = |name: &str| {
			block
				.get(name)
				.and_then(|value| value.as_str().ok())
				.unwrap_or_default()
				.to_string()
		};
		let open = match messages_mapper::kind_of(block) {
			Some("text") => OpenBlock::Text(text("text")),
			Some("thinking") => OpenBlock::Thinking {
				thinking: text("thinking"),
				signature: text("signature"),
			},
			Some("tool_use") => OpenBlock::Call {
				id: text("id"),
				name: text("name"),
				// streamed after an empty input, else given here
				arguments: match block.get("input") {
					Some(Value::Map(input)) if !input.is_empty() => {
						Value::Map(input.clone()).to_json_string()
					}
					_ => String::new(),
				},
			},
			Some("redacted_thinking") => {
				let post = self.reasoning(index, String::new(), block)?;
				return vec![post].xok();
			}
			Some("fallback") => {
				return vec![self.fall_back(index, block)?].xok();
			}
			// one no request of ours asks for
			_ => return Vec::new().xok(),
		};
		let posts = match &open {
			OpenBlock::Call { id, name, .. } => {
				self.last_text = None;
				vec![Self::call(id, name, "", PostStatus::InProgress)]
			}
			_ => Vec::new(),
		};
		self.open.insert(index, open);
		posts.xok()
	}

	/// Append to the block at `index`.
	fn append(
		&mut self,
		index: i64,
		delta: &BetaContentBlockDelta,
	) -> Vec<PostPartial> {
		let key = self.key(index);
		let content = match (self.open.get_mut(&index), delta) {
			(
				Some(OpenBlock::Text(text)),
				BetaContentBlockDelta::Text(delta),
			) => {
				text.push_str(&delta.text);
				match delta.text.is_empty() {
					true => return Vec::new(),
					false => PartialContent::Delta(delta.text.clone()),
				}
			}
			(
				Some(OpenBlock::Thinking { thinking, .. }),
				BetaContentBlockDelta::Thinking(delta),
			) => {
				thinking.push_str(&delta.thinking);
				match delta.thinking.is_empty() {
					true => return Vec::new(),
					false => PartialContent::ReasoningContent(thinking.clone()),
				}
			}
			(
				Some(OpenBlock::Thinking { signature, .. }),
				BetaContentBlockDelta::Signature(delta),
			) => {
				signature.push_str(&delta.signature);
				return Vec::new();
			}
			(
				Some(OpenBlock::Call { arguments, .. }),
				BetaContentBlockDelta::InputJson(delta),
			) => {
				arguments.push_str(&delta.partial_json);
				return Vec::new();
			}
			_ => return Vec::new(),
		};
		vec![PostPartial {
			key,
			status: PostStatus::InProgress,
			content,
		}]
	}

	/// Finish the block at `index`.
	fn close(&mut self, index: i64) -> Result<Vec<PostPartial>> {
		let post = match self.open.remove(&index) {
			// the api refuses an empty text sent back
			Some(OpenBlock::Text(text)) if text.trim().is_empty() => {
				return Vec::new().xok();
			}
			Some(OpenBlock::Text(text)) => {
				self.written.push(BetaContentBlockParam::text(text.clone()));
				let post = self.text(index, text, PostStatus::Completed);
				self.last_text = Some(post.clone());
				post
			}
			Some(OpenBlock::Thinking {
				thinking,
				signature,
			}) => {
				let block = value!({
					"type": "thinking",
					"thinking": thinking.clone(),
					"signature": signature
				});
				self.reasoning(index, thinking, &block)?
			}
			Some(OpenBlock::Call {
				id,
				name,
				arguments,
			}) => {
				let arguments = match arguments.trim().is_empty() {
					true => "{}".to_string(),
					false => arguments,
				};
				self.written.push(
					messages_mapper::tool_use_block(&id, &name, &arguments)?
						.into(),
				);
				let post =
					Self::call(&id, &name, &arguments, PostStatus::InProgress);
				self.calls.push(post.clone());
				post
			}
			None => return Vec::new().xok(),
		};
		vec![post].xok()
	}

	/// End the response, settling the posts its [`BetaStopReason`] decides.
	fn end(&mut self) -> Result<Vec<PostPartial>> {
		self.is_done = true;
		let Some((reason, details)) = self.stop.take() else {
			bevybail!("the response ended without saying why");
		};
		// a block the stop cut short is never closed
		let mut open = self.open.keys().copied().collect::<Vec<_>>();
		open.sort_unstable();
		let mut posts = Vec::new();
		for index in open {
			match self.open.remove(&index) {
				Some(OpenBlock::Text(text)) if !text.trim().is_empty() => {
					self.last_text =
						Some(self.text(index, text, PostStatus::Completed));
					posts.extend(self.last_text.clone());
				}
				Some(OpenBlock::Thinking { thinking, .. })
					if !thinking.is_empty() =>
				{
					posts.push(PostPartial {
						key: self.key(index),
						status: PostStatus::Interrupted,
						content: PartialContent::ReasoningContent(thinking),
					});
				}
				Some(OpenBlock::Call {
					id,
					name,
					arguments,
				}) => self.calls.push(Self::call(
					&id,
					&name,
					&arguments,
					PostStatus::InProgress,
				)),
				_ => {}
			}
		}
		let status = match reason {
			BetaStopReason::EndTurn
			| BetaStopReason::StopSequence
			| BetaStopReason::ToolUse => PostStatus::Completed,
			BetaStopReason::SchemaEnforcementFailed => bevybail!(
				"the response did not match its tools' schemas, so none of it is used"
			),
			_ => PostStatus::Interrupted,
		};
		// a call is only whole where the response stopped for it
		let call_status = match reason {
			BetaStopReason::ToolUse => PostStatus::Completed,
			_ => PostStatus::Interrupted,
		};
		let is_unsaid = self.last_text.is_none() && self.calls.is_empty();
		posts.extend(self.calls.drain(..).map(|call| PostPartial {
			status: call_status,
			..call
		}));
		if status == PostStatus::Interrupted {
			if let Some(text) = self.last_text.take() {
				posts.retain(|post| post.key != text.key);
				posts.push(PostPartial { status, ..text });
			} else if is_unsaid && reason != BetaStopReason::Refusal {
				// cut short while thinking, which a refusal's post says itself
				posts.push(PostPartial {
					key: PostPartialKey::Single {
						responses_id: format!("{}-unsaid", self.response_id),
					},
					status,
					content: PartialContent::TextDone {
						text: String::new(),
						logprobs: Vec::new(),
					},
				});
			}
		}
		if reason == BetaStopReason::Refusal {
			posts.push(self.refusal(details));
		}
		posts.xok()
	}

	/// The post saying why the response was refused.
	fn refusal(&self, details: Option<BetaStopDetails>) -> PostPartial {
		let (category, explanation) = match details {
			Some(BetaStopDetails::Refusal(details)) => (
				details.category.map(|category| category.to_string()),
				details.explanation,
			),
			_ => (None, None),
		};
		let refusal = match (explanation, category) {
			(Some(explanation), _) if !explanation.is_empty() => explanation,
			(_, Some(category)) => {
				format!("The model declined to answer: {category}")
			}
			_ => "The model declined to answer".to_string(),
		};
		PostPartial {
			key: PostPartialKey::Single {
				responses_id: format!("{}-refusal", self.response_id),
			},
			status: PostStatus::Completed,
			content: PartialContent::RefusalDone { refusal },
		}
	}

	/// The model writing the response refused, and another takes over.
	fn fall_back(&mut self, index: i64, block: &Value) -> Result<PostPartial> {
		let model = |role: &str| {
			block
				.get(role)
				.and_then(|info| info.get("model")?.as_str().ok())
				.unwrap_or("another model")
				.to_string()
		};
		let text = format!(
			"{} declined, {} answered instead",
			model("from"),
			model("to")
		);
		self.answering = Some(model("to").into());
		// only the text before it is sent back
		self.written.retain(|block| {
			matches!(
				block,
				BetaContentBlockParam::Text(_)
					| BetaContentBlockParam::Fallback(_)
			)
		});
		self.reasoning(index, text, block)
	}

	/// The post of a block sent back as it was written.
	fn reasoning(
		&mut self,
		index: i64,
		text: String,
		block: &Value,
	) -> Result<PostPartial> {
		let replay = ReasoningReplay {
			provider_slug: self.provider_slug.clone(),
			model_slug: self.model_slug.clone(),
			prefix: self.prefix.answered(&self.written)?,
			block: block.clone(),
		};
		self.written.push(messages_mapper::param_of(block)?);
		PostPartial {
			key: self.key(index),
			status: PostStatus::Completed,
			content: PartialContent::Reasoning { text, replay },
		}
		.xok()
	}

	fn text(
		&self,
		index: i64,
		text: String,
		status: PostStatus,
	) -> PostPartial {
		PostPartial {
			key: self.key(index),
			status,
			content: PartialContent::TextDone {
				text,
				logprobs: Vec::new(),
			},
		}
	}

	fn call(
		id: &str,
		name: &str,
		arguments: &str,
		status: PostStatus,
	) -> PostPartial {
		PostPartial {
			key: PostPartialKey::Single {
				responses_id: id.to_string(),
			},
			status,
			content: PartialContent::FunctionCall {
				name: name.to_string(),
				call_id: id.to_string(),
				arguments: arguments.to_string(),
			},
		}
	}

	fn key(&self, index: i64) -> PostPartialKey {
		PostPartialKey::Content {
			responses_id: self.response_id.clone(),
			content_index: index as u32,
		}
	}

	/// A partial of the response as it stands, holding `posts`.
	fn partial(&self, posts: Vec<PostPartial>) -> ResponsePartial {
		ResponsePartial {
			response_id: self.response_id.clone(),
			response_stored: false,
			model_slug: self.answering.clone(),
			status: match self.is_done {
				true => ResponseStatus::Completed,
				false => ResponseStatus::InProgress,
			},
			token_usage: self.usage,
			posts,
		}
	}

	/// Replace the counts `usage` gives, each the response's total so far.
	fn update_usage(&mut self, usage: &BetaMessageDeltaUsage) {
		let Some(before) = self.usage else {
			return;
		};
		let thinking = usage
			.output_tokens_details
			.as_ref()
			.map(|details| details.thinking_tokens);
		let mut after = match usage.input_tokens {
			Some(input) => Self::usage(
				input,
				usage.cache_creation_input_tokens,
				usage.cache_read_input_tokens,
				usage.output_tokens,
				thinking,
			),
			None => TokenUsage {
				output_tokens: usage.output_tokens as u32,
				total_tokens: before.input_tokens + usage.output_tokens as u32,
				reasoning_tokens: thinking.map(|tokens| tokens as u32),
				..before
			},
		};
		after.reasoning_tokens =
			after.reasoning_tokens.or(before.reasoning_tokens);
		self.usage = Some(after);
	}

	/// A response's usage. The api counts the tokens written to and read from
	/// its cache apart from the rest of the input, a [`TokenUsage`] among it.
	fn usage(
		input: i64,
		cache_created: Option<i64>,
		cache_read: Option<i64>,
		output: i64,
		thinking: Option<i64>,
	) -> TokenUsage {
		let input = (input
			+ cache_created.unwrap_or_default()
			+ cache_read.unwrap_or_default()) as u32;
		TokenUsage {
			input_tokens: input,
			output_tokens: output as u32,
			total_tokens: input + output as u32,
			cached_input_tokens: cache_read.map(|tokens| tokens as u32),
			reasoning_tokens: thinking.map(|tokens| tokens as u32),
		}
	}
}

/// The events of a streamed response, each read by a [`MessagesReader`].
pub(crate) struct MessagesSseStream<S> {
	inner: S,
	reader: MessagesReader,
	is_failed: bool,
}

impl<S> MessagesSseStream<S> {
	pub fn new(inner: S, reader: MessagesReader) -> Self {
		Self {
			inner,
			reader,
			is_failed: false,
		}
	}
}

impl<S, E> Stream for MessagesSseStream<S>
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
		if self.is_failed || self.reader.is_done() {
			return Poll::Ready(None);
		}
		let result = loop {
			match std::task::ready!(Pin::new(&mut self.inner).poll_next(cx)) {
				Some(Ok(event)) => {
					trace!("Received messages SSE event: {event:#?}");
					match self.reader.read(&event.data).transpose() {
						Some(result) => break result,
						None => continue,
					}
				}
				Some(Err(err)) => {
					break Err(bevyhow!("Messages SSE error: {err}"));
				}
				None => {
					break Err(bevyhow!(
						"the response's stream ended before the response did"
					));
				}
			}
		};
		self.is_failed = result.is_err();
		Poll::Ready(Some(result))
	}
}
