//! Reads the answer of Anthropic's Messages API, streamed or whole, into the
//! posts it wrote ([`MessagesReader`]).
use crate::prelude::*;
use crate::streaming::messages_mapper;
use crate::streaming::messages_mapper::PrefixDigest;
use anthropic::streaming::BetaMessageAccumulator;
use anthropic::types::beta::BetaErrorResponse;
use anthropic::types::beta::messages::*;
use beet_core::prelude::*;
use futures_lite::Stream;
use std::collections::BTreeSet;
use std::pin::Pin;
use std::task::Context;
use std::task::Poll;

/// The state of one response as its events arrive, each read into the posts it
/// made or changed ([`Self::read`]). The message itself is gathered by the
/// `anthropic` crate's own [`BetaMessageAccumulator`].
///
/// How a response ends decides what becomes of its posts, and only its
/// `message_stop` says it has:
///
/// | ended by | posts |
/// | --- | --- |
/// | its turn, or a stop sequence | completed |
/// | tool calls | the calls completed, so they are run |
/// | a limit, of tokens, context or time | every call interrupted and the text it ends on, an empty text where it ends on neither |
/// | a refusal | every call and the text it ends on interrupted, then a [`Refusal`] post saying why |
/// | an `error` event, or no `message_stop` | an error, which the turn posts |
///
/// Where the model asked refuses and another takes over, the calls the first
/// made are interrupted there, whatever the response ends by: the second has
/// not read them, so none is run.
pub(crate) struct MessagesReader {
	provider_slug: SmolStr,
	/// The model the request asked.
	requested_model_slug: SmolStr,
	/// What the response was written behind.
	prefix_digest: PrefixDigest,
	/// A streamed response so far.
	received: BetaMessageAccumulator,
	response_id: String,
	/// The indexes of the blocks still being written.
	open: BTreeSet<i64>,
	/// The blocks written, as they are sent back.
	written: Vec<BetaContentBlockParam>,
	/// The calls written, none run before the response ends.
	calls: Vec<PostPartial>,
	/// The text the response ends on so far, in progress until another block
	/// follows it or the response ends, `None` once one does
	/// ([`Self::finish_text`]).
	last_text: Option<PostPartial>,
	is_done: bool,
}

impl MessagesReader {
	/// A reader of the answer to the request `model` was sent, ending at
	/// `prefix_digest`.
	pub fn new(model: &ModelDef, prefix_digest: PrefixDigest) -> Self {
		Self {
			provider_slug: model.provider_slug.clone(),
			requested_model_slug: model.model_slug.clone(),
			prefix_digest,
			received: BetaMessageAccumulator::new(),
			response_id: default(),
			open: default(),
			written: default(),
			calls: default(),
			last_text: None,
			is_done: false,
		}
	}

	/// Read a whole response, each of its posts in its final state.
	pub fn read_whole(
		mut self,
		message: &BetaMessage,
	) -> Result<ResponsePartial> {
		let mut written = Vec::new();
		self.response_id = message.id.clone();
		for (index, block) in message.content.iter().enumerate() {
			written.extend(self.close(index as i64, block)?);
		}
		written.extend(self.end(message)?);
		// what follows a post settles it
		let mut posts = Vec::<PostPartial>::new();
		for post in written {
			match posts.iter_mut().find(|other| other.key == post.key) {
				Some(other) => *other = post,
				None => posts.push(post),
			}
		}
		Self::partial(message, ResponseStatus::Completed, posts).xok()
	}

	/// Read one event of a streamed response, `None` for one that changes
	/// nothing, ie a `ping`.
	pub fn read(&mut self, event: &str) -> Result<Option<ResponsePartial>> {
		let read = json_ext::from_str::<BetaMessageStreamEvent>(event)?;
		if read.kind() == "error" {
			let error = json_ext::from_str::<BetaErrorResponse>(event)?.error;
			bevybail!(
				"{}: {}",
				error.kind(),
				error.message().unwrap_or("no message")
			);
		}
		self.received.push(&read);
		let posts = match &read {
			BetaMessageStreamEvent::MessageStart(start) => {
				self.response_id = start.message.id.clone();
				Vec::new()
			}
			BetaMessageStreamEvent::ContentBlockStart(start) => {
				self.open.insert(start.index);
				match self.block(start.index) {
					Some(BetaContentBlock::ToolUse(call)) => {
						let call = Self::call(call, "", PostStatus::InProgress);
						self.finish_text().into_iter().chain([call]).collect()
					}
					_ => Vec::new(),
				}
			}
			BetaMessageStreamEvent::ContentBlockDelta(delta) => {
				match self.append(delta) {
					Some(post) => {
						self.finish_text().into_iter().chain([post]).collect()
					}
					None => Vec::new(),
				}
			}
			BetaMessageStreamEvent::ContentBlockStop(stop) => {
				self.open.remove(&stop.index);
				match self.block(stop.index).cloned() {
					Some(block) => self.close(stop.index, &block)?,
					None => Vec::new(),
				}
			}
			BetaMessageStreamEvent::MessageDelta(_) => Vec::new(),
			BetaMessageStreamEvent::MessageStop(_) => {
				let message = std::mem::take(&mut self.received).finish()?;
				let posts = self.end(&message)?;
				return Self::partial(
					&message,
					ResponseStatus::Completed,
					posts,
				)
				.xsome()
				.xok();
			}
			_ => return Ok(None),
		};
		self.received
			.message_so_far()
			.map(|message| {
				Self::partial(message, ResponseStatus::InProgress, posts)
			})
			.xok()
	}

	/// Whether the response has ended.
	pub fn is_done(&self) -> bool { self.is_done }

	/// The block at `index` so far.
	fn block(&self, index: i64) -> Option<&BetaContentBlock> {
		let message = self.received.message_so_far()?;
		message.content.get(usize::try_from(index).ok()?)
	}

	/// The post `event` grew, a call's shown once it is whole.
	fn append(
		&self,
		event: &BetaContentBlockDeltaEvent,
	) -> Option<PostPartial> {
		let content = match (self.block(event.index)?, &event.delta) {
			(BetaContentBlock::Text(_), BetaContentBlockDelta::Text(delta))
				if !delta.text.is_empty() =>
			{
				PartialContent::Delta(delta.text.clone())
			}
			(
				BetaContentBlock::Thinking(block),
				BetaContentBlockDelta::Thinking(delta),
			) if !delta.thinking.is_empty() => PartialContent::ReasoningContent {
				text: block.thinking.clone(),
				replay: None,
			},
			_ => return None,
		};
		PostPartial {
			key: self.key(event.index),
			status: PostStatus::InProgress,
			content,
		}
		.xsome()
	}

	/// The text the response ended on so far, finished as another block
	/// follows it. Until then the response's end may interrupt it, and a
	/// finished post never changes.
	fn finish_text(&mut self) -> Option<PostPartial> {
		self.last_text.take().map(|text| PostPartial {
			status: PostStatus::Completed,
			..text
		})
	}

	/// Write the finished `block` at `index`.
	fn close(
		&mut self,
		index: i64,
		block: &BetaContentBlock,
	) -> Result<Vec<PostPartial>> {
		let mut posts = Vec::new();
		match block {
			// the api refuses an empty text sent back
			BetaContentBlock::Text(block) if block.text.trim().is_empty() => {}
			BetaContentBlock::Text(block) => {
				self.written
					.push(BetaContentBlockParam::text(block.text.clone()));
				posts.extend(self.finish_text());
				posts.push(self.end_on_text(index, &block.text));
			}
			BetaContentBlock::Thinking(thinking) => {
				posts.extend(self.finish_text());
				posts.push(self.reasoning(index, &thinking.thinking, block)?);
			}
			BetaContentBlock::RedactedThinking(_) => {
				posts.extend(self.finish_text());
				posts.push(self.reasoning(index, "", block)?);
			}
			BetaContentBlock::ToolUse(call) => {
				posts.extend(self.finish_text());
				let arguments = Self::arguments(call);
				self.written.push(
					messages_mapper::tool_use_block(
						&call.id, &call.name, &arguments,
					)?
					.into(),
				);
				let post = Self::call(call, &arguments, PostStatus::InProgress);
				self.calls.push(post.clone());
				posts.push(post);
			}
			BetaContentBlock::Fallback(change) => {
				posts.extend(self.finish_text());
				posts.extend(self.change_model(index, change, block)?);
			}
			// one no request of ours asks for
			_ => {}
		}
		posts.xok()
	}

	/// End the response `message`, settling the posts its [`BetaStopReason`]
	/// decides.
	fn end(&mut self, message: &BetaMessage) -> Result<Vec<PostPartial>> {
		self.is_done = true;
		let Some(reason) = &message.stop_reason else {
			bevybail!("the response ended without saying why");
		};
		// a block the stop cut short is never closed
		let mut posts = Vec::new();
		for index in std::mem::take(&mut self.open) {
			match message.content.get(index as usize) {
				Some(BetaContentBlock::Text(block))
					if !block.text.trim().is_empty() =>
				{
					posts.extend(self.finish_text());
					self.end_on_text(index, &block.text);
				}
				Some(BetaContentBlock::Thinking(block)) => {
					posts.extend(self.finish_text());
					if !block.thinking.is_empty() {
						posts.push(PostPartial {
							key: self.key(index),
							status: PostStatus::Interrupted,
							content: PartialContent::ReasoningContent {
								text: block.thinking.clone(),
								replay: None,
							},
						});
					}
				}
				Some(BetaContentBlock::ToolUse(call)) => {
					posts.extend(self.finish_text());
					self.calls.push(Self::call(
						call,
						&Self::arguments(call),
						PostStatus::InProgress,
					))
				}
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
		posts.extend(self.settle_calls(call_status));
		if let Some(text) = self.last_text.take() {
			posts.push(PostPartial { status, ..text });
		} else if status == PostStatus::Interrupted
			&& is_unsaid
			&& reason != &BetaStopReason::Refusal
		{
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
		if reason == &BetaStopReason::Refusal {
			posts.push(self.refusal(message.stop_details.as_ref()));
		}
		posts.xok()
	}

	/// The calls written and not yet settled, each now of `status`.
	fn settle_calls(
		&mut self,
		status: PostStatus,
	) -> impl Iterator<Item = PostPartial> + use<> {
		std::mem::take(&mut self.calls)
			.into_iter()
			.map(move |call| PostPartial { status, ..call })
	}

	/// The post saying why the response was refused.
	fn refusal(&self, details: Option<&BetaStopDetails>) -> PostPartial {
		let (category, explanation) = match details {
			Some(BetaStopDetails::Refusal(details)) => (
				details.category.as_ref().map(ToString::to_string),
				details.explanation.clone(),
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
	fn change_model(
		&mut self,
		index: i64,
		change: &BetaFallbackBlock,
		block: &BetaContentBlock,
	) -> Result<Vec<PostPartial>> {
		let mut posts = self
			.settle_calls(PostStatus::Interrupted)
			.collect::<Vec<_>>();
		// only the text before it is sent back
		self.written.retain(|block| {
			matches!(
				block,
				BetaContentBlockParam::Text(_)
					| BetaContentBlockParam::Fallback(_)
			)
		});
		posts.push(PostPartial {
			key: self.key(index),
			status: PostStatus::Completed,
			content: PartialContent::ModelChanged(ModelChanged {
				from: change.from.model.to_string().into(),
				to: change.to.model.to_string().into(),
				replay: self.replay(block)?.xsome(),
			}),
		});
		posts.xok()
	}

	/// The post of the thinking `block`, of which its model tells `text`.
	fn reasoning(
		&mut self,
		index: i64,
		text: &str,
		block: &BetaContentBlock,
	) -> Result<PostPartial> {
		PostPartial {
			key: self.key(index),
			status: PostStatus::Completed,
			content: PartialContent::ReasoningContent {
				text: text.to_string(),
				replay: self.replay(block)?.xsome(),
			},
		}
		.xok()
	}

	/// Write `block`, sent back as it is.
	fn replay(&mut self, block: &BetaContentBlock) -> Result<PostReplay> {
		let block = Value::from_serde(block)?;
		let replay = PostReplay {
			provider_slug: self.provider_slug.clone(),
			requested_model_slug: self.requested_model_slug.clone(),
			prefix_digest: self.prefix_digest.answered(&self.written)?,
			block: block.clone(),
		};
		self.written.push(messages_mapper::param_of(&block)?);
		replay.xok()
	}

	/// The post of the text at `index`, the one the response ends on so far.
	fn end_on_text(&mut self, index: i64, text: &str) -> PostPartial {
		let post = PostPartial {
			key: self.key(index),
			status: PostStatus::InProgress,
			content: PartialContent::TextDone {
				text: text.to_string(),
				logprobs: Vec::new(),
			},
		};
		self.last_text = Some(post.clone());
		post
	}

	fn call(
		call: &BetaToolUseBlock,
		arguments: &str,
		status: PostStatus,
	) -> PostPartial {
		PostPartial {
			key: PostPartialKey::Single {
				responses_id: call.id.clone(),
			},
			status,
			content: PartialContent::FunctionCall {
				name: call.name.clone(),
				call_id: call.id.clone(),
				arguments: arguments.to_string(),
			},
		}
	}

	/// The arguments of `call` as they were written. The accumulator holds
	/// ones that are no whole json object, ie cut short, as the text it
	/// received under this one key.
	fn arguments(call: &BetaToolUseBlock) -> String {
		call.input
			.get("INVALID_JSON")
			.and_then(|received| received.as_str())
			.map(str::to_string)
			.unwrap_or_else(|| call.input.to_string())
	}

	fn key(&self, index: i64) -> PostPartialKey {
		PostPartialKey::Content {
			responses_id: self.response_id.clone(),
			content_index: index as u32,
		}
	}

	/// A partial of `message` as it stands, holding `posts`.
	fn partial(
		message: &BetaMessage,
		status: ResponseStatus,
		posts: Vec<PostPartial>,
	) -> ResponsePartial {
		ResponsePartial {
			response_id: message.id.clone(),
			response_stored: false,
			model_slug: Some(message.model.to_string().into()),
			status,
			token_usage: Self::usage(&message.usage).xsome(),
			posts,
		}
	}

	/// A response's usage. The api counts the tokens written to and read from
	/// its cache apart from the rest of the input, a [`TokenUsage`] among it.
	fn usage(usage: &BetaUsage) -> TokenUsage {
		let input = (usage.input_tokens
			+ usage.cache_creation_input_tokens.unwrap_or_default()
			+ usage.cache_read_input_tokens.unwrap_or_default())
			as u32;
		let output = usage.output_tokens as u32;
		TokenUsage {
			input_tokens: input,
			output_tokens: output,
			total_tokens: input + output,
			cached_input_tokens: usage
				.cache_read_input_tokens
				.map(|tokens| tokens as u32),
			reasoning_tokens: usage
				.output_tokens_details
				.as_ref()
				.map(|details| details.thinking_tokens as u32),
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
