//! [`AcpHarness`], an agent whose turn is a harness speaking the Agent
//! Client Protocol, beet the client.
use super::AcpTransport;
use crate::prelude::*;
use agent_client_protocol_schema::ProtocolVersion;
use agent_client_protocol_schema::v1::AGENT_METHOD_NAMES;
use agent_client_protocol_schema::v1::CLIENT_METHOD_NAMES;
use agent_client_protocol_schema::v1::CancelNotification;
use agent_client_protocol_schema::v1::ContentBlock;
use agent_client_protocol_schema::v1::ContentChunk;
use agent_client_protocol_schema::v1::Error as AcpError;
use agent_client_protocol_schema::v1::InitializeRequest;
use agent_client_protocol_schema::v1::InitializeResponse;
use agent_client_protocol_schema::v1::LoadSessionRequest;
use agent_client_protocol_schema::v1::NewSessionRequest;
use agent_client_protocol_schema::v1::NewSessionResponse;
use agent_client_protocol_schema::v1::PromptRequest;
use agent_client_protocol_schema::v1::PromptResponse;
use agent_client_protocol_schema::v1::RequestPermissionOutcome;
use agent_client_protocol_schema::v1::RequestPermissionRequest;
use agent_client_protocol_schema::v1::RequestPermissionResponse;
use agent_client_protocol_schema::v1::SelectedPermissionOutcome;
use agent_client_protocol_schema::v1::SessionId;
use agent_client_protocol_schema::v1::SessionNotification;
use agent_client_protocol_schema::v1::SessionUpdate;
use agent_client_protocol_schema::v1::SetSessionModeRequest;
use agent_client_protocol_schema::v1::StopReason;
use agent_client_protocol_schema::v1::ToolCallContent;
use agent_client_protocol_schema::v1::ToolCallStatus;
use beet_action::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite;
use beet_core::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// An agent whose turn is a harness speaking the Agent Client Protocol, ie
/// Claude Code through its adapter, beet the client: the harness runs its
/// own model and tools, and its turn is recorded in the thread as the
/// agent's posts.
///
/// ```bsx
/// <CreateActor name="Claude" kind="Agent" {AcpHarness{command:"claude-agent-acp", mode:Some("bypassPermissions")}}/>
/// ```
///
/// The adapter is started as the agent's child process on its first turn
/// and kept for the next. Its session is the one the thread last recorded,
/// taken up by `session/load` (the session's id is its posts'
/// [`ResponseMeta::response_id`]), else a new one, set to [`mode`](Self::mode)
/// where given. A turn prompts with what the thread holds since the agent's
/// last, and records the session's updates as they come:
///
/// | Update | Post |
/// | --- | --- |
/// | `agent_message_chunk` | the agent's text |
/// | `agent_thought_chunk` | the agent's reasoning |
/// | `tool_call` | a tool call, never run by beet |
/// | `tool_call_update`, completed or failed | its output |
///
/// A permission the harness asks is a [`Choice`] put to the thread, its
/// options the harness's, answered from any window. An interrupted turn is
/// cancelled with `session/cancel`. An adapter that exits ends the turn in
/// flight with an error post, and the next turn starts another, which loads
/// the session again.
#[derive(Clone, Component, Reflect)]
#[reflect(Default, Component)]
#[require(Action<(), Outcome> = Self::default_action())]
pub struct AcpHarness {
	/// The adapter's command, ie `claude-agent-acp`.
	pub command: SmolStr,
	/// The command's arguments.
	pub args: Vec<SmolStr>,
	/// The session's working directory, the process's own where unset.
	pub cwd: Option<SmolStr>,
	/// The session mode set once the session opens, ie `bypassPermissions`,
	/// the harness's own where unset.
	pub mode: Option<SmolStr>,
	/// This harness's own transport, replacing a process. `None` (the
	/// default) starts [`command`](Self::command).
	///
	/// Not markup-declarable (it holds a closure), so it is set by whoever
	/// spawns the entity, ie a test speaking to an [`AcpServer`].
	#[reflect(ignore)]
	pub transport: Option<AcpTransport>,
}

impl Default for AcpHarness {
	fn default() -> Self {
		Self {
			command: default(),
			args: default(),
			cwd: None,
			mode: None,
			transport: None,
		}
	}
}

impl DefaultAction<(), Outcome> for AcpHarness {
	fn default_action() -> Action<(), Outcome> {
		Action::new_async(<AcpHarness as PostStreamer>::action)
	}
}

/// The provider slug of every [`AcpHarness`]'s posts, its model slug the
/// harness's command.
const PROVIDER_SLUG: &str = "acp";

impl AcpHarness {
	/// A harness started as `command`.
	pub fn new(command: impl Into<SmolStr>) -> Self {
		Self {
			command: command.into(),
			..default()
		}
	}

	/// Speak to `transport` rather than a process.
	pub fn with_transport<Func>(mut self, transport: Func) -> Self
	where
		Func: 'static
			+ Send
			+ Sync
			+ Fn() -> (
				async_channel::Receiver<String>,
				async_channel::Sender<String>,
			),
	{
		self.transport = Some(Arc::new(transport));
		self
	}

	/// Set the session to `mode` once it opens.
	pub fn with_mode(mut self, mode: impl Into<SmolStr>) -> Self {
		self.mode = Some(mode.into());
		self
	}

	/// The agent's link to its harness, started and its session opened
	/// where it has none, `session` the one the thread last recorded.
	async fn link(
		&self,
		caller: &AsyncEntity,
		session: Option<SessionId>,
	) -> Result<AcpHarnessLink> {
		if let Some(link) = caller.get_cloned::<AcpHarnessLink>().await.ok()
			&& link.is_open()
		{
			return link.xok();
		}
		let link = AcpHarnessLink::start(self, caller).await?;
		caller.insert(link.clone()).await?;
		link.connection
			.request::<InitializeResponse>(
				AGENT_METHOD_NAMES.initialize,
				&InitializeRequest::new(ProtocolVersion::V1),
			)
			.await?;
		let cwd = match &self.cwd {
			Some(cwd) => std::path::PathBuf::from(cwd.as_str()),
			None => fs_ext::current_dir()?,
		};
		let id = match session {
			Some(id) => {
				link.connection
					.request::<Value>(
						AGENT_METHOD_NAMES.session_load,
						&LoadSessionRequest::new(id.clone(), cwd),
					)
					.await?;
				id
			}
			None => {
				link.connection
					.request::<NewSessionResponse>(
						AGENT_METHOD_NAMES.session_new,
						&NewSessionRequest::new(cwd),
					)
					.await?
					.session_id
			}
		};
		// a loaded session replays its history, which the thread holds
		while link.updates.try_recv().is_ok() {}
		if let Some(mode) = &self.mode {
			link.connection
				.request::<Value>(
					AGENT_METHOD_NAMES.session_set_mode,
					&SetSessionModeRequest::new(id.clone(), mode.to_string()),
				)
				.await?;
		}
		*link.session.lock().unwrap() = Some(id);
		link.xok()
	}

	/// The session the thread last recorded for the agent at `caller`, the
	/// prompt of what the thread holds since, and what the turn writes into.
	async fn prompt(
		&self,
		caller: &AsyncEntity,
	) -> Result<(
		Option<SessionId>,
		Vec<ContentBlock>,
		ActorId,
		ThreadId,
		Option<PostId>,
	)> {
		let model_slug = self.command.clone();
		caller
			.with_state::<ThreadQuery, _>(move |entity, query| -> Result<_> {
				let (_, thread, records) = query.thread_and_records(entity)?;
				let agent = query.actor_id(entity)?;
				let stored =
					records.stored_response(&agent, PROVIDER_SLUG, &model_slug);
				let session = stored
					.map(|(_, meta)| SessionId::new(meta.response_id.as_str()));
				let shown = records.shown(..);
				let prompt = records
					.request_posts(&shown, &agent, stored.map(|(_, meta)| meta))
					.into_iter()
					.filter_map(|item| Self::prompt_text(&agent, item))
					.map(ContentBlock::from)
					.collect::<Vec<_>>();
				(session, prompt, agent, thread.id(), records.read_through())
					.xok()
			})
			.await
			.flatten()
	}

	/// The text `item` prompts the harness with, none for the agent's own
	/// posts, which the harness holds already.
	fn prompt_text(agent: &ActorId, item: ModelPost) -> Option<String> {
		match item {
			ModelPost::Post(post) if post.actor_id() == agent => None,
			ModelPost::Post(post) => {
				let text = post.text()?.to_string();
				match post.actor.kind() {
					ActorKind::User => text,
					_ => post.wrap_user_text(&text),
				}
				.xsome()
			}
			ModelPost::Note(note) => note.xsome(),
			ModelPost::Call { call, output } => call
				.call_text(
					output.and_then(|output| output.text().map(str::to_string)),
				)
				.xsome(),
		}
	}
}

impl PostStreamer for AcpHarness {
	fn provider_slug(&self) -> &str { PROVIDER_SLUG }
	fn model_slug(&self) -> &str { &self.command }
	fn runs_own_tools(&self) -> bool { true }

	fn stream_posts(
		&self,
		caller: AsyncEntity,
	) -> BoxedFuture<'_, Result<PostStream>> {
		Box::pin(async move {
			let (session, prompt, agent, thread, read) =
				self.prompt(&caller).await?;
			let link = self.link(&caller, session).await?;
			let session = link.session().ok_or_else(|| {
				bevyhow!("the harness `{}` opened no session", self.command)
			})?;
			// the prompt is answered once the turn ends, its updates sent
			// before the answer, asked in a task of the agent's own
			let connection = link.connection.clone();
			let request = PromptRequest::new(session.clone(), prompt);
			let (answer, answered) = async_channel::bounded(1);
			caller
				.run_async_local(async move |_| -> Result {
					let response = connection
						.request::<PromptResponse>(
							AGENT_METHOD_NAMES.session_prompt,
							&request,
						)
						.await;
					answer.send(response).await.ok();
					Ok(())
				})
				.await?;
			let turn = HarnessTurn {
				link,
				session: session.clone(),
				answered: Some(answered),
				mapper: UpdateMapper::default(),
				ended: false,
			};
			PostStream::new(
				PROVIDER_SLUG,
				self.command.clone(),
				agent,
				thread,
				Box::pin(turn.into_stream()),
			)
			.with_read(read)
			.xok()
		})
	}
}

/// The process of an adapter, which kills it as it drops.
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
type HarnessProcess = ChildHandle;
/// A runtime with no processes holds none.
#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
type HarnessProcess = ();

/// The agent's link to its harness, on the agent's entity: the connection,
/// the session it holds, and the session's updates not yet recorded.
#[derive(Clone, Component)]
pub struct AcpHarnessLink {
	connection: AcpConnection,
	session: Arc<Mutex<Option<SessionId>>>,
	updates: async_channel::Receiver<SessionNotification>,
	/// The adapter's process, `None` for a transport, killed once the last
	/// link drops.
	_process: Option<Arc<HarnessProcess>>,
	/// Held by every clone of the link, so its reader ends once the last
	/// drops, ie the link removed from the agent.
	_alive: async_channel::Sender<()>,
}

impl AcpHarnessLink {
	/// The session the harness holds, once opened.
	pub fn session(&self) -> Option<SessionId> {
		self.session.lock().unwrap().clone()
	}

	/// Whether the harness is still there to answer.
	fn is_open(&self) -> bool { !self.updates.is_closed() }

	/// Start `harness` as the agent at `caller`'s, its lines read in a task
	/// of the agent's own.
	async fn start(harness: &AcpHarness, caller: &AsyncEntity) -> Result<Self> {
		let (lines, outgoing, process) = match &harness.transport {
			Some(transport) => {
				let (lines, outgoing) = transport();
				(lines, outgoing, None)
			}
			None => {
				let (lines, outgoing) = (
					async_channel::unbounded::<String>(),
					async_channel::unbounded::<String>(),
				);
				let process =
					Self::spawn(harness, caller, lines.0, outgoing.1).await?;
				(lines.1, outgoing.0, Some(process))
			}
		};
		let (updates_tx, updates) = async_channel::unbounded();
		let (alive, linked) = async_channel::bounded::<()>(1);
		let link = Self {
			connection: AcpConnection::new(outgoing),
			session: default(),
			updates,
			_process: process.map(Arc::new),
			_alive: alive,
		};
		let connection = link.connection.clone();
		caller
			.run_async_local(async move |agent| {
				Self::read(agent, lines, linked, connection, updates_tx).await
			})
			.await?;
		link.xok()
	}

	/// Start the adapter, each line of its stdout sent to `lines` and each
	/// line `outgoing` receives written to its stdin, in tasks of the agent
	/// at `caller`.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	async fn spawn(
		harness: &AcpHarness,
		caller: &AsyncEntity,
		lines: async_channel::Sender<String>,
		outgoing: async_channel::Receiver<String>,
	) -> Result<HarnessProcess> {
		use futures_lite::AsyncBufReadExt;
		use futures_lite::AsyncWriteExt;
		use futures_lite::StreamExt;
		let mut process = ChildProcess::new(harness.command.clone())
			.with_args(harness.args.iter().cloned());
		if let Some(cwd) = &harness.cwd {
			process = process.with_cwd(AbsPath::new(cwd.as_str())?);
		}
		let mut handle = process.spawn_piped()?;
		let stdout = handle.take_stdout().ok_or_else(|| {
			bevyhow!("the harness `{}` has no stdout", harness.command)
		})?;
		let mut stdin = handle.take_stdin().ok_or_else(|| {
			bevyhow!("the harness `{}` has no stdin", harness.command)
		})?;
		caller
			.run_async_local(async move |_| -> Result {
				let mut read = futures_lite::io::BufReader::new(stdout).lines();
				while let Some(Ok(line)) = read.next().await {
					if lines.send(line).await.is_err() {
						break;
					}
				}
				Ok(())
			})
			.await?;
		caller
			.run_async_local(async move |_| -> Result {
				while let Ok(line) = outgoing.recv().await {
					stdin.write_all(line.as_bytes()).await?;
					stdin.write_all(b"\n").await?;
					stdin.flush().await?;
				}
				Ok(())
			})
			.await?;
		handle.xok()
	}

	/// A runtime with no processes is given a transport.
	#[cfg(not(all(feature = "fs", not(target_arch = "wasm32"))))]
	async fn spawn(
		harness: &AcpHarness,
		_caller: &AsyncEntity,
		_lines: async_channel::Sender<String>,
		_outgoing: async_channel::Receiver<String>,
	) -> Result<HarnessProcess> {
		bevybail!(
			"the harness `{}` cannot start here, so it is given a transport",
			harness.command
		)
	}

	/// Read the harness's lines until it goes or the link drops (`linked`
	/// closing): hand each answer to the request awaiting it, queue each
	/// session update for the turn recording it, and answer each request, a
	/// permission put to the thread as a choice.
	async fn read(
		agent: AsyncEntity,
		lines: async_channel::Receiver<String>,
		linked: async_channel::Receiver<()>,
		connection: AcpConnection,
		updates: async_channel::Sender<SessionNotification>,
	) -> Result {
		loop {
			let line = futures_lite::future::or(
				async { lines.recv().await.ok() },
				async {
					linked.recv().await.ok();
					None
				},
			)
			.await;
			let Some(line) = line else { break };
			let line = line.trim();
			if line.is_empty() {
				continue;
			}
			match AcpMessage::parse(line) {
				Ok(AcpMessage::Response { id, result }) => {
					if let Err(err) = connection.receive(id, result) {
						warn!("{err}");
					}
				}
				Ok(AcpMessage::Notification { method, params })
					if method == CLIENT_METHOD_NAMES.session_update =>
				{
					match params.into_serde::<SessionNotification>() {
						Ok(update) => {
							updates.send(update).await.ok();
						}
						Err(err) => {
							warn!("an unreadable session update: {err}")
						}
					}
				}
				Ok(AcpMessage::Notification { method, .. }) => {
					debug!(
						"the harness notified `{method}`, which beet ignores"
					);
				}
				Ok(AcpMessage::Request { id, method, params }) => {
					let connection = connection.clone();
					agent
						.run_async_local(async move |agent| {
							let answer =
								Self::answer(&agent, &method, params).await;
							connection.respond(id, answer)
						})
						.await?;
				}
				Err(err) => warn!("an unreadable ACP message: {err}"),
			}
		}
		// the harness or the link has gone: what awaits it never will be
		// answered
		updates.close();
		connection.close();
		Ok(())
	}

	/// Answer the harness's request `method`: a permission as a choice put
	/// to the thread, anything else refused, the client advertising none.
	async fn answer(
		agent: &AsyncEntity,
		method: &str,
		params: Value,
	) -> Result<Value, AcpError> {
		if method != CLIENT_METHOD_NAMES.session_request_permission {
			return Err(AcpError::method_not_found());
		}
		let request =
			super::acp_agent::read::<RequestPermissionRequest>(params)?;
		let question = match &request.tool_call.fields.title {
			Some(title) => format!("Allow {title}?"),
			None => "Allow this tool call?".to_string(),
		};
		let options = request.options.iter().map(|option| {
			ChoiceOption::new(option.option_id.0.as_ref(), &option.name)
		});
		let chosen = Choice::new(question, options)
			.put(agent, None)
			.await
			.map_err(super::acp_agent::internal)?;
		Value::from_serde(&RequestPermissionResponse::new(
			RequestPermissionOutcome::Selected(SelectedPermissionOutcome::new(
				chosen.to_string(),
			)),
		))
		.map_err(|err| super::acp_agent::internal(err.into()))
	}
}

/// One turn of a harness: the session's updates until the prompt is
/// answered, as the partial responses a [`PostStream`] records.
struct HarnessTurn {
	link: AcpHarnessLink,
	session: SessionId,
	/// The prompt's answer, until it comes.
	answered: Option<async_channel::Receiver<Result<PromptResponse>>>,
	mapper: UpdateMapper,
	ended: bool,
}

impl HarnessTurn {
	/// The turn as a stream, cancelled with `session/cancel` where it drops
	/// before the prompt is answered, ie an interrupt.
	fn into_stream(
		self,
	) -> impl futures_lite::Stream<Item = Result<ResponsePartial>> + Send + Sync
	{
		futures_lite::stream::unfold(self, async |mut turn| {
			if turn.ended {
				return None;
			}
			let partial = turn.next().await;
			(partial, turn).xsome()
		})
	}

	/// The next partial response: an update recorded, else the turn's end.
	async fn next(&mut self) -> Result<ResponsePartial> {
		loop {
			let Some(answered) = self.answered.as_mut() else {
				bevybail!("the harness turn has ended");
			};
			let updates = self.link.updates.clone();
			let event = futures_lite::future::or(
				async { Either::Left(updates.recv().await) },
				async { Either::Right(answered.recv().await) },
			)
			.await;
			match event {
				Either::Left(Ok(update)) => {
					if update.session_id != self.session {
						continue;
					}
					let posts = self.mapper.map(update.update);
					if posts.is_empty() {
						continue;
					}
					return self
						.partial(ResponseStatus::InProgress, posts)
						.xok();
				}
				Either::Left(Err(_)) => {
					self.answered = None;
					self.ended = true;
					bevybail!("the harness left before ending its turn");
				}
				Either::Right(answer) => {
					self.answered = None;
					self.ended = true;
					let answer = answer.map_err(|_| {
						bevyhow!("the harness left before ending its turn")
					})?;
					// updates sent before the answer are queued already
					let mut posts = Vec::new();
					while let Ok(update) = self.link.updates.try_recv() {
						if update.session_id == self.session {
							posts.extend(self.mapper.map(update.update));
						}
					}
					let status = match answer?.stop_reason {
						StopReason::Cancelled => ResponseStatus::Cancelled,
						_ => ResponseStatus::Completed,
					};
					posts.extend(self.mapper.end());
					return self.partial(status, posts).xok();
				}
			}
		}
	}

	/// A partial response of the session holding `posts`.
	fn partial(
		&self,
		status: ResponseStatus,
		posts: Vec<PostPartial>,
	) -> ResponsePartial {
		ResponsePartial {
			response_id: self.session.0.to_string(),
			response_stored: true,
			model_slug: None,
			status,
			token_usage: None,
			posts,
		}
	}
}

impl Drop for HarnessTurn {
	fn drop(&mut self) {
		if self.answered.is_some() {
			self.link
				.connection
				.notify(
					AGENT_METHOD_NAMES.session_cancel,
					&CancelNotification::new(self.session.clone()),
				)
				.ok();
		}
	}
}

/// Maps a session's updates onto the posts of one turn, a run of chunks of
/// one kind one post.
#[derive(Default)]
struct UpdateMapper {
	/// The post the last chunk grew, its kind and text so far.
	open: Option<OpenChunk>,
	/// How many posts of chunks the turn has made.
	made: u32,
	/// The calls not yet answered, whose arguments may still change.
	calls: Vec<OpenCall>,
}

/// A call the harness is still running.
struct OpenCall {
	id: String,
	arguments: String,
}

/// The post a run of chunks grows.
struct OpenChunk {
	key: PostPartialKey,
	reasoning: bool,
	text: String,
}

impl OpenCall {
	/// The call's post, its arguments as they now stand.
	fn partial(&self, status: PostStatus) -> PostPartial {
		PostPartial {
			key: UpdateMapper::call_key(&self.id),
			status,
			content: PartialContent::FunctionCallArgumentsDone(
				self.arguments.clone(),
			),
		}
	}
}

impl UpdateMapper {
	/// The posts `update` makes or grows.
	fn map(&mut self, update: SessionUpdate) -> Vec<PostPartial> {
		match update {
			SessionUpdate::AgentMessageChunk(chunk) => self.chunk(chunk, false),
			SessionUpdate::AgentThoughtChunk(chunk) => self.chunk(chunk, true),
			SessionUpdate::ToolCall(call) => {
				let mut posts = self.finish();
				let id = call.tool_call_id.0.to_string();
				let arguments = Self::json(call.raw_input.as_ref());
				self.calls.retain(|open| open.id != id);
				self.calls.push(OpenCall {
					id: id.clone(),
					arguments: arguments.clone(),
				});
				posts.push(PostPartial {
					key: Self::call_key(&id),
					status: PostStatus::InProgress,
					content: PartialContent::FunctionCall {
						name: call.title,
						call_id: id,
						arguments,
					},
				});
				posts.extend(self.answer(
					&call.tool_call_id.0,
					call.status,
					&call.content,
				));
				posts
			}
			SessionUpdate::ToolCallUpdate(update) => {
				let mut posts = Vec::new();
				let id = &update.tool_call_id.0;
				if let Some(raw_input) = update.fields.raw_input.as_ref()
					&& let Some(open) =
						self.calls.iter_mut().find(|open| open.id == **id)
				{
					open.arguments = Self::json(Some(raw_input));
					posts.push(open.partial(PostStatus::InProgress));
				}
				if let Some(status) = update.fields.status {
					posts.extend(self.answer(
						id,
						status,
						update.fields.content.as_deref().unwrap_or_default(),
					));
				}
				posts
			}
			_ => Vec::new(),
		}
	}

	/// The posts `chunk` makes or grows, a chunk of another kind than the
	/// last starting a post of its own.
	fn chunk(
		&mut self,
		chunk: ContentChunk,
		reasoning: bool,
	) -> Vec<PostPartial> {
		let ContentBlock::Text(text) = chunk.content else {
			return Vec::new();
		};
		let mut posts = Vec::new();
		if self
			.open
			.as_ref()
			.is_some_and(|open| open.reasoning != reasoning)
		{
			posts.extend(self.finish());
		}
		let open = match &mut self.open {
			Some(open) => open,
			None => {
				self.made += 1;
				let key = PostPartialKey::Content {
					responses_id: format!("chunks-{}", self.made),
					content_index: 0,
				};
				// a reasoning post is made before it grows, a text by its
				// first delta
				if reasoning {
					posts.push(PostPartial {
						key: key.clone(),
						status: PostStatus::InProgress,
						content: PartialContent::ReasoningContent {
							text: String::new(),
							replay: None,
						},
					});
				}
				self.open.insert(OpenChunk {
					key,
					reasoning,
					text: String::new(),
				})
			}
		};
		open.text.push_str(&text.text);
		posts.push(PostPartial {
			key: open.key.clone(),
			status: PostStatus::InProgress,
			content: PartialContent::Delta(text.text),
		});
		posts
	}

	/// The open post of chunks completed, if any.
	fn finish(&mut self) -> Vec<PostPartial> {
		let Some(open) = self.open.take() else {
			return Vec::new();
		};
		let content = match open.reasoning {
			true => PartialContent::ReasoningDone { content: open.text },
			false => PartialContent::TextDone {
				text: open.text,
				logprobs: Vec::new(),
			},
		};
		vec![PostPartial {
			key: open.key,
			status: PostStatus::Completed,
			content,
		}]
	}

	/// Everything the turn left open, completed as it ends.
	fn end(&mut self) -> Vec<PostPartial> {
		let mut posts = self.finish();
		posts.extend(
			self.calls
				.drain(..)
				.map(|call| call.partial(PostStatus::Completed)),
		);
		posts
	}

	/// The call `id` completed and its output, once it has completed or
	/// failed.
	fn answer(
		&mut self,
		id: &str,
		status: ToolCallStatus,
		content: &[ToolCallContent],
	) -> Vec<PostPartial> {
		let Some(output) = Self::output(id, status, content) else {
			return Vec::new();
		};
		self.calls
			.extract_if(.., |call| call.id == id)
			.map(|call| call.partial(PostStatus::Completed))
			.chain([output])
			.collect()
	}

	/// The output of the call `id`, once it has completed or failed.
	fn output(
		id: &str,
		status: ToolCallStatus,
		content: &[ToolCallContent],
	) -> Option<PostPartial> {
		let status = match status {
			ToolCallStatus::Completed => PostStatus::Completed,
			ToolCallStatus::Failed => PostStatus::Interrupted,
			_ => return None,
		};
		let output = content
			.iter()
			.filter_map(|content| match content {
				ToolCallContent::Content(content) => match &content.content {
					ContentBlock::Text(text) => text.text.clone().xsome(),
					_ => None,
				},
				_ => None,
			})
			.collect::<Vec<_>>()
			.join("\n");
		PostPartial {
			key: PostPartialKey::Single {
				responses_id: format!("output-{id}"),
			},
			status,
			content: PartialContent::FunctionCallOutput {
				call_id: id.to_string(),
				output,
			},
		}
		.xsome()
	}

	/// The key of the call `id`'s post.
	fn call_key(id: &str) -> PostPartialKey {
		PostPartialKey::Single {
			responses_id: format!("call-{id}"),
		}
	}

	/// `raw` as a JSON string, an empty object where absent.
	fn json<T: Serialize>(raw: Option<&T>) -> String {
		raw.and_then(|raw| Value::from_serde(raw).ok())
			.map(|value| value.to_json_string())
			.unwrap_or_else(|| "{}".to_string())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Each post `updates` make or grow, then the turn's end, as its status
	/// and arguments or output.
	fn map(updates: &[&str]) -> Vec<(PostStatus, String)> {
		let mut mapper = UpdateMapper::default();
		let mut partials = Vec::new();
		for update in updates {
			partials.extend(mapper.map(json_ext::from_str(update).unwrap()));
		}
		partials.extend(mapper.end());
		partials
			.into_iter()
			.map(|partial| {
				let text = match partial.content {
					PartialContent::FunctionCall { arguments, .. }
					| PartialContent::FunctionCallArgumentsDone(arguments) => arguments,
					PartialContent::FunctionCallOutput { output, .. } => output,
					other => panic!("unexpected {other:?}"),
				};
				(partial.status, text)
			})
			.collect()
	}

	/// A harness may name a call before it has its arguments, so the call is
	/// finished only by its output, or by the turn's end.
	#[beet_core::test]
	fn a_call_is_open_until_it_is_answered() {
		let call = r#"{"sessionUpdate": "tool_call", "toolCallId": "one", "title": "read"}"#;
		let arguments = r#"{"sessionUpdate": "tool_call_update", "toolCallId": "one", "rawInput": {"path": "notes"}}"#;
		let answered = r#"{"sessionUpdate": "tool_call_update", "toolCallId": "one", "status": "completed"}"#;
		let sent = r#"{"path":"notes"}"#.to_string();
		map(&[call, arguments, answered]).xpect_eq(vec![
			(PostStatus::InProgress, "{}".to_string()),
			(PostStatus::InProgress, sent.clone()),
			(PostStatus::Completed, sent.clone()),
			(PostStatus::Completed, String::new()),
		]);
		map(&[call, arguments]).xpect_eq(vec![
			(PostStatus::InProgress, "{}".to_string()),
			(PostStatus::InProgress, sent.clone()),
			(PostStatus::Completed, sent),
		]);
	}
}
