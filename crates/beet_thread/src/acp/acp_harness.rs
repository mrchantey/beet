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
use agent_client_protocol_schema::v1::Diff;
use agent_client_protocol_schema::v1::Error as AcpError;
use agent_client_protocol_schema::v1::ErrorCode;
use agent_client_protocol_schema::v1::InitializeRequest;
use agent_client_protocol_schema::v1::InitializeResponse;
use agent_client_protocol_schema::v1::LoadSessionRequest;
use agent_client_protocol_schema::v1::MessageId;
use agent_client_protocol_schema::v1::NewSessionRequest;
use agent_client_protocol_schema::v1::NewSessionResponse;
use agent_client_protocol_schema::v1::PermissionOptionKind;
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
use agent_client_protocol_schema::v1::ToolCallUpdateFields;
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
/// <Actor kind="Agent" {DocMeta{title:"Claude"}} {AcpHarness{command:"claude-agent-acp", mode:Some("bypassPermissions")}}/>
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
/// | `tool_call_update` | the call's title and arguments as they change, and once completed or failed its output: its text and each diff, else what the tool returned |
///
/// A chunk naming another message than the last starts a post of its own,
/// and a call's update changes only what it names.
///
/// A permission the harness asks is a [`Choice`] put to the thread, its
/// options the harness's, answered from any window, and refused as the turn
/// asking it ends. An interrupted turn is cancelled with `session/cancel`,
/// and the next waits for the harness to end it. An adapter that exits ends
/// the turn in flight with an error post, and the next turn starts another,
/// which loads the session again. A harness that has lost the session, or
/// loads none, is given a new one, prompted with the whole thread.
///
/// A turn ended by a limit or a refusal is an error post saying which, after
/// what the harness said. One ended with nothing said is an empty text, so
/// the prompt it answered is not sent again.
#[derive(Clone, Component, Reflect)]
#[reflect(Default, Component)]
#[require(Action<(), Outcome> = Self::default_action())]
pub struct AcpHarness {
	/// The command starting the adapter, ie `claude-agent-acp`.
	pub command: SmolStr,
	/// The adapter its posts name as their model, a session never loaded by
	/// another. The [`command`](Self::command) where unset, so set where that
	/// starts the adapter through something else, ie `systemd-run`.
	pub adapter: Option<SmolStr>,
	/// The command's arguments.
	pub args: Vec<SmolStr>,
	/// The session's working directory, the process's own where unset.
	pub cwd: Option<SmolStr>,
	/// The session mode set once the session opens, ie `bypassPermissions`,
	/// the harness's own where unset.
	pub mode: Option<SmolStr>,
	/// How long it has to end a turn it was told to cancel, before it is
	/// replaced, 30 seconds by default.
	pub cancel_wait: Duration,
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
			adapter: None,
			args: default(),
			cwd: None,
			mode: None,
			cancel_wait: Duration::from_secs(30),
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
/// harness's adapter.
const PROVIDER_SLUG: &str = "acp";
/// What a harness taking its turn again is prompted with, nobody having said
/// anything since its own last word.
const CARRY_ON: &str = "<system>Your turn was cut short, as what ran it stopped. A command you were running may or may not have finished. Carry on from where you were.</system>";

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

	/// Wait `cancel_wait` for a cancelled turn to end.
	pub fn with_cancel_wait(mut self, cancel_wait: Duration) -> Self {
		self.cancel_wait = cancel_wait;
		self
	}

	/// The adapter's name.
	fn adapter(&self) -> &SmolStr {
		self.adapter.as_ref().unwrap_or(&self.command)
	}

	/// The agent's link to its harness, ready for a prompt, and whether its
	/// session is one just made, which holds nothing of the thread. The link
	/// held is kept while the harness answers, else another is started.
	async fn link(
		&self,
		caller: &AsyncEntity,
	) -> Result<(AcpHarnessLink, bool)> {
		if let Ok(link) = caller.get_cloned::<AcpHarnessLink>().await {
			if link.settle(self.cancel_wait).await && link.is_open() {
				return (link, false).xok();
			}
			caller.take::<AcpHarnessLink>().await?;
		}
		let session = self.stored_session(caller).await?;
		let (link, is_new) =
			AcpHarnessLink::start(self, caller, session).await?;
		// kept only now its session is open, so one refused is started afresh
		caller.insert(link.clone()).await?;
		(link, is_new).xok()
	}

	/// The session the thread last recorded for the agent at `caller`.
	async fn stored_session(
		&self,
		caller: &AsyncEntity,
	) -> Result<Option<SessionId>> {
		let adapter = self.adapter().clone();
		caller
			.with_state::<ThreadQuery, _>(move |entity, query| -> Result<_> {
				let (_, _, records) = query.thread_and_records(entity)?;
				let agent = query.actor_id(entity)?;
				records
					.stored_response(&agent, PROVIDER_SLUG, &adapter)
					.map(|(_, meta)| SessionId::new(meta.response_id.as_str()))
					.xok()
			})
			.await
			.flatten()
	}

	/// What the thread holds since the agent at `caller` last answered in the
	/// session, the whole of it, the agent's own words included, where the
	/// session `is_new`, then [`CARRY_ON`] where nobody has spoken since, and
	/// what the turn writes into.
	async fn prompt(
		&self,
		caller: &AsyncEntity,
		is_new: bool,
	) -> Result<(Vec<ContentBlock>, ActorId, ThreadId, Option<PostId>)> {
		let adapter = self.adapter().clone();
		caller
			.with_state::<ThreadQuery, _>(move |entity, query| -> Result<_> {
				let (_, thread, records) = query.thread_and_records(entity)?;
				let agent = query.actor_id(entity)?;
				let stored = match is_new {
					true => None,
					false => records
						.stored_response(&agent, PROVIDER_SLUG, &adapter)
						.map(|(_, meta)| meta),
				};
				let shown = records.shown(..);
				let items = records.request_posts(&shown, &agent, stored);
				// a join's note is nobody's word
				let is_answered = items
					.iter()
					.rev()
					.find_map(|item| match item {
						ModelPost::Post(post) => {
							(post.actor_id() != &agent).xsome()
						}
						ModelPost::Call { .. } => true.xsome(),
						ModelPost::Note(_) => None,
					})
					.unwrap_or(false);
				let prompt = items
					.into_iter()
					.filter_map(|item| Self::prompt_text(&agent, item, is_new))
					.chain((!is_answered).then(|| CARRY_ON.to_string()))
					.map(ContentBlock::from)
					.collect::<Vec<_>>();
				(prompt, agent, thread.id(), records.read_through()).xok()
			})
			.await
			.flatten()
	}

	/// The text `item` prompts the harness with, none for the agent's own
	/// posts, which the harness holds already, but what it said where its
	/// session `is_new`.
	fn prompt_text(
		agent: &ActorId,
		item: ModelPost,
		is_new: bool,
	) -> Option<String> {
		match item {
			ModelPost::Post(post) if post.actor_id() == agent => {
				(is_new && post.post.is::<PostText>()).then_some(())?;
				let text = post.text().filter(|text| !text.is_empty())?;
				post.wrap_user_text(text).xsome()
			}
			ModelPost::Post(post) => {
				let text = post.text()?.to_string();
				match post.actor.role() {
					ActorRole::User => text,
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
	fn model_slug(&self) -> &str { self.adapter() }
	fn runs_own_tools(&self) -> bool { true }

	fn stream_posts(
		&self,
		caller: AsyncEntity,
	) -> BoxedFuture<'_, Result<PostStream>> {
		Box::pin(async move {
			let (link, is_new) = self.link(&caller).await?;
			let (prompt, agent, thread, read) =
				self.prompt(&caller, is_new).await?;
			let session = link.session.clone();
			// the prompt is answered once the turn ends, its updates sent
			// before the answer, asked in a task of the agent's own
			let connection = link.connection.clone();
			let request = PromptRequest::new(session.clone(), prompt);
			let (answer, answered) = async_channel::bounded(1);
			let turn = HarnessTurn {
				_asking: link.begin(),
				link,
				answered: Some(answered),
				mapper: UpdateMapper::default(),
				is_said: false,
				failed: None,
				ended: false,
			};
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
			PostStream::new(
				PROVIDER_SLUG,
				self.adapter().clone(),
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

/// The agent's link to its harness, on the agent's entity once the harness
/// has opened a session: the connection, the session, and the session's
/// updates not yet recorded.
#[derive(Clone, Component)]
pub struct AcpHarnessLink {
	connection: AcpConnection,
	session: SessionId,
	updates: async_channel::Receiver<SessionNotification>,
	/// The turn in flight, closed as it ends, `None` before the first.
	asking: AskingTurn,
	/// The answer to a prompt cancelled and not yet ended.
	cancelled: Arc<Mutex<Option<PromptAnswer>>>,
	/// The adapter's process, `None` for a transport, killed once the last
	/// link drops.
	_process: Option<Arc<HarnessProcess>>,
	/// Held by every clone of the link, so its reader ends once the last
	/// drops, ie the link removed from the agent.
	_alive: async_channel::Sender<()>,
}

/// A prompt's answer, once its turn ends.
type PromptAnswer = async_channel::Receiver<Result<PromptResponse>>;
/// The turn a harness's permissions are asked in, closed as it ends.
type AskingTurn = Arc<Mutex<Option<async_channel::Receiver<()>>>>;

impl AcpHarnessLink {
	/// The session the harness holds.
	pub fn session(&self) -> &SessionId { &self.session }

	/// Whether the harness is still there to answer.
	pub fn is_open(&self) -> bool { !self.updates.is_closed() }

	/// Begin a turn, in flight until the sender answered drops.
	fn begin(&self) -> async_channel::Sender<()> {
		let (turn, asking) = async_channel::bounded(1);
		*self.asking.lock().unwrap() = Some(asking);
		turn
	}

	/// Wait for the harness to end a turn it was told to cancel, dropping
	/// what it said meanwhile, whose turn is closed. Answers whether it did,
	/// within `cancel_wait`. The answer stays awaited until it is had, so a
	/// turn interrupted as it waits leaves the next one waiting too.
	async fn settle(&self, cancel_wait: Duration) -> bool {
		let cancelled = self.cancelled.lock().unwrap().clone();
		if let Some(answered) = cancelled {
			if async_ext::timeout(cancel_wait, answered.recv())
				.await
				.is_err()
			{
				return false;
			}
			*self.cancelled.lock().unwrap() = None;
			while self.updates.try_recv().is_ok() {}
		}
		true
	}

	/// Start `harness` as the agent at `caller`'s, its lines read in a task
	/// of the agent's own, and open its session: `stored` where it can be
	/// loaded, else a new one. Answers whether it is new.
	///
	/// ## Errors
	///
	/// Errors where the harness does not start, speaks another version of the
	/// protocol or refuses what is asked, and is then stopped.
	async fn start(
		harness: &AcpHarness,
		caller: &AsyncEntity,
		stored: Option<SessionId>,
	) -> Result<(Self, bool)> {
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
		let connection = AcpConnection::new(outgoing);
		let asking = AskingTurn::default();
		let (read_connection, read_asking) =
			(connection.clone(), asking.clone());
		caller
			.run_async_local(async move |agent| {
				Self::read(
					agent,
					lines,
					linked,
					read_connection,
					updates_tx,
					read_asking,
				)
				.await
			})
			.await?;
		let (session, is_new) =
			Self::open(harness, &connection, stored).await?;
		// a loaded session replays its history, which the thread holds
		while updates.try_recv().is_ok() {}
		let link = Self {
			connection,
			session,
			updates,
			asking,
			cancelled: default(),
			_process: process.map(Arc::new),
			_alive: alive,
		};
		(link, is_new).xok()
	}

	/// Open a session of `harness` over `connection`, answering whether it is
	/// a new one: `stored` is loaded where the harness loads sessions and
	/// still has it.
	async fn open(
		harness: &AcpHarness,
		connection: &AcpConnection,
		stored: Option<SessionId>,
	) -> Result<(SessionId, bool)> {
		let initialized = connection
			.request::<InitializeResponse>(
				AGENT_METHOD_NAMES.initialize,
				&InitializeRequest::new(ProtocolVersion::V1),
			)
			.await?;
		if initialized.protocol_version != ProtocolVersion::V1 {
			bevybail!(
				"the harness `{}` speaks version {} of ACP, beet version 1",
				harness.adapter(),
				initialized.protocol_version
			);
		}
		// ACP takes an absolute path alone
		let cwd = match &harness.cwd {
			Some(cwd) => std::path::absolute(cwd.as_str())?,
			None => fs_ext::current_dir()?,
		};
		let loads = initialized.agent_capabilities.load_session;
		let loaded = match stored.filter(|_| loads) {
			Some(id) => {
				let answer = connection
					.request::<Value>(
						AGENT_METHOD_NAMES.session_load,
						&LoadSessionRequest::new(id.clone(), cwd.clone()),
					)
					.await;
				match answer {
					Ok(_) => Some(id),
					Err(err) if Self::is_unknown_session(&err) => {
						warn!(
							"the harness `{}` has lost the session `{id}`, so a new one is given the thread",
							harness.adapter()
						);
						None
					}
					Err(err) => return Err(err),
				}
			}
			None => None,
		};
		let is_new = loaded.is_none();
		let id = match loaded {
			Some(id) => id,
			None => {
				connection
					.request::<NewSessionResponse>(
						AGENT_METHOD_NAMES.session_new,
						&NewSessionRequest::new(cwd),
					)
					.await?
					.session_id
			}
		};
		if let Some(mode) = &harness.mode {
			connection
				.request::<Value>(
					AGENT_METHOD_NAMES.session_set_mode,
					&SetSessionModeRequest::new(id.clone(), mode.to_string()),
				)
				.await?;
		}
		(id, is_new).xok()
	}

	/// Whether `err` is a peer's word that it holds no such session.
	fn is_unknown_session(err: &BevyError) -> bool {
		err.downcast_ref::<AcpRefusal>().is_some_and(|refusal| {
			refusal.error.code == ErrorCode::ResourceNotFound
		})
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
		use beet_net::prelude::json_lines_ext;
		let mut process = ChildProcess::new(harness.command.clone())
			.with_args(harness.args.iter().cloned());
		if let Some(cwd) = &harness.cwd {
			process = process.with_cwd(AbsPath::new(cwd.as_str())?);
		}
		let mut handle = process.spawn_piped()?;
		let stdout = handle.take_stdout().ok_or_else(|| {
			bevyhow!("the harness `{}` has no stdout", harness.command)
		})?;
		let stdin = handle.take_stdin().ok_or_else(|| {
			bevyhow!("the harness `{}` has no stdin", harness.command)
		})?;
		caller
			.run_async_local(async move |_| {
				json_lines_ext::read(stdout, lines).await
			})
			.await?;
		caller
			.run_async_local(async move |_| {
				json_lines_ext::write(stdin, outgoing).await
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
	/// closing): queue each session update for the turn recording it, and
	/// answer each request, a permission put to the thread as a choice.
	async fn read(
		agent: AsyncEntity,
		lines: async_channel::Receiver<String>,
		linked: async_channel::Receiver<()>,
		connection: AcpConnection,
		updates: async_channel::Sender<SessionNotification>,
		asking: AskingTurn,
	) -> Result {
		loop {
			let call =
				futures_lite::future::or(connection.next(&lines), async {
					linked.recv().await.ok();
					None
				})
				.await;
			match call {
				Some(AcpCall {
					id: Some(id),
					method,
					params,
				}) => {
					let connection = connection.clone();
					let turn = asking.lock().unwrap().clone();
					agent
						.run_async_local(async move |agent| {
							let answer =
								Self::answer(&agent, &method, params, turn)
									.await;
							connection.respond(id, answer)
						})
						.await?;
				}
				Some(AcpCall { method, params, .. })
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
				Some(AcpCall { method, .. }) => {
					debug!(
						"the harness notified `{method}`, which beet ignores"
					);
				}
				None => break,
			}
		}
		// the harness or the link has gone: what awaits it never will be
		// answered
		updates.close();
		connection.close();
		Ok(())
	}

	/// Answer the harness's request `method`: a permission as a choice put
	/// to the thread, cancelled as the `turn` it is asked in ends, anything
	/// else refused, the client advertising none.
	async fn answer(
		agent: &AsyncEntity,
		method: &str,
		params: Value,
		turn: Option<async_channel::Receiver<()>>,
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
		let options = request.options.iter().map(|option| ChoiceOption {
			consent: Self::consent(option.kind),
			..ChoiceOption::new(option.option_id.0.as_ref(), &option.name)
		});
		let choice = Choice::new(question, options);
		let refusal = choice.refusal();
		let ended = async move {
			if let Some(turn) = turn {
				turn.recv().await.ok();
			}
		};
		let chosen = choice
			.put_until(agent, None, ended, refusal)
			.await
			.map_err(super::acp_agent::internal)?;
		let outcome = match chosen {
			Some(option) => RequestPermissionOutcome::Selected(
				SelectedPermissionOutcome::new(option.to_string()),
			),
			None => RequestPermissionOutcome::Cancelled,
		};
		Value::from_serde(&RequestPermissionResponse::new(outcome))
			.map_err(|err| super::acp_agent::internal(err.into()))
	}

	/// The consent an option of `kind` gives, `None` for a kind beet does not
	/// know.
	fn consent(kind: PermissionOptionKind) -> Option<Consent> {
		match kind {
			PermissionOptionKind::AllowOnce => Consent::AllowOnce.xsome(),
			PermissionOptionKind::AllowAlways => Consent::AllowAlways.xsome(),
			PermissionOptionKind::RejectOnce => Consent::RejectOnce.xsome(),
			PermissionOptionKind::RejectAlways => Consent::RejectAlways.xsome(),
			_ => None,
		}
	}
}

/// One turn of a harness: the session's updates until the prompt is
/// answered, as the partial responses a [`PostStream`] records.
struct HarnessTurn {
	link: AcpHarnessLink,
	/// The prompt's answer, until it comes.
	answered: Option<PromptAnswer>,
	mapper: UpdateMapper,
	/// Whether the turn has made any post.
	is_said: bool,
	/// Why the turn ended short, said once its last posts are recorded.
	failed: Option<&'static str>,
	ended: bool,
	/// Dropped with the turn, so what it asked is asked no more.
	_asking: async_channel::Sender<()>,
}

impl HarnessTurn {
	/// The turn as a stream, cancelled with `session/cancel` where it drops
	/// before the prompt is answered, ie an interrupt.
	fn into_stream(
		self,
	) -> impl futures_lite::Stream<Item = Result<ResponsePartial>> + Send + Sync
	{
		futures_lite::stream::unfold(self, async |mut turn| {
			if let Some(why) = turn.failed.take() {
				return (Err(bevyhow!("{why}")), turn).xsome();
			}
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
					if update.session_id != self.link.session {
						continue;
					}
					let posts = self.mapper.map(update.update);
					if posts.is_empty() {
						continue;
					}
					self.is_said = true;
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
						if update.session_id == self.link.session {
							posts.extend(self.mapper.map(update.update));
						}
					}
					let status = match answer?.stop_reason {
						StopReason::Cancelled => ResponseStatus::Cancelled,
						reason => {
							self.failed = Self::cut_short(reason);
							ResponseStatus::Completed
						}
					};
					posts.extend(self.mapper.end());
					// a turn saying nothing still answers its prompt
					if !self.is_said
						&& posts.is_empty()
						&& self.failed.is_none()
					{
						posts.push(UpdateMapper::unsaid());
					}
					return self.partial(status, posts).xok();
				}
			}
		}
	}

	/// What a turn ended by `reason` came short for, `None` where it ended
	/// as the harness meant.
	fn cut_short(reason: StopReason) -> Option<&'static str> {
		match reason {
			StopReason::Refusal => "the harness refused the prompt".xsome(),
			StopReason::MaxTokens => {
				"the harness reached its limit of tokens".xsome()
			}
			StopReason::MaxTurnRequests => {
				"the harness reached its limit of requests in a turn".xsome()
			}
			_ => None,
		}
	}

	/// A partial response of the session holding `posts`.
	fn partial(
		&self,
		status: ResponseStatus,
		posts: Vec<PostPartial>,
	) -> ResponsePartial {
		ResponsePartial {
			response_id: self.link.session.0.to_string(),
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
		if let Some(answered) = self.answered.take() {
			self.link
				.connection
				.notify(
					AGENT_METHOD_NAMES.session_cancel,
					&CancelNotification::new(self.link.session.clone()),
				)
				.ok();
			*self.link.cancelled.lock().unwrap() = Some(answered);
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
	/// The turn's calls as they now stand, each update a patch of one.
	calls: Vec<HarnessCall>,
}

/// A call the harness made, as its updates leave it.
#[derive(Default)]
struct HarnessCall {
	id: String,
	title: String,
	arguments: String,
	status: ToolCallStatus,
	content: Vec<ToolCallContent>,
	/// What the tool returned, said where its content says nothing.
	returned: Option<Value>,
}

/// The post a run of chunks grows.
struct OpenChunk {
	key: PostPartialKey,
	/// The message the harness says it is of, if it says.
	message: Option<MessageId>,
	reasoning: bool,
	text: String,
}

impl HarnessCall {
	/// The call's post, its title and arguments as they now stand.
	fn call(&self, status: PostStatus) -> PostPartial {
		PostPartial {
			key: PostPartialKey::Single {
				responses_id: format!("call-{}", self.id),
			},
			status,
			content: PartialContent::FunctionCall {
				name: self.title.clone(),
				call_id: self.id.clone(),
				arguments: self.arguments.clone(),
			},
		}
	}

	/// The call's posts: itself, and its output once it has one.
	fn posts(&self) -> Vec<PostPartial> {
		let status = match self.is_answered() {
			true => PostStatus::Completed,
			false => PostStatus::InProgress,
		};
		core::iter::once(self.call(status))
			.chain(self.answer())
			.collect()
	}

	/// The post of the call's output, once it has completed or failed.
	fn answer(&self) -> Option<PostPartial> {
		self.is_answered().then(|| PostPartial {
			key: PostPartialKey::Single {
				responses_id: format!("output-{}", self.id),
			},
			status: match self.status {
				ToolCallStatus::Failed => PostStatus::Interrupted,
				_ => PostStatus::Completed,
			},
			content: PartialContent::FunctionCallOutput {
				call_id: self.id.clone(),
				output: self.output(),
			},
		})
	}

	/// Change what `fields` names, leaving the rest as it stands.
	fn patch(&mut self, fields: ToolCallUpdateFields) {
		if let Some(title) = fields.title {
			self.title = title;
		}
		if let Some(raw_input) = &fields.raw_input {
			self.arguments = UpdateMapper::json(Some(raw_input));
		}
		if let Some(status) = fields.status {
			self.status = status;
		}
		if let Some(content) = fields.content {
			self.content = content;
		}
		if let Some(returned) = UpdateMapper::value(fields.raw_output.as_ref())
		{
			self.returned = Some(returned);
		}
	}

	/// Whether the call has its output.
	fn is_answered(&self) -> bool {
		matches!(
			self.status,
			ToolCallStatus::Completed | ToolCallStatus::Failed
		)
	}

	/// What the call's content says, a text as it is and a diff as the file
	/// and its lines, else what the tool returned.
	fn output(&self) -> String {
		let said = self
			.content
			.iter()
			.filter_map(|content| match content {
				ToolCallContent::Content(content) => match &content.content {
					ContentBlock::Text(text) => text.text.clone().xsome(),
					_ => None,
				},
				ToolCallContent::Diff(diff) => Self::diff(diff).xsome(),
				_ => None,
			})
			.collect::<Vec<_>>()
			.join("\n");
		match (&self.returned, said.is_empty()) {
			(Some(Value::Str(returned)), true) => returned.to_string(),
			(Some(returned), true) => returned.to_json_string(),
			_ => said,
		}
	}

	/// `diff` as its file, then each line taken out and each put in.
	fn diff(diff: &Diff) -> String {
		let old = diff.old_text.as_deref().unwrap_or_default().lines();
		core::iter::once(diff.path.display().to_string())
			.chain(old.map(|line| format!("- {line}")))
			.chain(diff.new_text.lines().map(|line| format!("+ {line}")))
			.collect::<Vec<_>>()
			.join("\n")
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
				let call = HarnessCall {
					id: call.tool_call_id.0.to_string(),
					title: call.title,
					arguments: Self::json(call.raw_input.as_ref()),
					status: call.status,
					content: call.content,
					returned: Self::value(call.raw_output.as_ref()),
				};
				posts.extend(call.posts());
				self.calls.retain(|made| made.id != call.id);
				self.calls.push(call);
				posts
			}
			SessionUpdate::ToolCallUpdate(update) => {
				let id = &*update.tool_call_id.0;
				if let Some(call) =
					self.calls.iter_mut().find(|call| call.id == *id)
				{
					call.patch(update.fields);
					return call.posts();
				}
				// a call an earlier turn made, its post that turn's, so its
				// output alone is recorded here
				let mut call = HarnessCall {
					id: id.to_string(),
					..default()
				};
				call.patch(update.fields);
				call.answer().into_iter().collect()
			}
			_ => Vec::new(),
		}
	}

	/// The posts `chunk` makes or grows, a chunk of another kind or message
	/// than the last starting a post of its own.
	fn chunk(
		&mut self,
		chunk: ContentChunk,
		reasoning: bool,
	) -> Vec<PostPartial> {
		let ContentBlock::Text(text) = chunk.content else {
			return Vec::new();
		};
		let message = chunk.message_id;
		let mut posts = Vec::new();
		if self.open.as_ref().is_some_and(|open| {
			open.reasoning != reasoning || open.message != message
		}) {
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
					message,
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

	/// The empty text of a turn that ended having said nothing.
	fn unsaid() -> PostPartial {
		PostPartial {
			key: PostPartialKey::Content {
				responses_id: "unsaid".into(),
				content_index: 0,
			},
			status: PostStatus::Completed,
			content: PartialContent::TextDone {
				text: String::new(),
				logprobs: Vec::new(),
			},
		}
	}

	/// Everything the turn left open, completed as it ends.
	fn end(&mut self) -> Vec<PostPartial> {
		let mut posts = self.finish();
		posts.extend(
			self.calls
				.drain(..)
				.filter(|call| !call.is_answered())
				.map(|call| call.call(PostStatus::Completed)),
		);
		posts
	}

	/// `raw` as a JSON string, an empty object where absent.
	fn json<T: Serialize>(raw: Option<&T>) -> String {
		Self::value(raw)
			.map(|value| value.to_json_string())
			.unwrap_or_else(|| "{}".to_string())
	}

	/// `raw` as a value, where present and readable.
	fn value<T: Serialize>(raw: Option<&T>) -> Option<Value> {
		raw.and_then(|raw| Value::from_serde(raw).ok())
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

	/// The output `updates` leave the call `one` with.
	fn output(updates: &[&str]) -> String {
		map(updates)
			.into_iter()
			.last()
			.map(|(_, output)| output)
			.unwrap()
	}

	/// REGRESSION: an update names only what changed, and an output sent
	/// before the bare status completing its call was recorded as empty.
	#[beet_core::test]
	fn an_output_sent_before_its_call_completes_is_kept() {
		let call = r#"{"sessionUpdate": "tool_call", "toolCallId": "one", "title": "read"}"#;
		let content = r#"{"sessionUpdate": "tool_call_update", "toolCallId": "one", "content": [{"type": "content", "content": {"type": "text", "text": "the notes"}}]}"#;
		let completed = r#"{"sessionUpdate": "tool_call_update", "toolCallId": "one", "status": "completed"}"#;
		output(&[call, content, completed]).xpect_eq("the notes");
		// and one sent after it
		output(&[call, completed, content]).xpect_eq("the notes");
	}

	/// An edit is said as its lines, and a call with no content as what its
	/// tool returned.
	#[beet_core::test]
	fn an_output_is_a_diff_or_what_was_returned() {
		let diff = r#"{"sessionUpdate": "tool_call", "toolCallId": "one", "title": "edit", "status": "completed", "content": [{"type": "diff", "path": "notes.md", "oldText": "beets", "newText": "beets\nand leeks"}]}"#;
		output(&[diff]).xpect_eq("notes.md\n- beets\n+ beets\n+ and leeks");
		let returned = r#"{"sessionUpdate": "tool_call", "toolCallId": "one", "title": "count", "status": "completed", "rawOutput": {"beets": 3}}"#;
		output(&[returned]).xpect_eq(r#"{"beets":3}"#);
	}

	/// A call is named by the last title it was given.
	#[beet_core::test]
	fn a_call_takes_a_later_title() {
		let mut mapper = UpdateMapper::default();
		mapper.map(
			json_ext::from_str(
				r#"{"sessionUpdate": "tool_call", "toolCallId": "one", "title": "read"}"#,
			)
			.unwrap(),
		);
		let posts = mapper.map(json_ext::from_str(r#"{"sessionUpdate": "tool_call_update", "toolCallId": "one", "title": "read notes.md"}"#).unwrap());
		posts
			.into_iter()
			.any(|post| {
				matches!(post.content, PartialContent::FunctionCall { name, .. } if name == "read notes.md")
			})
			.xpect_true();
	}

	/// Two messages back to back are two posts, and chunks of one message
	/// are one.
	#[beet_core::test]
	fn each_message_is_a_post() {
		let mut mapper = UpdateMapper::default();
		let mut said = Vec::new();
		for (message, text) in [("a", "one "), ("a", "beet"), ("b", "leeks")] {
			let update = format!(
				r#"{{"sessionUpdate": "agent_message_chunk", "messageId": "{message}", "content": {{"type": "text", "text": "{text}"}}}}"#
			);
			said.extend(mapper.map(json_ext::from_str(&update).unwrap()));
		}
		said.extend(mapper.end());
		said.into_iter()
			.filter_map(|post| match post.content {
				PartialContent::TextDone { text, .. } => text.xsome(),
				_ => None,
			})
			.collect::<Vec<_>>()
			.xpect_eq(vec!["one beet".to_string(), "leeks".to_string()]);
	}
}
