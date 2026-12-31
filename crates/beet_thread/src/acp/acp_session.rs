//! [`AcpSession`], the window of one ACP session, and the systems sending
//! its thread to the client.
use super::acp_agent::UnknownSession;
use crate::prelude::*;
use crate::types::AgentTurn;
use crate::types::PersonTurn;
use agent_client_protocol_schema::v1::CLIENT_METHOD_NAMES;
use agent_client_protocol_schema::v1::ContentBlock;
use agent_client_protocol_schema::v1::ContentChunk;
use agent_client_protocol_schema::v1::CreateElicitationRequest;
use agent_client_protocol_schema::v1::CreateElicitationResponse;
use agent_client_protocol_schema::v1::ElicitationAction;
use agent_client_protocol_schema::v1::ElicitationContentValue;
use agent_client_protocol_schema::v1::ElicitationFormMode;
use agent_client_protocol_schema::v1::ElicitationSchema;
use agent_client_protocol_schema::v1::ElicitationSessionScope;
use agent_client_protocol_schema::v1::EnumOption;
use agent_client_protocol_schema::v1::MessageId;
use agent_client_protocol_schema::v1::PermissionOption;
use agent_client_protocol_schema::v1::PermissionOptionKind;
use agent_client_protocol_schema::v1::RequestPermissionOutcome;
use agent_client_protocol_schema::v1::RequestPermissionRequest;
use agent_client_protocol_schema::v1::RequestPermissionResponse;
use agent_client_protocol_schema::v1::SessionId;
use agent_client_protocol_schema::v1::SessionNotification;
use agent_client_protocol_schema::v1::SessionUpdate;
use agent_client_protocol_schema::v1::StopReason;
use agent_client_protocol_schema::v1::StringPropertySchema;
use agent_client_protocol_schema::v1::ToolCall;
use agent_client_protocol_schema::v1::ToolCallContent;
use agent_client_protocol_schema::v1::ToolCallId;
use agent_client_protocol_schema::v1::ToolCallStatus;
use agent_client_protocol_schema::v1::ToolCallUpdate;
use agent_client_protocol_schema::v1::ToolCallUpdateFields;
use agent_client_protocol_schema::v1::ToolKind;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::path::Path;

/// The window of one ACP session, a child of its [`AcpServer`] attending
/// the server's held thread: what of the thread it has sent the client, and
/// the prompt it is answering.
#[derive(Component)]
pub struct AcpSession {
	/// The session's id, its thread's.
	id: SessionId,
	/// The revision of the records last sent.
	sent: Revision,
	/// How many bytes of each post's text the client has, so a post still
	/// being written is sent as the chunks it grows by.
	streamed: HashMap<PostId, usize>,
	/// The tool calls the client has been told of.
	announced: HashSet<PostId>,
	/// The prompts this session posted, which the client shows already.
	own: HashSet<PostId>,
	/// The choices put to the client.
	asked: HashSet<PostId>,
	/// The prompt being answered, if any.
	prompt: Option<OpenPrompt>,
}

/// A prompt whose turn has not ended.
struct OpenPrompt {
	/// The prompt's post.
	post: PostId,
	/// Whether the client cancelled it.
	cancelled: bool,
	/// Fired once the turn ends, with why, or the error the behavior ended
	/// with.
	ended: OnceValue<Result<StopReason, String>>,
}

/// The name of the one field of the form a choice is put in.
const CHOICE_FIELD: &str = "choice";

impl AcpSession {
	/// The session `id`, its client sent the records up to `sent`.
	fn new(id: SessionId, sent: Revision) -> Self {
		Self {
			id,
			sent,
			streamed: default(),
			announced: default(),
			own: default(),
			asked: default(),
			prompt: None,
		}
	}

	/// Open a session of `server` on a new thread, whose work is in the
	/// directory `cwd`.
	///
	/// ## Errors
	///
	/// Errors when the server holds no thread, and when the join is refused.
	pub(super) async fn create(
		server: &AsyncEntity,
		cwd: &Path,
	) -> Result<SessionId> {
		let request = Request::get("acp")
			.with_param("new", "true")
			.with_param("directory", &cwd.to_string_lossy());
		Self::open(server, request, None).await
	}

	/// Open the session `id` of `server`, sending the client every post of
	/// its thread before answering. One already open is taken over, a prompt
	/// it is answering cancelled, so the client is sent each update once.
	///
	/// ## Errors
	///
	/// Errors as [`create`](Self::create), and when `id` names no thread in
	/// the server's folder.
	pub(super) async fn load(
		server: &AsyncEntity,
		id: SessionId,
	) -> Result<SessionId> {
		let request = Request::get("acp").with_param("thread", &id.to_string());
		let before = Self::find(server, id.clone()).await.ok();
		let loaded = Self::open(server, request, Some(id)).await?;
		// left only once the thread has its new window, so it is held on
		if let Some(before) = before {
			Self::leave(&before).await?;
		}
		loaded.xok()
	}

	/// A window of `server` joining the thread `request` enters, through the
	/// server's [`HoldThread`], replaying it where it is `session`'s.
	async fn open(
		server: &AsyncEntity,
		request: Request,
		session: Option<SessionId>,
	) -> Result<SessionId> {
		let world = server.world();
		let anchor = server.id();
		let (mount, hold) = world
			.with(move |world: &mut World| {
				(
					world.get::<MountThreadStore>(anchor).cloned(),
					world.get::<HoldThread>(anchor).cloned(),
				)
			})
			.await;
		let Some(hold) = hold else {
			bevybail!(
				"the `AcpServer` on {anchor} serves the thread its `HoldThread` \
				 holds, and declares none"
			);
		};
		let resolved = async {
			let entry = ThreadEntry::parse(request.parts().clone())?;
			Thread::resolve(&world, anchor, mount.as_ref(), &entry).await
		}
		.await;
		let resolved = match (resolved, &session) {
			(Ok(resolved), _) => resolved,
			// a session naming no thread of the folder is unknown
			(Err(err), Some(id)) => {
				debug!("no thread for the session `{id}`: {err}");
				return Err(UnknownSession(id.clone()).into());
			}
			(Err(err), None) => return Err(err),
		};
		let window = world
			.with(move |world: &mut World| {
				world.spawn((ChildOf(anchor), Thread::default())).id()
			})
			.await;
		if let Err(err) =
			ThreadJoins::join(&world, window, resolved, Some((hold, anchor)))
				.await
		{
			world
				.with(move |world: &mut World| {
					world.try_despawn(window).ok();
				})
				.await;
			return Err(err);
		}
		let window = world.entity(window);
		let loaded = session.is_some();
		// a session loaded replays its whole thread
		if loaded {
			while ThreadStore::read_older_into(&window).await? > 0 {}
		}
		window
			.with_world(move |world, entity| -> Result<SessionId> {
				let id = world
					.get::<Thread>(entity)
					.ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?
					.id();
				let records =
					world.get::<ThreadRecords>(entity).ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?;
				let mut session = Self::new(
					SessionId::new(id.to_string()),
					records.revision(),
				);
				if loaded {
					let connection = world
						.get::<AcpConnection>(anchor)
						.ok_or_else(|| {
							bevyhow!("the `AcpServer` {anchor} is not serving")
						})?
						.clone();
					let posts = records
						.posts()
						.iter()
						.map(|post| post.id())
						.collect::<Vec<_>>();
					let choices = session.send(&connection, records, posts);
					Self::ask_each(world, entity, choices);
				}
				let id = session.id.clone();
				world.entity_mut(entity).insert(session);
				id.xok()
			})
			.await?
	}

	/// The window of the session `id` of `server`.
	///
	/// ## Errors
	///
	/// Errors as an [`UnknownSession`] when `server` has none.
	async fn find(server: &AsyncEntity, id: SessionId) -> Result<AsyncEntity> {
		let anchor = server.id();
		let found = id.clone();
		let window = server
			.world()
			.with(move |world: &mut World| {
				world
					.query::<(Entity, &ChildOf, &AcpSession)>()
					.iter(world)
					.find(|(_, parent, session)| {
						parent.parent() == anchor && session.id == found
					})
					.map(|(window, ..)| window)
			})
			.await;
		match window {
			Some(window) => server.world().entity(window).xok(),
			None => Err(UnknownSession(id).into()),
		}
	}

	/// Post `text` in the session `id` as its thread's first User actor and
	/// wait for the turn it began to end, answering why.
	///
	/// ## Errors
	///
	/// Errors when the session is unknown or already answering a prompt,
	/// its thread has no User actor, and when the behavior ends in an
	/// error.
	pub(super) async fn prompt(
		server: &AsyncEntity,
		id: SessionId,
		text: String,
	) -> Result<StopReason> {
		let (signal, ended) = OnceValue::oneshot();
		Self::find(server, id)
			.await?
			.with_world(move |world, entity| -> Result {
				let thread = world
					.get::<Thread>(entity)
					.ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?
					.id();
				if let Some(session) = world.get::<AcpSession>(entity)
					&& session.prompt.is_some()
				{
					bevybail!(
						"the session `{}` is answering a prompt already",
						session.id
					);
				}
				let post_id = world
					.get_mut::<ThreadRecords>(entity)
					.ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?
					.post_text(thread, None, text)?;
				let mut session =
					world.get_mut::<AcpSession>(entity).ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?;
				session.own.insert(post_id);
				session.prompt = Some(OpenPrompt {
					post: post_id,
					cancelled: false,
					ended: signal,
				});
				Ok(())
			})
			.await??;
		// waiting on the agent is its work, not this task's
		match AsyncSpawner::idle(ended.wait()).await {
			Ok(reason) => reason.xok(),
			Err(err) => bevybail!("the agent ended in an error: {err}"),
		}
	}

	/// Cancel the prompt the session `id` is answering, if any: each turn
	/// its held thread is taking is interrupted, as is each it begins until
	/// it waits on the person again, and the prompt then ends
	/// ([`settle_prompts`]).
	///
	/// ## Errors
	///
	/// Errors when the session is unknown.
	pub(super) async fn cancel(server: &AsyncEntity, id: SessionId) -> Result {
		Self::find(server, id)
			.await?
			.with_world(|world, entity| {
				let Some(mut session) = world.get_mut::<AcpSession>(entity)
				else {
					return;
				};
				let Some(prompt) = session.prompt.as_mut() else {
					return;
				};
				prompt.cancelled = true;
				Self::interrupt(world, entity);
			})
			.await
	}

	/// Close the session `id`: a prompt it is answering is cancelled and
	/// ends at once, and its window leaves the thread.
	///
	/// ## Errors
	///
	/// Errors when the session is unknown.
	pub(super) async fn close(server: &AsyncEntity, id: SessionId) -> Result {
		Self::leave(&Self::find(server, id).await?).await
	}

	/// End the session window `window`, a prompt it is answering cancelled.
	async fn leave(window: &AsyncEntity) -> Result {
		window
			.with_world(|world, entity| {
				if let Some(prompt) = world
					.get_mut::<AcpSession>(entity)
					.and_then(|mut session| session.prompt.take())
				{
					Self::interrupt(world, entity);
					prompt.ended.signal(Ok(StopReason::Cancelled));
				}
				world.try_despawn(entity).ok();
			})
			.await
	}

	/// Every thread in the folder the mount of `server` names.
	///
	/// ## Errors
	///
	/// Errors when the server mounts no store, or it cannot be read.
	pub(super) async fn threads(server: &AsyncEntity) -> Result<Vec<Thread>> {
		let world = server.world();
		let anchor = server.id();
		let mount = world
			.with(move |world: &mut World| {
				world.get::<MountThreadStore>(anchor).cloned()
			})
			.await
			.ok_or_else(|| {
				bevyhow!(
					"the `AcpServer` on {anchor} lists the threads its \
					 `MountThreadStore` names, and declares none"
				)
			})?;
		let entry = ThreadEntry::parse(Request::get("acp").parts().clone())?;
		let resolved =
			Thread::resolve(&world, anchor, Some(&mount), &entry).await?;
		match resolved.store() {
			Some(store) => store.threads().await,
			None => Vec::new().xok(),
		}
	}

	/// The canonical window of the held thread `window` attends.
	fn canonical(world: &World, window: Entity) -> Option<Entity> {
		let root = world.get::<AttendeeOf>(window)?.0;
		world.get::<HeldThread>(root)?.window().xsome()
	}

	/// Interrupt each turn the held thread `window` attends is taking.
	fn interrupt(world: &mut World, window: Entity) {
		let Some(canonical) = Self::canonical(world, window) else {
			return;
		};
		let turns = world
			.with_state::<(Query<&Children>, Query<(), With<AgentTurn>>), _>(
				|(children, turns)| {
					children
						.iter_descendants_inclusive(canonical)
						.filter(|entity| turns.contains(*entity))
						.collect::<Vec<_>>()
				},
			);
		for turn in turns {
			world.trigger(InterruptTurn::new(turn));
		}
	}

	/// Send the client what each of `posts` says, in order, answering the
	/// choices among them it is yet to be asked, now marked asked.
	fn send(
		&mut self,
		connection: &AcpConnection,
		records: &ThreadRecords,
		posts: impl IntoIterator<Item = PostId>,
	) -> Vec<PostId> {
		let mut choices = Vec::new();
		for id in posts {
			let Some(post) = records.post(id) else {
				continue;
			};
			if post.is::<Choice>() {
				if records.chosen(id).is_none() && self.asked.insert(id) {
					choices.push(id);
				}
				continue;
			}
			for update in self.updates(records, post) {
				let notification =
					SessionNotification::new(self.id.clone(), update);
				if let Err(err) = connection
					.notify(CLIENT_METHOD_NAMES.session_update, &notification)
				{
					warn!("the session `{}` sent nothing: {err}", self.id);
				}
			}
		}
		choices
	}

	/// What `post` says to the client, given what it has: the text a User
	/// or Agent actor wrote since it was last sent, reasoning as thought, a
	/// tool call once and its output as the call's update. A prompt this
	/// session posted, the client shows already, and a log or anything a
	/// System actor wrote says nothing.
	fn updates(
		&mut self,
		records: &ThreadRecords,
		post: &LoadedPost,
	) -> Vec<SessionUpdate> {
		if self.own.contains(&post.id()) {
			return Vec::new();
		}
		let Ok(kind) = records.actor(post.author()).map(ThreadActor::kind)
		else {
			return Vec::new();
		};
		let chunk = |text: String| {
			ContentChunk::new(ContentBlock::from(text))
				.message_id(MessageId::new(post.id().to_string()))
		};
		match (kind, AgentPost::new(post)) {
			(ThreadActorKind::User, Some(AgentPost::Text(text))) => self
				.grown(post, text.text())
				.map(|text| SessionUpdate::UserMessageChunk(chunk(text)))
				.into_iter()
				.collect(),
			(
				ThreadActorKind::Agent,
				Some(
					AgentPost::Text(text)
					| AgentPost::Refusal(text)
					| AgentPost::Error(text),
				),
			) => self
				.grown(post, text.text())
				.map(|text| SessionUpdate::AgentMessageChunk(chunk(text)))
				.into_iter()
				.collect(),
			(
				ThreadActorKind::Agent,
				Some(
					AgentPost::ReasoningContent(text)
					| AgentPost::ReasoningSummary(text),
				),
			) => self
				.grown(post, text.text())
				.map(|text| SessionUpdate::AgentThoughtChunk(chunk(text)))
				.into_iter()
				.collect(),
			(_, Some(AgentPost::FunctionCall(call))) if !post.in_progress() => {
				self.announce(call).into_iter().collect()
			}
			(_, Some(AgentPost::FunctionCallOutput(output)))
				if !post.in_progress() =>
			{
				// a call is announced before its output, however the two
				// arrived
				let mut updates = output
					.call()
					.and_then(|call| records.post(call))
					.and_then(|call| match AgentPost::new(call)? {
						AgentPost::FunctionCall(call) => self.announce(call),
						_ => None,
					})
					.into_iter()
					.collect::<Vec<_>>();
				let status = match post.status() {
					PostStatus::Completed => ToolCallStatus::Completed,
					_ => ToolCallStatus::Failed,
				};
				updates.push(SessionUpdate::ToolCallUpdate(
					ToolCallUpdate::new(
						ToolCallId::new(output.call_id()),
						ToolCallUpdateFields::new().status(status).content(
							vec![ToolCallContent::from(
								output.output().to_string(),
							)],
						),
					),
				));
				updates
			}
			_ => Vec::new(),
		}
	}

	/// What `text`, the text of `post`, grew by since the client was last
	/// sent it, `None` when it has all of it.
	fn grown(&mut self, post: &LoadedPost, text: &str) -> Option<String> {
		let sent = self.streamed.entry(post.id()).or_default();
		// an edit rewriting what was sent is not a growth
		if text.len() <= *sent || !text.is_char_boundary(*sent) {
			return None;
		}
		let grown = text[*sent..].to_string();
		*sent = text.len();
		grown.xsome()
	}

	/// The tool call `call` announced, unless the client was told of it.
	fn announce(&mut self, call: FunctionCallView) -> Option<SessionUpdate> {
		if !self.announced.insert(call.post().id()) {
			return None;
		}
		let mut tool_call =
			ToolCall::new(ToolCallId::new(call.call_id()), call.name())
				.kind(ToolKind::Other)
				.status(ToolCallStatus::InProgress);
		tool_call.raw_input = json_ext::from_str(call.arguments()).ok();
		SessionUpdate::ToolCall(tool_call).xsome()
	}

	/// Put each of `choices` to the client of the session `window`, each in
	/// a task of the window's own, so leaving the session drops the ask.
	fn ask_each(world: &mut World, window: Entity, choices: Vec<PostId>) {
		for choice in choices {
			world
				.entity_mut(window)
				.run_async_local(async move |window| {
					Self::ask(window, choice).await
				});
		}
	}

	/// Put the choice `choice` to the client of the session `window` and
	/// post the option the person chose: a permission as the protocol's
	/// own, any other choice as a form where the client draws one, else as
	/// a permission whose options are the choice's. The person dismissing
	/// it, or another window answering first, posts nothing.
	async fn ask(window: AsyncEntity, choice: PostId) -> Result {
		let (connection, ask) = window
			.with_world(move |world, entity| -> Result<(AcpConnection, Ask)> {
				let server = world
					.get::<ChildOf>(entity)
					.ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?
					.parent();
				let connection =
					world.get::<AcpConnection>(server).cloned().ok_or_else(
						|| bevyhow!("the `AcpServer` {server} is not serving"),
					)?;
				let form =
					world.get::<AcpClient>(server).is_some_and(|client| {
						client.capabilities.elicitation.as_ref().is_some_and(
							|elicitation| elicitation.form.is_some(),
						)
					});
				let session = world
					.get::<AcpSession>(entity)
					.ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?
					.id
					.clone();
				let records =
					world.get::<ThreadRecords>(entity).ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?;
				let post = records
					.post(choice)
					.ok_or_else(|| bevyhow!("no choice {choice}"))?;
				let put = post.content::<Choice>().ok_or_else(|| {
					bevyhow!("the post {choice} is no choice")
				})?;
				let call = post.subject().and_then(|subject| {
					match records.post(subject)?.as_agent_post()? {
						AgentPost::FunctionCall(call) => {
							call.into_owned().xsome()
						}
						_ => None,
					}
				});
				(connection, Ask::new(session, choice, put, call, form)).xok()
			})
			.await??;
		let option = match ask {
			Ask::Permission(request) => {
				let response = connection
					.request::<RequestPermissionResponse>(
						CLIENT_METHOD_NAMES.session_request_permission,
						&request,
					)
					.await?;
				match response.outcome {
					RequestPermissionOutcome::Selected(selected) => {
						selected.option_id.0.to_string().xsome()
					}
					_ => None,
				}
			}
			Ask::Form(request) => {
				let response = connection
					.request::<CreateElicitationResponse>(
						CLIENT_METHOD_NAMES.elicitation_create,
						&request,
					)
					.await?;
				match response.action {
					ElicitationAction::Accept(accept) => accept
						.content
						.and_then(|mut content| content.remove(CHOICE_FIELD))
						.and_then(|value| match value {
							ElicitationContentValue::String(option) => {
								option.xsome()
							}
							_ => None,
						}),
					_ => None,
				}
			}
		};
		let Some(option) = option else {
			return Ok(());
		};
		window
			.with_world(move |world, entity| -> Result {
				let thread = world
					.get::<Thread>(entity)
					.ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?
					.id();
				world
					.get_mut::<ThreadRecords>(entity)
					.ok_or_else(|| {
						bevyhow!("the session window {entity} left")
					})?
					.choose(thread, None, choice, option.into())
			})
			.await?
	}
}

/// How a choice is put to the client.
enum Ask {
	/// The protocol's permission request, its options the choice's.
	Permission(RequestPermissionRequest),
	/// A form of one field whose options are the choice's.
	Form(CreateElicitationRequest),
}

impl Ask {
	/// How `choice`, the post `id`, put in the session `session` about the
	/// tool call `call` if any, is asked of a client drawing forms if `form`.
	fn new(
		session: SessionId,
		id: PostId,
		choice: Choice,
		call: Option<OwnedFunctionCall>,
		form: bool,
	) -> Self {
		if form && !choice.is_permission() {
			let options = choice
				.options
				.iter()
				.map(|option| {
					EnumOption::new(option.id.as_str(), &option.label)
				})
				.collect::<Vec<_>>();
			let schema = ElicitationSchema::new().property(
				CHOICE_FIELD,
				StringPropertySchema::new().one_of(options),
				true,
			);
			return Self::Form(CreateElicitationRequest::new(
				ElicitationFormMode::new(
					ElicitationSessionScope::new(session),
					schema,
				),
				match choice.details {
					Some(details) => {
						format!("{}\n\n{details}", choice.question)
					}
					None => choice.question,
				},
			));
		}
		// the call a permission gates, else the question as one
		let mut fields = ToolCallUpdateFields::new();
		fields.content = choice
			.details
			.clone()
			.map(|details| vec![ToolCallContent::from(details)]);
		let tool_call = match &call {
			Some(call) => {
				let mut fields = fields.title(call.name());
				fields.raw_input = json_ext::from_str(call.arguments()).ok();
				ToolCallUpdate::new(ToolCallId::new(call.call_id()), fields)
			}
			None => ToolCallUpdate::new(
				ToolCallId::new(format!("choice-{id}")),
				fields.title(choice.question.clone()),
			),
		};
		// the protocol has no neutral kind: beside options that give a consent,
		// one giving none is no leave to run anything, and in a plain question
		// every option is simply an answer
		let unsaid = match choice
			.options
			.iter()
			.any(|option| option.consent.is_some())
		{
			true => PermissionOptionKind::RejectOnce,
			false => PermissionOptionKind::AllowOnce,
		};
		let options = choice
			.options
			.iter()
			.map(|option| {
				let kind = match option.consent {
					Some(Consent::AllowAlways) => {
						PermissionOptionKind::AllowAlways
					}
					Some(Consent::RejectOnce) => {
						PermissionOptionKind::RejectOnce
					}
					Some(Consent::RejectAlways) => {
						PermissionOptionKind::RejectAlways
					}
					Some(Consent::AllowOnce) => PermissionOptionKind::AllowOnce,
					None => unsaid,
				};
				PermissionOption::new(
					option.id.to_string(),
					&option.label,
					kind,
				)
			})
			.collect();
		Self::Permission(RequestPermissionRequest::new(
			session, tool_call, options,
		))
	}
}

/// Send each session's client what changed in its thread since it was last
/// sent, and put each new choice to it.
pub(crate) fn send_session_updates(
	mut sessions: Query<(Entity, &ChildOf, &mut AcpSession, &ThreadRecords)>,
	connections: Query<&AcpConnection>,
	mut commands: Commands,
) {
	for (entity, parent, mut session, records) in sessions.iter_mut() {
		if records.revision() == session.sent {
			continue;
		}
		let Ok(connection) = connections.get(parent.parent()) else {
			continue;
		};
		let changed = records
			.changed_since(session.sent)
			.map(|(id, _)| id)
			.collect::<Vec<_>>();
		session.sent = records.revision();
		for choice in session.send(connection, records, changed) {
			commands
				.entity(entity)
				.queue_async_local(async move |window| {
					AcpSession::ask(window, choice).await
				});
		}
	}
}

/// End each prompt whose turn has ended, with why: the behavior finished,
/// or the person is waiting again, with an answer after the prompt that the
/// session has unless it was cancelled. A turn begun after its prompt was
/// cancelled, ie the next agent's in a sequence, is interrupted. Runs after
/// [`send_session_updates`], so the client has every update of the turn
/// before its end.
pub(crate) fn settle_prompts(
	mut sessions: Query<(&mut AcpSession, &ThreadRecords, Option<&AttendeeOf>)>,
	held: Query<&HeldThread>,
	records: Query<&ThreadRecords>,
	children: Query<&Children>,
	person_turns: Query<&PersonTurn>,
	agent_turns: Query<Ref<AgentTurn>>,
	mut commands: Commands,
) {
	for (mut session, session_records, attendee) in sessions.iter_mut() {
		let Some(prompt) = &session.prompt else {
			continue;
		};
		let held = attendee.and_then(|attendee| held.get(attendee.0).ok());
		let reason = match held {
			// the thread was torn down under the session
			None => Ok(StopReason::EndTurn).xsome(),
			Some(held) => match held.outcome() {
				Some(Ok(_)) => Ok(StopReason::EndTurn).xsome(),
				Some(Err(err)) => Err(err.clone()).xsome(),
				None => {
					let canonical = held.window();
					let under =
						|| children.iter_descendants_inclusive(canonical);
					let quiet = session_records.in_progress().next().is_none();
					match prompt.cancelled {
						true => {
							let mut taking = false;
							for (turn, begun) in under().filter_map(|entity| {
								(entity, agent_turns.get(entity).ok()?).xsome()
							}) {
								taking = true;
								if begun.is_added() {
									commands.trigger(InterruptTurn::new(turn));
								}
							}
							// one that has not read the prompt is about to
							// pass, and an agent to begin
							let waits =
								records.get(canonical).is_ok_and(|records| {
									records.post(prompt.post).is_some()
										&& under().any(|entity| {
											person_turns.get(entity).is_ok_and(
												|turn| turn.has_read(records),
											)
										})
								});
							(quiet && !taking && waits)
								.then_some(Ok(StopReason::Cancelled))
						}
						false => {
							let last =
								session_records.last_word().map(LoadedPost::id);
							let answered = last.is_some_and(|last| {
								last > prompt.post
									&& records
										.get(canonical)
										.ok()
										.and_then(ThreadRecords::last_word)
										.map(LoadedPost::id) == Some(last)
							});
							(quiet
								&& answered && under()
								.any(|entity| person_turns.contains(entity)))
							.then_some(Ok(StopReason::EndTurn))
						}
					}
				}
			},
		};
		if let Some(reason) = reason
			&& let Some(prompt) = session.prompt.take()
		{
			prompt.ended.signal(reason);
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The kind each of `options` is put to an editor as.
	fn kinds(options: Vec<ChoiceOption>) -> Vec<PermissionOptionKind> {
		let choice = Choice::new("Water them?", options);
		match Ask::new(
			SessionId::new("one"),
			PostId::now(),
			choice,
			None,
			false,
		) {
			Ask::Permission(request) => {
				request.options.iter().map(|option| option.kind).collect()
			}
			Ask::Form(_) => panic!("the client draws no forms"),
		}
	}

	/// REGRESSION: an option giving no consent was `allow_once` even among
	/// ones that do, so an editor allowing by itself could pick it.
	#[beet_core::test]
	fn an_option_without_consent_allows_nothing() {
		let allow = ChoiceOption {
			consent: Some(Consent::AllowOnce),
			..ChoiceOption::new("yes", "Yes")
		};
		kinds(vec![allow, ChoiceOption::new("other", "Something else")])
			.xpect_eq(vec![
				PermissionOptionKind::AllowOnce,
				PermissionOptionKind::RejectOnce,
			]);
		kinds(vec![
			ChoiceOption::new("red", "Red"),
			ChoiceOption::new("gold", "Gold"),
		])
		.xpect_eq(vec![PermissionOptionKind::AllowOnce; 2]);
	}
}
