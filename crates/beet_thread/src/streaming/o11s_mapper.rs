use crate::o11s::ContentPart;
use crate::o11s::FunctionToolParam;
use crate::o11s::MessageRole;
use crate::o11s::ResponseBody;
use crate::o11s::StreamingEvent;
use crate::o11s::request::FunctionCallOutputParam;
use crate::o11s::request::FunctionCallParam;
use crate::o11s::request::FunctionOutputContent;
use crate::o11s::request::InputItem;
use crate::o11s::request::MessageContent;
use crate::o11s::request::MessageParam;
use crate::o11s::streaming::ResponseCompletedEvent;
use crate::o11s::streaming::ResponseCreatedEvent;
use crate::o11s::streaming::ResponseFailedEvent;
use crate::o11s::streaming::ResponseInProgressEvent;
use crate::o11s::streaming::ResponseIncompleteEvent;
use crate::o11s::streaming::ResponseQueuedEvent;
use crate::prelude::*;
use beet_core::prelude::*;

/// Maps a [`ModelPost`] into an OpenResponses [`InputItem`] for request
/// building, by the one rule every protocol shares (the model page,
/// [`crate::table`], "Posts"): a note as it is in the user role, another
/// actor's call with its output as one user message, the reading agent's own
/// posts native, a System or Developer post its role's message unwrapped, and
/// anyone else's a user message wrapped in `<post author="..">`. Each file is
/// as `blobs` sends it, carried as content parts, a tool's output included.
pub fn post_to_o11s_input(
	agent_id: &ActorId,
	post: ModelPost,
	blobs: &RequestBlobs,
) -> Result<o11s::request::InputItem> {
	let message = |role: MessageRole, content: MessageContent| {
		InputItem::Message(MessageParam {
			id: None,
			role,
			content,
			status: None,
		})
	};
	let post = match post {
		ModelPost::Post(post) => post,
		ModelPost::Note(note) => {
			return message(MessageRole::User, MessageContent::Text(note))
				.xok();
		}
		ModelPost::Call { call, output } => {
			let text = call.call_text(
				output.as_ref().map(|output| blobs.output_text(output)),
			);
			let carried = output
				.map(|output| carried_parts(blobs, output.post))
				.unwrap_or_default();
			let content = match carried.is_empty() {
				true => MessageContent::Text(text),
				false => MessageContent::Parts(
					[ContentPart::input_text(text)]
						.into_iter()
						.chain(carried)
						.collect(),
				),
			};
			return message(MessageRole::User, content).xok();
		}
	};
	let role = match post.actor.kind() {
		ThreadActorKind::System => MessageRole::System,
		ThreadActorKind::Developer => MessageRole::Developer,
		_ if post.actor_id() == agent_id => MessageRole::Assistant,
		_ => MessageRole::User,
	};
	// a part says nothing of what its post replies to, so a reply opens with
	// its file's line, wrapped
	let parts = |part: ContentPart, line: &str| {
		let reply = match role {
			MessageRole::User => post.reply_line(line),
			_ => None,
		};
		MessageContent::Parts(
			reply
				.map(ContentPart::input_text)
				.into_iter()
				.chain([part])
				.collect(),
		)
	};
	// only another person's or agent's text is wrapped
	let text = |value: &str| match role {
		MessageRole::User => MessageContent::Text(post.wrap_user_text(value)),
		_ => MessageContent::Text(value.to_string()),
	};
	let agent_post = post.post.as_agent_post().ok_or_else(|| {
		bevyhow!("log post {} is no model input", post.post.id())
	})?;

	match &agent_post {
		AgentPost::FunctionCall(fc) => {
			InputItem::FunctionCall(FunctionCallParam {
				id: None,
				call_id: fc.call_id().to_string(),
				name: fc.name().to_string(),
				arguments: fc.arguments().to_string(),
				status: None,
			})
		}
		AgentPost::FunctionCallOutput(fco) => {
			let text = blobs.output_text(post.post);
			let carried = carried_parts(blobs, post.post);
			let output = match carried.is_empty() {
				true => FunctionOutputContent::Text(text),
				false => FunctionOutputContent::Parts(
					[ContentPart::input_text(text)]
						.into_iter()
						.chain(carried)
						.collect(),
				),
			};
			InputItem::FunctionCallOutput(FunctionCallOutputParam {
				id: None,
				call_id: fco.call_id().to_string(),
				output,
				status: None,
			})
		}
		AgentPost::Url(view) if view.media_type().is_image() => message(
			role,
			parts(
				ContentPart::InputImage(o11s::InputImage::from_url(view.url())),
				view.url(),
			),
		),
		AgentPost::Url(view) => message(
			role,
			parts(
				ContentPart::InputFile(o11s::InputFile {
					filename: Some(view.filename()),
					file_data: None,
					file_url: Some(view.url().to_string()),
				}),
				view.url(),
			),
		),
		AgentPost::Media(_) => {
			match blobs.files(post.post).into_iter().next() {
				Some(RequestFile::Carried(file, bytes)) => {
					message(role, parts(file_part(&file, &bytes), &file.line()))
				}
				Some(file) => message(role, text(&file.text())),
				None => message(role, text(RequestBlobs::UNAVAILABLE)),
			}
		}
		AgentPost::Text(view)
		| AgentPost::Refusal(view)
		| AgentPost::Error(view)
		| AgentPost::ReasoningContent(view)
		| AgentPost::ReasoningSummary(view) => message(role, text(view.text())),
		AgentPost::Document(_) => {
			message(role, text(&blobs.document_text(post.post)))
		}
		AgentPost::Deleted(_) => {
			bevybail!("the deleted post {} is no model input", post.post.id())
		}
	}
	.xok()
}

/// The content parts carrying each file of `post` that `blobs` carries, as
/// one call's several parts.
fn carried_parts(blobs: &RequestBlobs, post: &LoadedPost) -> Vec<ContentPart> {
	blobs
		.files(post)
		.iter()
		.filter_map(RequestFile::carried)
		.map(|(file, bytes)| file_part(file, bytes))
		.collect()
}

/// The content part carrying `bytes` of `file`: an image as an image and
/// any other typed file as a file, base64 encoded in a data url, a text file
/// as its text, escaped as a post's is, and bytes of no known type as the file's line, since no
/// model reads them and a provider refuses the whole request over one.
fn file_part(file: &PostFile, bytes: &[u8]) -> ContentPart {
	let encode =
		|| base64::Engine::encode(&base64::prelude::BASE64_STANDARD, bytes);
	match file.media_type() {
		MediaType::Bytes => ContentPart::input_text(file.line()),
		media_type if media_type.is_text() => ContentPart::input_text(
			std::str::from_utf8(bytes)
				.map(ModelText::said)
				.unwrap_or_else(|_| file.line()),
		),
		media_type if media_type.is_image() => ContentPart::InputImage(
			o11s::InputImage::from_base64(media_type.as_str(), &encode()),
		),
		media_type => ContentPart::InputFile(o11s::InputFile::from_base64(
			file.filename(),
			media_type.as_str(),
			&encode(),
		)),
	}
}

pub fn ev_to_response_partial(
	prev: Option<ResponsePartial>,
	ev: StreamingEvent,
) -> Result<ResponsePartial> {
	use StreamingEvent::*;
	match ev {
		ResponseCreated(ResponseCreatedEvent { response, .. })
		| ResponseQueued(ResponseQueuedEvent { response, .. })
		| ResponseInProgress(ResponseInProgressEvent { response, .. })
		| ResponseIncomplete(ResponseIncompleteEvent { response, .. })
		| ResponseCompleted(ResponseCompletedEvent { response, .. })
		| ResponseFailed(ResponseFailedEvent { response, .. }) => {
			response_to_partial(response)
		}
		ev => {
			let mut partial = prev.ok_or_else(|| {
				bevyhow!("Received non-response event with no previous state")
			})?;
			partial.posts = stream_to_partial_posts(ev)?;

			partial.xok()
		}
	}
}

/// Create a [`ResponsePartial`] from a [`ResponseBody`], including any output items.
pub fn response_to_partial(response: ResponseBody) -> Result<ResponsePartial> {
	use o11s::response::Status::*;
	let post_status = match response.status {
		Completed => PostStatus::Completed,
		InProgress | Queued => PostStatus::InProgress,
		Incomplete | Failed | Cancelled => PostStatus::Interrupted,
	};
	ResponsePartial {
		posts: PostPartial::from_output_items(response.output, post_status)
			.into_iter()
			.collect(),
		response_id: response.id,
		response_stored: response.store.unwrap_or(false),
		model_slug: None,
		status: match response.status {
			InProgress => ResponseStatus::InProgress,
			Completed => ResponseStatus::Completed,
			Incomplete => ResponseStatus::Incomplete(
				response.incomplete_details.map(|d| d.reason),
			),
			Failed => match response.error {
				Some(err) => ResponseStatus::Failed {
					code: Some(err.code),
					message: Some(err.message),
				},
				None => ResponseStatus::Failed {
					code: None,
					message: None,
				},
			},
			Cancelled => ResponseStatus::Cancelled,
			Queued => ResponseStatus::Queued,
		},
		token_usage: response.usage.map(|usage| TokenUsage {
			input_tokens: usage.input_tokens,
			output_tokens: usage.output_tokens,
			total_tokens: usage.total_tokens,
			cached_input_tokens: usage
				.input_tokens_details
				.map(|d| d.cached_tokens),
			reasoning_tokens: usage
				.output_tokens_details
				.map(|d| d.reasoning_tokens),
		}),
	}
	.xok()
}

/// The posts `event` makes or grows. A part's own `done` leaves its post in
/// progress, since an annotation or the part whole may follow it: its item's
/// `done` is what finishes it.
///
/// ## Errors
/// Errors if a [`StreamingEvent::Error`] is received
fn stream_to_partial_posts(event: StreamingEvent) -> Result<Vec<PostPartial>> {
	use StreamingEvent::*;
	// trace!("Streaming Event: {:#?}", event);
	match event {
		ResponseCreated(ev) => {
			// usually empty but parse anyway
			PostPartial::from_output_items(
				ev.response.output,
				PostStatus::InProgress,
			)
			.into_iter()
			.collect::<Vec<_>>()
		}
		ResponseQueued(ev) => {
			// usually empty but parse anyway
			PostPartial::from_output_items(
				ev.response.output,
				PostStatus::InProgress,
			)
			.into_iter()
			.collect::<Vec<_>>()
		}
		ResponseInProgress(ev) => {
			// usually empty but parse anyway
			PostPartial::from_output_items(
				ev.response.output,
				PostStatus::InProgress,
			)
			.into_iter()
			.collect::<Vec<_>>()
		}
		ResponseCompleted(ev) => {
			// usually empty but parse anyway
			PostPartial::from_output_items(
				ev.response.output,
				PostStatus::Completed,
			)
			.into_iter()
			.collect::<Vec<_>>()
		}
		ResponseFailed(ev) => {
			// usually empty but parse anyway
			PostPartial::from_output_items(
				ev.response.output,
				PostStatus::Interrupted,
			)
			.into_iter()
			.collect::<Vec<_>>()
		}
		ResponseIncomplete(ev) => {
			// usually empty but parse anyway
			PostPartial::from_output_items(
				ev.response.output,
				PostStatus::Interrupted,
			)
			.into_iter()
			.collect::<Vec<_>>()
		}
		OutputItemAdded(item_added) => PostPartial::from_output_items(
			item_added.item,
			PostStatus::InProgress,
		)
		.into_iter()
		.collect::<Vec<_>>(),
		OutputItemDone(item_done) => PostPartial::from_output_items(
			item_done.item,
			PostStatus::Completed,
		)
		.into_iter()
		.collect::<Vec<_>>(),
		ContentPartAdded(part_added) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: part_added.item_id,
				content_index: part_added.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::ContentPart(part_added.part),
		}
		.xvec(),
		ContentPartDone(part_done) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: part_done.item_id,
				content_index: part_done.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::ContentPart(part_done.part),
		}
		.xvec(),
		OutputTextDelta(text_delta) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: text_delta.item_id,
				content_index: text_delta.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::Delta(text_delta.delta),
		}
		.xvec(),
		OutputTextDone(text_done) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: text_done.item_id,
				content_index: text_done.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::TextDone {
				text: text_done.text,
				logprobs: text_done.logprobs,
			},
		}
		.xvec(),
		OutputTextAnnotationAdded(annotation_added) => {
			if let Some(annotation) = annotation_added.annotation {
				PostPartial {
					key: PostPartialKey::Content {
						responses_id: annotation_added.item_id,
						content_index: annotation_added.content_index,
					},
					status: PostStatus::InProgress,
					content: PartialContent::AnnotationAdded {
						annotation,
						annotation_index: annotation_added.annotation_index,
					},
				}
				.xvec()
			} else {
				vec![]
				// no annotation, nothing to do
			}
		}
		RefusalDelta(refusal_delta) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: refusal_delta.item_id,
				content_index: refusal_delta.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::Delta(refusal_delta.delta),
		}
		.xvec(),
		RefusalDone(refusal_done) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: refusal_done.item_id,
				content_index: refusal_done.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::RefusalDone {
				refusal: refusal_done.refusal,
			},
		}
		.xvec(),
		ReasoningDelta(reasoning_delta) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: reasoning_delta.item_id,
				content_index: reasoning_delta.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::Delta(reasoning_delta.delta),
		}
		.xvec(),
		ReasoningDone(reasoning_done) => PostPartial {
			key: PostPartialKey::Content {
				responses_id: reasoning_done.item_id,
				content_index: reasoning_done.content_index,
			},
			status: PostStatus::InProgress,
			content: PartialContent::ReasoningDone {
				content: reasoning_done.text,
			},
		}
		.xvec(),
		ReasoningSummaryTextDelta(summary_delta) => PostPartial {
			key: PostPartialKey::ReasoningSummary {
				responses_id: summary_delta.item_id,
				summary_index: summary_delta.summary_index.unwrap_or(0),
			},
			status: PostStatus::InProgress,
			content: PartialContent::Delta(summary_delta.delta),
		}
		.xvec(),
		ReasoningSummaryTextDone(summary_done) => PostPartial {
			key: PostPartialKey::ReasoningSummary {
				responses_id: summary_done.item_id,
				summary_index: summary_done.summary_index.unwrap_or(0),
			},
			status: PostStatus::InProgress,
			content: PartialContent::ReasoningSummary(summary_done.text),
		}
		.xvec(),
		ReasoningSummaryPartAdded(summary_added) => PostPartial {
			key: PostPartialKey::ReasoningSummary {
				responses_id: summary_added.item_id,
				summary_index: summary_added.summary_index.unwrap_or(0),
			},
			status: PostStatus::InProgress,
			content: PartialContent::ContentPart(summary_added.part),
		}
		.xvec(),
		ReasoningSummaryPartDone(summary_done) => PostPartial {
			key: PostPartialKey::ReasoningSummary {
				responses_id: summary_done.item_id,
				summary_index: summary_done.summary_index.unwrap_or(0),
			},
			status: PostStatus::InProgress,
			content: PartialContent::ContentPart(summary_done.part),
		}
		.xvec(),
		FunctionCallArgumentsDelta(arguments_delta) => PostPartial {
			key: PostPartialKey::Single {
				responses_id: arguments_delta.item_id,
			},
			status: PostStatus::InProgress,
			content: PartialContent::Delta(arguments_delta.delta),
		}
		.xvec(),
		FunctionCallArgumentsDone(arguments_done) => PostPartial {
			key: PostPartialKey::Single {
				responses_id: arguments_done.item_id,
			},
			status: PostStatus::InProgress,
			content: PartialContent::FunctionCallArgumentsDone(
				arguments_done.arguments,
			),
		}
		.xvec(),
		Error(error) => {
			bevybail!("Model streaming error: {:?}", error.error);
		}
	}
	.xok()
}

pub fn tool_to_function_param(tool: &ToolDefinition) -> FunctionToolParam {
	match tool {
		ToolDefinition::Function(func) => {
			let (params, strict) = func.provider_params();
			FunctionToolParam {
				tool_type: "function".to_string(),
				name: FunctionToolDefinition::encode_name(func.path()),
				description: func.description().to_string().xsome(),
				parameters: params.into_inner().xsome(),
				strict: Some(strict),
			}
		}
		ToolDefinition::Provider(provider) => FunctionToolParam {
			// NOTE: FunctionToolParam restriction is incorrect,
			// there is an open issue on openresponses to resolve this
			tool_type: provider.name().to_string(),
			name: "".to_string(),
			description: None,
			parameters: None,
			strict: Some(true),
		},
	}
}

pub fn tool_choice(tool: &ToolChoice) -> o11s::ToolChoice {
	use crate::o11s::AllowedToolsChoice;
	use crate::o11s::SpecificFunctionChoice;
	use crate::o11s::ToolChoiceValue;
	// use crate::o11s::
	match tool {
		ToolChoice::Auto => o11s::ToolChoice::Value(ToolChoiceValue::Auto),
		ToolChoice::AutoList(items) => {
			o11s::ToolChoice::AllowedTools(AllowedToolsChoice {
				choice_type: "allowed_tools".into(),
				mode: ToolChoiceValue::Auto,
				tools: items
					.into_iter()
					.map(|path| SpecificFunctionChoice {
						name: FunctionToolDefinition::encode_name(&path),
						choice_type: "function".into(),
					})
					.collect::<Vec<_>>(),
			})
		}
		ToolChoice::RequiredAny => {
			o11s::ToolChoice::Value(ToolChoiceValue::Required)
		}
		ToolChoice::RequiredList(items) => {
			o11s::ToolChoice::AllowedTools(AllowedToolsChoice {
				choice_type: "allowed_tools".into(),
				mode: ToolChoiceValue::Auto,
				tools: items
					.into_iter()
					.map(|path| SpecificFunctionChoice {
						name: FunctionToolDefinition::encode_name(&path),
						choice_type: "function".into(),
					})
					.collect::<Vec<_>>(),
			})
		}
		ToolChoice::None => o11s::ToolChoice::Value(ToolChoiceValue::None),
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A text is finished by its item's end, not its own, since an
	/// annotation may follow it.
	#[beet_core::test]
	fn a_text_is_open_until_its_item_is_done() {
		[
			r#"{"type": "response.output_text.done", "sequence_number": 1, "item_id": "msg_1", "output_index": 0, "content_index": 0, "text": "One."}"#,
			r#"{"type": "response.output_text.annotation.added", "sequence_number": 2, "item_id": "msg_1", "output_index": 0, "content_index": 0, "annotation_index": 0, "annotation": {"type": "url_citation", "url": "https://example.com", "title": "Example", "start_index": 0, "end_index": 3}}"#,
			r#"{"type": "response.output_item.done", "sequence_number": 3, "output_index": 0, "item": {"type": "message", "id": "msg_1", "status": "completed", "role": "assistant", "content": [{"type": "output_text", "text": "One.", "annotations": []}]}}"#,
		]
		.into_iter()
		.flat_map(|event| {
			stream_to_partial_posts(json_ext::from_str(event).unwrap()).unwrap()
		})
		.map(|partial| partial.status)
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			PostStatus::InProgress,
			PostStatus::InProgress,
			PostStatus::Completed,
		]);
	}
}
