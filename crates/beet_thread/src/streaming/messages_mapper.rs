//! Maps a thread onto the request of Anthropic's Messages API, its types the
//! `anthropic` crate's own. The answer is read by
//! [`MessagesReader`](super::messages_reader::MessagesReader).
//!
//! The api takes alternating user and assistant messages rather than a list
//! of posts, so a [`MessagesPrompt`] gathers the posts of a thread into
//! [`PromptMessage`]s and then renders them:
//!
//! - **System.** The system and developer posts before anyone speaks are the
//!   request's `system`. A later one is a system message where the model reads
//!   one and it stands between a user message and the answer, else a note.
//! - **Tools.** Every output of one response's calls stands in one user
//!   message opening with them, a failed one marked `is_error`. A call left
//!   without an output is answered as cut short, since the api refuses it
//!   otherwise.
//! - **Alternation.** No request opens or ends on an assistant message: where an
//!   agent speaks first or twice in a row, [`CONTINUE`] stands before it.
//! - **Thinking.** A [`Reasoning`] post is sent back to the model it was asked
//!   of alone, and only behind exactly what it was written after
//!   ([`PrefixDigest`]).
use crate::prelude::*;
use anthropic::types::beta::messages::*;
use beet_core::prelude::*;

/// What a model reads where it speaks and nobody has since it last did.
pub const CONTINUE: &str = "<system>Nothing has been posted since.</system>";

// ═══════════════════════════════════════════════════════════════════════
// Prompt
// ═══════════════════════════════════════════════════════════════════════

/// The posts of a thread as the messages of a request, read by one agent.
pub(crate) struct MessagesPrompt<'a> {
	agent: &'a ActorId,
	model: &'a ModelDef,
	blobs: &'a RequestBlobs,
	system: Vec<String>,
	tools: Vec<BetaToolUnion>,
	messages: Vec<PromptMessage>,
	/// The id each call is sent under, by its post.
	calls: HashMap<PostId, String>,
	/// Each call's output, by the id the call is sent under.
	outputs: HashMap<String, BetaToolResultBlockParam>,
	/// The response the last assistant message holds.
	response: Option<SmolStr>,
	/// Whether anyone has spoken, which ends the request's `system`.
	is_opened: bool,
}

/// One message of the request before it is rendered, gathered from posts in a
/// row of one role, an assistant's holding one response alone.
enum PromptMessage {
	User(Vec<BetaContentBlockParam>),
	/// Instructions given partway through the thread.
	System(Vec<String>),
	Assistant(Vec<Said>),
}

/// One block of an assistant message.
enum Said {
	Text(String),
	Call(BetaToolUseBlockParam),
	Replay(PostReplay),
}

/// A request's parts, rendered from a [`MessagesPrompt`].
pub(crate) struct RenderedPrompt {
	pub system: Vec<BetaTextBlockParam>,
	pub tools: Vec<BetaToolUnion>,
	pub messages: Vec<BetaMessageParam>,
	/// The digest of all of it, which the answer is written behind.
	pub prefix_digest: PrefixDigest,
}

impl<'a> MessagesPrompt<'a> {
	pub fn new(
		agent: &'a ActorId,
		model: &'a ModelDef,
		blobs: &'a RequestBlobs,
	) -> Self {
		Self {
			agent,
			model,
			blobs,
			system: default(),
			tools: default(),
			messages: default(),
			calls: default(),
			outputs: default(),
			response: None,
			is_opened: false,
		}
	}

	/// Open the request's `system` with `instructions`, if any: the api
	/// refuses an empty text block.
	pub fn with_instructions(mut self, instructions: Option<&str>) -> Self {
		self.system.extend(
			instructions
				.filter(|text| !text.trim().is_empty())
				.map(str::to_string),
		);
		self
	}

	pub fn with_tools(mut self, tools: Vec<BetaToolUnion>) -> Self {
		self.tools = tools;
		self
	}

	/// Append `post`, part of the response `response` if a model wrote it, by
	/// the one rule every protocol shares (the model page, [`crate::table`],
	/// "Posts").
	pub fn push(
		&mut self,
		post: ModelPost,
		response: Option<&str>,
	) -> Result<()> {
		let post = match post {
			ModelPost::Post(post) => post,
			// ie who joined, which nobody said
			ModelPost::Note(note) => {
				self.hear(BetaContentBlockParam::text(note));
				return Ok(());
			}
			ModelPost::Call { call, output } => {
				self.is_opened = true;
				self.hear(BetaContentBlockParam::text(
					call.call_text(
						output
							.as_ref()
							.map(|output| self.blobs.output_text(output)),
					),
				));
				if let Some(output) = output {
					self.hear_files(&output);
				}
				return Ok(());
			}
		};
		self.is_opened |= !matches!(
			post.actor.kind(),
			ThreadActorKind::System | ThreadActorKind::Developer
		);
		if let Some(replay) = post.post.replay() {
			self.say(Said::Replay(replay), response);
			return Ok(());
		}
		let agent_post = post.post.as_agent_post().ok_or_else(|| {
			bevyhow!("log post {} is no model input", post.post.id())
		})?;
		match &agent_post {
			AgentPost::FunctionCall(call) => {
				let id = self.call_id(call);
				let block = tool_use_block(&id, call.name(), call.arguments())?;
				self.say(Said::Call(block), response);
			}
			AgentPost::FunctionCallOutput(output) => {
				self.push_output(&post, output)
			}
			AgentPost::Url(view) => {
				let block = url_block(view);
				match block {
					Some(block) => self.push_file(&post, view.url(), block),
					None => self.push_text(&post, view.url(), response),
				}
			}
			AgentPost::Media(_) => {
				let file = self.blobs.files(post.post).into_iter().next();
				let line = file.as_ref().map_or_else(
					|| RequestBlobs::UNAVAILABLE.to_string(),
					RequestFile::text,
				);
				match file.as_ref().and_then(FileBlock::of) {
					Some(FileBlock::Text(text)) => {
						self.push_text(&post, &text, response)
					}
					Some(block) => self.push_file(&post, &line, block.into()),
					None => self.push_text(&post, &line, response),
				}
			}
			AgentPost::Text(view)
			| AgentPost::Refusal(view)
			| AgentPost::Error(view)
			| AgentPost::ReasoningContent(view)
			| AgentPost::ReasoningSummary(view) => {
				self.push_text(&post, view.text(), response)
			}
			AgentPost::Document(_) => {
				let text = self.blobs.document_text(post.post);
				self.push_text(&post, &text, response)
			}
			AgentPost::Deleted(_) => {
				bevybail!(
					"the deleted post {} is no model input",
					post.post.id()
				)
			}
		}
		Ok(())
	}

	/// Append `text` in its author's role, wrapped where it is another
	/// person's or agent's. The api refuses an empty text block, so empty
	/// text of the agent's own is left out.
	fn push_text(
		&mut self,
		post: &AuthoredPost,
		text: &str,
		response: Option<&str>,
	) {
		match post.actor.kind() {
			ThreadActorKind::System | ThreadActorKind::Developer
				if text.trim().is_empty() => {}
			ThreadActorKind::System | ThreadActorKind::Developer
				if !self.is_opened =>
			{
				self.system.push(text.to_string())
			}
			ThreadActorKind::System | ThreadActorKind::Developer => {
				match self.messages.last_mut() {
					Some(PromptMessage::System(texts)) => {
						texts.push(text.to_string())
					}
					_ => self
						.messages
						.push(PromptMessage::System(vec![text.to_string()])),
				}
			}
			_ if post.actor_id() == self.agent => {
				if !text.trim().is_empty() {
					self.say(Said::Text(text.to_string()), response);
				}
			}
			_ => self
				.hear(BetaContentBlockParam::text(post.wrap_user_text(text))),
		}
	}

	/// Append a file carried as itself, which only a user message holds:
	/// opened by its `line` where the block alone could not say that the
	/// agent itself posted it or what it replies to.
	fn push_file(
		&mut self,
		post: &AuthoredPost,
		line: &str,
		block: BetaContentBlockParam,
	) {
		let line = match post.actor_id() == self.agent {
			true => Some(post.wrap_user_text(line)),
			false => post.reply_line(line),
		};
		if let Some(line) = line {
			self.hear(BetaContentBlockParam::text(line));
		}
		self.hear(block);
	}

	/// Append the output of one of the agent's own calls, its files within
	/// it.
	fn push_output(
		&mut self,
		post: &AuthoredPost,
		output: &FunctionCallOutputView,
	) {
		let text = self.blobs.output_text(post.post);
		let Some(call) = output
			.call()
			.and_then(|call| self.calls.get(&call))
			.cloned()
		else {
			// its call is out of the context, ie folded away
			self.hear(BetaContentBlockParam::text(post.wrap_user_text(&text)));
			return;
		};
		let mut block = BetaToolResultBlockParam::new(call.clone());
		if !text.is_empty() {
			block = block
				.add_block(BetaToolResultBlockParamContentItem::text(text));
		}
		if output.failed() {
			block = block.is_error(true);
		} else {
			for file in self.carried(post) {
				block = block.add_block(file);
			}
		}
		self.outputs.insert(call, block);
	}

	/// The id `call` is sent under: its provider's own, or its post's where
	/// the api would refuse that, ie another provider's holding a `.`, or one
	/// already sent.
	fn call_id(&mut self, call: &FunctionCallView) -> String {
		let id = call.call_id();
		let is_valid = !id.is_empty()
			&& id.chars().all(|char| {
				char.is_ascii_alphanumeric() || matches!(char, '_' | '-')
			});
		let id = match is_valid && !self.calls.values().any(|sent| sent == id) {
			true => id.to_string(),
			false => call.post().id().to_string(),
		};
		self.calls.insert(call.post().id(), id.clone());
		id
	}

	/// The files `post` carries, each as its block.
	fn carried(&self, post: &LoadedPost) -> Vec<FileBlock> {
		self.blobs
			.files(post)
			.iter()
			.filter_map(FileBlock::of)
			.collect()
	}

	fn hear_files(&mut self, post: &LoadedPost) {
		for file in self.carried(post) {
			self.hear(file.into());
		}
	}

	fn hear(&mut self, block: BetaContentBlockParam) {
		match self.messages.last_mut() {
			Some(PromptMessage::User(blocks)) => blocks.push(block),
			_ => self.messages.push(PromptMessage::User(vec![block])),
		}
	}

	/// Append a block of the agent's own, a message of its own for each
	/// response: the request a response answered ended before it.
	fn say(&mut self, said: Said, response: Option<&str>) {
		let is_new = response.is_some() && self.response.as_deref() != response;
		if let Some(response) = response {
			self.response = Some(response.into());
		}
		match self.messages.last_mut() {
			Some(PromptMessage::Assistant(items)) if !is_new => {
				items.push(said)
			}
			_ => self.messages.push(PromptMessage::Assistant(vec![said])),
		}
	}
}

// ═══════════════════════════════════════════════════════════════════════
// Rendering
// ═══════════════════════════════════════════════════════════════════════

impl MessagesPrompt<'_> {
	/// The request's parts, its thinking the blocks that still stand.
	pub fn render(mut self) -> Result<RenderedPrompt> {
		self.settle_responses();
		self.settle_outputs();
		self.settle_system();
		self.settle_ends();

		let system = self
			.system
			.into_iter()
			.map(BetaTextBlockParam::new)
			.collect::<Vec<_>>();
		let mut prefix_digest = PrefixDigest::default();
		prefix_digest.push(&system)?;
		prefix_digest.push(&self.tools)?;
		let mut messages = Vec::new();
		let mut gathered = self.messages.into_iter().peekable();
		while let Some(message) = gathered.next() {
			let message = match message {
				PromptMessage::User(mut content) => {
					// a system message settled into a note stands beside another
					while let Some(PromptMessage::User(more)) = gathered
						.next_if(|next| matches!(next, PromptMessage::User(_)))
					{
						content.extend(more);
					}
					prefix_digest.push_message("user", &content)?;
					BetaMessageParam::User(BetaUserMessageParam::new(content))
				}
				PromptMessage::System(texts) => {
					let content = texts
						.into_iter()
						.map(BetaTextBlockParam::new)
						.collect::<Vec<_>>();
					prefix_digest.push("system")?;
					prefix_digest.push(&content)?;
					BetaMessageParam::System(BetaSystemMessageParam::new(
						content
							.into_iter()
							.map(BetaSystemMessageParamContentBlock::Text)
							.collect::<Vec<_>>(),
					))
				}
				PromptMessage::Assistant(said) => {
					prefix_digest.push(ASSISTANT)?;
					let mut content = Vec::new();
					for said in said {
						let block = match said {
							Said::Text(text) => {
								BetaContentBlockParam::text(text)
							}
							Said::Call(call) => call.into(),
							Said::Replay(replay) => {
								let block = param_of(&replay.block)?;
								if is_thinking(&block)
									&& replay.prefix_digest
										!= prefix_digest.as_str()
								{
									continue;
								}
								block
							}
						};
						prefix_digest.push(&block)?;
						content.push(block);
					}
					BetaMessageParam::Assistant(BetaAssistantMessageParam::new(
						content,
					))
				}
			};
			messages.push(message);
		}
		RenderedPrompt {
			system,
			tools: self.tools,
			messages,
			prefix_digest,
		}
		.xok()
	}

	/// Leave out of each response what its model is not sent back: what
	/// another model was asked for, all but the text before a refusal another model
	/// took over from, and reasoning nothing follows.
	fn settle_responses(&mut self) {
		for message in &mut self.messages {
			let PromptMessage::Assistant(said) = message else {
				continue;
			};
			said.retain(|said| match said {
				Said::Replay(replay) => {
					replay.provider_slug == self.model.provider_slug
						&& replay.requested_model_slug == self.model.model_slug
				}
				_ => true,
			});
			if let Some(taken_over) = said.iter().rposition(Said::is_fallback) {
				let after = said.split_off(taken_over);
				said.retain(|said| {
					said.is_fallback() || matches!(said, Said::Text(_))
				});
				said.extend(after);
			}
			while matches!(said.last(), Some(Said::Replay(_))) {
				said.pop();
			}
		}
	}

	/// Put the outputs of each response's calls right after it, one it lacks
	/// answered as cut short, and gather the neighbors a message left empty
	/// stood between.
	fn settle_outputs(&mut self) {
		let mut settled =
			Vec::<PromptMessage>::with_capacity(self.messages.len());
		for message in std::mem::take(&mut self.messages) {
			let outputs = match &message {
				PromptMessage::Assistant(said) if said.is_empty() => continue,
				PromptMessage::Assistant(said) => said
					.iter()
					.filter_map(|said| match said {
						Said::Call(call) => Some(call),
						_ => None,
					})
					.map(|call| {
						self.outputs
							.remove(&call.id)
							.unwrap_or_else(|| cut_short(call))
							.into()
					})
					.collect::<Vec<_>>(),
				_ => Vec::new(),
			};
			match (settled.last_mut(), message) {
				(
					Some(PromptMessage::User(blocks)),
					PromptMessage::User(more),
				) => blocks.extend(more),
				(
					Some(PromptMessage::System(texts)),
					PromptMessage::System(more),
				) => texts.extend(more),
				(_, message) => settled.push(message),
			}
			if !outputs.is_empty() {
				settled.push(PromptMessage::User(outputs));
			}
		}
		self.messages = settled;
	}

	/// Turn each system message the api would refuse where it stands into a
	/// note: it takes one only after a user message and before an answer.
	fn settle_system(&mut self) {
		let reads =
			ClaudeModel::new(&self.model.model_slug).reads_system_messages();
		for index in 0..self.messages.len() {
			let stands = reads
				&& index > 0 && matches!(
				self.messages[index - 1],
				PromptMessage::User(_)
			) && matches!(
				self.messages.get(index + 1),
				None | Some(PromptMessage::Assistant(_))
			);
			if !stands
				&& let PromptMessage::System(texts) = &self.messages[index]
			{
				self.messages[index] = PromptMessage::User(
					texts
						.iter()
						.map(|text| {
							BetaContentBlockParam::text(format!(
								"<system>{text}</system>"
							))
						})
						.collect(),
				);
			}
		}
	}

	/// Say [`CONTINUE`] before each answer nothing was said before, the one
	/// this request asks for included.
	fn settle_ends(&mut self) {
		let mut settled = Vec::with_capacity(self.messages.len() + 1);
		let mut is_heard = false;
		let filler =
			|| PromptMessage::User(vec![BetaContentBlockParam::text(CONTINUE)]);
		for message in std::mem::take(&mut self.messages) {
			let is_answer = matches!(message, PromptMessage::Assistant(_));
			if is_answer && !is_heard {
				settled.push(filler());
			}
			is_heard = !is_answer;
			settled.push(message);
		}
		if !is_heard {
			settled.push(filler());
		}
		self.messages = settled;
	}
}

impl Said {
	/// Whether this is where another model took over a refused response.
	fn is_fallback(&self) -> bool {
		matches!(self, Self::Replay(replay)
			if kind_of(&replay.block) == Some("fallback"))
	}
}

/// The role an answer opens with.
const ASSISTANT: &str = "assistant";

/// A digest of everything a request holds up to a point, as the api compares
/// it: the `system`, the tools and every message, a response's own blocks
/// before the point included. Two requests of one digest hold the same
/// conversation up to it, so thinking written behind one still stands behind the
/// other.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PrefixDigest(SmolStr);

impl PrefixDigest {
	pub fn as_str(&self) -> &str { &self.0 }

	/// Extend it with `part`.
	fn push<T: ?Sized + Serialize>(&mut self, part: &T) -> Result {
		let json = json_ext::to_string(part)?;
		self.0 =
			digest_ext::stable_id(format!("{}\n{json}", self.0).as_bytes());
		Ok(())
	}

	fn push_message(
		&mut self,
		role: &str,
		content: &[BetaContentBlockParam],
	) -> Result {
		self.push(role)?;
		for block in content {
			self.push(block)?;
		}
		Ok(())
	}

	/// The digest the block after `answered` is written behind, in the answer
	/// to the request of this one.
	pub fn answered(
		&self,
		answered: &[BetaContentBlockParam],
	) -> Result<SmolStr> {
		let mut prefix_digest = self.clone();
		prefix_digest.push_message(ASSISTANT, answered)?;
		prefix_digest.0.xok()
	}
}

// ═══════════════════════════════════════════════════════════════════════
// Blocks
// ═══════════════════════════════════════════════════════════════════════

/// A carried file as the api takes it: an image or a PDF as itself, a text
/// file as its text.
enum FileBlock {
	Image(BetaImageBlockParam),
	Pdf(BetaRequestDocumentBlock),
	Text(String),
}

impl FileBlock {
	/// The most an image may weigh once encoded, more refusing every request
	/// that holds it.
	const MAX_IMAGE_BYTES: usize = 10_000_000;

	/// The block carrying `file`, `None` for one not carried or that the api
	/// takes no bytes of, ie an empty text, which reads as its line.
	fn of(file: &RequestFile) -> Option<Self> {
		let (file, bytes) = file.carried()?;
		let media_type = file.media_type();
		if let Some(image) = image_type(&media_type) {
			// base64 writes four bytes for every three
			(bytes.len().div_ceil(3) * 4 <= Self::MAX_IMAGE_BYTES).then(|| {
				Self::Image(BetaImageBlockParam::from_bytes(bytes, image))
			})
		} else if media_type == MediaType::Pdf {
			Self::Pdf(
				BetaRequestDocumentBlock::from_pdf_bytes(bytes)
					.title(file.filename()),
			)
			.xsome()
		} else if media_type.is_text() {
			std::str::from_utf8(bytes)
				.ok()
				.filter(|text| !text.trim().is_empty())
				.map(|text| Self::Text(ModelText::said(text)))
		} else {
			None
		}
	}
}

impl From<FileBlock> for BetaContentBlockParam {
	fn from(file: FileBlock) -> Self {
		match file {
			FileBlock::Image(block) => block.into(),
			FileBlock::Pdf(block) => block.into(),
			FileBlock::Text(text) => Self::text(text),
		}
	}
}

impl From<FileBlock> for BetaToolResultBlockParamContentItem {
	fn from(file: FileBlock) -> Self {
		match file {
			FileBlock::Image(block) => block.into(),
			FileBlock::Pdf(block) => block.into(),
			FileBlock::Text(text) => Self::text(text),
		}
	}
}

/// The block carrying a linked image or PDF, `None` for any other link, which
/// reads as its url.
fn url_block(view: &UrlView) -> Option<BetaContentBlockParam> {
	let media_type = view.media_type();
	if image_type(&media_type).is_some() {
		BetaImageBlockParam::from_url(view.url())
			.xinto::<BetaContentBlockParam>()
			.xsome()
	} else if media_type == MediaType::Pdf {
		BetaRequestDocumentBlock::from_pdf_url(view.url())
			.xinto::<BetaContentBlockParam>()
			.xsome()
	} else {
		None
	}
}

/// The image types the api reads.
fn image_type(
	media_type: &MediaType,
) -> Option<BetaBase64ImageSourceMediaType> {
	match media_type {
		MediaType::Png | MediaType::PixelPng => {
			BetaBase64ImageSourceMediaType::Png
		}
		MediaType::Jpeg => BetaBase64ImageSourceMediaType::Jpeg,
		MediaType::Gif => BetaBase64ImageSourceMediaType::Gif,
		MediaType::Webp => BetaBase64ImageSourceMediaType::WebP,
		_ => return None,
	}
	.xsome()
}

/// The output of a call that has none.
fn cut_short(call: &BetaToolUseBlockParam) -> BetaToolResultBlockParam {
	BetaToolResultBlockParam::new(call.id.clone())
		.add_block(BetaToolResultBlockParamContentItem::text(
			FunctionCallView::interrupted_output(&call.name),
		))
		.is_error(true)
}

/// A call's block. The api takes its input as an object, so arguments that
/// are none, ie cut short partway, are sent as an empty one.
pub(crate) fn tool_use_block(
	id: &str,
	name: &str,
	arguments: &str,
) -> Result<BetaToolUseBlockParam> {
	let input = Value::parse_json(arguments)
		.ok()
		.filter(|input| matches!(input, Value::Map(_)))
		.unwrap_or_else(|| Value::Map(default()));
	value!({"type": "tool_use", "id": id, "name": name, "input": input})
		.into_serde()
}

/// The request block spelled by `block`, a response's own.
pub(crate) fn param_of(block: &Value) -> Result<BetaContentBlockParam> {
	block.clone().into_serde()
}

/// The `type` of a block.
pub(crate) fn kind_of(value: &Value) -> Option<&str> {
	value.get("type")?.as_str().ok()
}

/// Whether `block` is bound to what it was written behind.
pub(crate) fn is_thinking(block: &BetaContentBlockParam) -> bool {
	matches!(
		block,
		BetaContentBlockParam::Thinking(_)
			| BetaContentBlockParam::RedactedThinking(_)
	)
}

// ═══════════════════════════════════════════════════════════════════════
// Tools and effort
// ═══════════════════════════════════════════════════════════════════════

/// Maps a beet [`ToolDefinition`] to a tool of the api, its arguments sent as
/// they are written where the response is streamed.
///
/// Never strict: the api's strict schemas refuse what a route's may hold, ie
/// a number's range, and the route a call is exchanged with checks its
/// arguments anyway.
pub fn tool_to_messages_tool(
	tool: &ToolDefinition,
	is_streaming: bool,
) -> Result<BetaToolUnion> {
	let tool = match tool {
		ToolDefinition::Function(func) => BetaTool::new(
			FunctionToolDefinition::encode_name(func.path()),
			BetaToolInputSchema::from_raw(
				func.params_schema().clone().into_inner().into_serde()?,
			),
		)
		.description(func.description()),
		// a provider's own tool has no analogue, as on completions
		ToolDefinition::Provider(provider) => {
			BetaTool::new(provider.name(), BetaToolInputSchema::new())
		}
	};
	match is_streaming {
		true => tool.eager_input_streaming(true),
		false => tool,
	}
	.xinto::<BetaToolUnion>()
	.xok()
}

/// Maps a beet [`ToolChoice`] to the api's. A required call is only asked for
/// where `model` refuses to be made to call a tool, and a list of several
/// allowed tools allows them all.
pub(crate) fn tool_choice_to_messages(
	choice: &ToolChoice,
	model: &ClaudeModel,
) -> BetaToolChoice {
	match choice {
		ToolChoice::None => BetaToolChoiceNone::new().into(),
		ToolChoice::RequiredAny | ToolChoice::RequiredList(_)
			if model.refuses_forced_tools() =>
		{
			BetaToolChoiceAuto::new().into()
		}
		ToolChoice::RequiredList(paths) if let [path] = paths.as_slice() => {
			BetaToolChoiceTool::new(FunctionToolDefinition::encode_name(path))
				.into()
		}
		ToolChoice::RequiredAny | ToolChoice::RequiredList(_) => {
			BetaToolChoiceAny::new().into()
		}
		ToolChoice::Auto | ToolChoice::AutoList(_) => {
			BetaToolChoiceAuto::new().into()
		}
	}
}
