//! An [`AcpServer`] driven over a transport as an editor drives it, its
//! held thread's agent the mock.
use crate::prelude::*;
use crate::types::hold_thread::held_test::*;
use agent_client_protocol_schema::ProtocolVersion;
use agent_client_protocol_schema::v1::AGENT_METHOD_NAMES;
use agent_client_protocol_schema::v1::CLIENT_METHOD_NAMES;
use agent_client_protocol_schema::v1::CancelNotification;
use agent_client_protocol_schema::v1::ClientCapabilities;
use agent_client_protocol_schema::v1::CloseSessionRequest;
use agent_client_protocol_schema::v1::ContentBlock;
use agent_client_protocol_schema::v1::CreateElicitationRequest;
use agent_client_protocol_schema::v1::CreateElicitationResponse;
use agent_client_protocol_schema::v1::ElicitationAcceptAction;
use agent_client_protocol_schema::v1::ElicitationCapabilities;
use agent_client_protocol_schema::v1::ElicitationContentValue;
use agent_client_protocol_schema::v1::ElicitationFormCapabilities;
use agent_client_protocol_schema::v1::InitializeRequest;
use agent_client_protocol_schema::v1::InitializeResponse;
use agent_client_protocol_schema::v1::ListSessionsRequest;
use agent_client_protocol_schema::v1::ListSessionsResponse;
use agent_client_protocol_schema::v1::LoadSessionRequest;
use agent_client_protocol_schema::v1::NewSessionRequest;
use agent_client_protocol_schema::v1::NewSessionResponse;
use agent_client_protocol_schema::v1::PromptRequest;
use agent_client_protocol_schema::v1::PromptResponse;
use agent_client_protocol_schema::v1::RequestId;
use agent_client_protocol_schema::v1::RequestPermissionOutcome;
use agent_client_protocol_schema::v1::RequestPermissionRequest;
use agent_client_protocol_schema::v1::RequestPermissionResponse;
use agent_client_protocol_schema::v1::SelectedPermissionOutcome;
use agent_client_protocol_schema::v1::SessionId;
use agent_client_protocol_schema::v1::SessionNotification;
use agent_client_protocol_schema::v1::SessionUpdate;
use agent_client_protocol_schema::v1::StopReason;
use agent_client_protocol_schema::v1::ToolCallStatus;
use beet_action::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// A person and an agent answering each prompt in two chunks, the second
/// held until the test releases it.
const CHUNKS: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer{script:[Chunks(["Hello", ", world"])]}}/>
	</Sequence></Repeat>
</Thread>
"#;

/// A person and an agent echoing each prompt.
const ECHO: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer}/>
	</Sequence></Repeat>
</Thread>
"#;

/// An agent writing until it is interrupted.
const HOLD: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer{script:[Hold("thinking")]}}/>
	</Sequence></Repeat>
</Thread>
"#;

/// Two agents, one after the other, each writing until it is interrupted.
const RELAY: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {DocMeta{title:"First"}} {MockPostStreamer{script:[Hold("thinking")]}}/>
		<Actor kind="Agent" {DocMeta{title:"Second"}} {MockPostStreamer{script:[Hold("also thinking")]}}/>
	</Sequence></Repeat>
</Thread>
"#;

/// An agent saying nothing until it is interrupted, then echoing.
const SILENT: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer{script:[Silent("late")]}}/>
	</Sequence></Repeat>
</Thread>
"#;

/// An agent reading a file, then saying so.
const TOOL: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<RepeatWhileFunctionCallOutput>
			<Actor kind="Agent" {MockPostStreamer{script:[Call{tool:"read-blob", arguments:{path:"notes.md"}}, Text("read it")]}}>
				<Router><StoreToolset read_only=true/></Router>
			</Actor>
		</RepeatWhileFunctionCallOutput>
	</Sequence></Repeat>
</Thread>
"#;

/// [`TOOL`], each call asking the person's permission first.
const PERMISSION: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<RepeatWhileFunctionCallOutput>
			<Actor kind="Agent" {MockPostStreamer{script:[Call{tool:"read-blob", arguments:{path:"notes.md"}}, Text("read it")]}}>
				<Router {AskPermission}><StoreToolset read_only=true/></Router>
			</Actor>
		</RepeatWhileFunctionCallOutput>
	</Sequence></Repeat>
</Thread>
"#;

/// An agent asking the person to choose a color.
const CHOICE: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<RepeatWhileFunctionCallOutput>
			<Actor kind="Agent" {MockPostStreamer{script:[Call{tool:"ask-choice", arguments:{question:"Which color?", options:["red", "blue"]}}, Text("chosen")]}}>
				<Router><Route path="ask-choice" {AskChoice}/></Router>
			</Actor>
		</RepeatWhileFunctionCallOutput>
	</Sequence></Repeat>
</Thread>
"#;

/// An editor's end of the connection: what it sends, and every message
/// the agent wrote it.
struct Editor {
	to_agent: async_channel::Sender<String>,
	from_agent: async_channel::Receiver<String>,
	next_id: i64,
	received: Vec<AcpMessage>,
}

impl Editor {
	/// Send `message` as one line.
	fn send(&self, message: Map) {
		self.to_agent
			.try_send(Value::Map(message).to_json_string())
			.unwrap();
	}

	/// A JSON-RPC 2.0 message with nothing in it yet.
	fn envelope() -> Map {
		let mut message = Map::default();
		message.insert("jsonrpc", Value::str("2.0"));
		message
	}

	/// Send the request `method` with `params`, answering its id.
	fn request(&mut self, method: &str, params: impl Serialize) -> RequestId {
		self.next_id += 1;
		let id = RequestId::Number(self.next_id);
		let mut message = Self::envelope();
		message.insert("id", Value::from_serde(&id).unwrap());
		message.insert("method", Value::str(method));
		message.insert("params", Value::from_serde(params).unwrap());
		self.send(message);
		id
	}

	/// Send the notification `method` with `params`.
	fn notify(&self, method: &str, params: impl Serialize) {
		let mut message = Self::envelope();
		message.insert("method", Value::str(method));
		message.insert("params", Value::from_serde(params).unwrap());
		self.send(message);
	}

	/// Answer the agent's request `id` with `result`.
	fn respond(&self, id: RequestId, result: impl Serialize) {
		let mut message = Self::envelope();
		message.insert("id", Value::from_serde(&id).unwrap());
		message.insert("result", Value::from_serde(result).unwrap());
		self.send(message);
	}

	/// Update `app` until what the agent wrote `holds`, naming `what` if it
	/// never does.
	fn pump_until(
		&mut self,
		app: &mut App,
		what: &str,
		holds: impl Fn(&[AcpMessage]) -> bool,
	) {
		let start = OwnClock::start();
		while start.elapsed() < Duration::from_secs(10) {
			while let Ok(line) = self.from_agent.try_recv() {
				self.received.push(AcpMessage::parse(&line).unwrap());
			}
			if holds(&self.received) {
				return;
			}
			app.update();
		}
		panic!("never {what}, having received {:#?}", self.received);
	}

	/// The answer to the request `id`, once it comes, read as a `T`.
	fn answer<T: DeserializeOwned>(
		&mut self,
		app: &mut App,
		id: RequestId,
	) -> T {
		let answered = id.clone();
		self.pump_until(app, &format!("answered `{id}`"), move |received| {
			received.iter().any(|message| {
				matches!(message, AcpMessage::Response { id, .. } if *id == answered)
			})
		});
		self.received
			.iter()
			.find_map(|message| match message {
				AcpMessage::Response {
					id: answered,
					result,
				} if *answered == id => result.clone().xsome(),
				_ => None,
			})
			.unwrap()
			.unwrap()
			.into_serde::<T>()
			.unwrap()
	}

	/// Send the request `method` with `params` and wait for its answer.
	fn call<T: DeserializeOwned>(
		&mut self,
		app: &mut App,
		method: &str,
		params: impl Serialize,
	) -> T {
		let id = self.request(method, params);
		self.answer(app, id)
	}

	/// Introduce an editor drawing forms when `forms`.
	fn initialize(&mut self, app: &mut App, forms: bool) -> InitializeResponse {
		let mut capabilities = ClientCapabilities::new();
		if forms {
			capabilities = capabilities.elicitation(
				ElicitationCapabilities::new()
					.form(ElicitationFormCapabilities::new()),
			);
		}
		self.call(
			app,
			AGENT_METHOD_NAMES.initialize,
			InitializeRequest::new(ProtocolVersion::V1)
				.client_capabilities(capabilities),
		)
	}

	/// A new session.
	fn new_session(&mut self, app: &mut App) -> SessionId {
		self.call::<NewSessionResponse>(
			app,
			AGENT_METHOD_NAMES.session_new,
			NewSessionRequest::new("/workspace"),
		)
		.session_id
	}

	/// Send `text` as a prompt of `session`, answering the request's id.
	fn prompt(&mut self, session: &SessionId, text: &str) -> RequestId {
		self.request(
			AGENT_METHOD_NAMES.session_prompt,
			PromptRequest::new(session.clone(), vec![ContentBlock::from(text)]),
		)
	}

	/// Why the prompt `id` ended, once it has.
	fn stop_reason(&mut self, app: &mut App, id: RequestId) -> StopReason {
		self.answer::<PromptResponse>(app, id).stop_reason
	}

	/// Every session update received, in order.
	fn updates(&self) -> Vec<SessionUpdate> { updates(&self.received) }

	/// The request the agent sent named `method`, its id and params read as
	/// a `T`, once it comes.
	fn agent_request<T: DeserializeOwned>(
		&mut self,
		app: &mut App,
		method: &'static str,
	) -> (RequestId, T) {
		self.pump_until(app, &format!("asked `{method}`"), move |received| {
			received.iter().any(|message| {
				matches!(message, AcpMessage::Request { method: asked, .. } if asked == method)
			})
		});
		self.received
			.iter()
			.find_map(|message| match message {
				AcpMessage::Request {
					id,
					method: asked,
					params,
				} if asked == method => {
					(id.clone(), params.clone().into_serde::<T>().unwrap())
						.xsome()
				}
				_ => None,
			})
			.unwrap()
	}
}

/// Every session update of `received`, in order.
fn updates(received: &[AcpMessage]) -> Vec<SessionUpdate> {
	received
		.iter()
		.filter_map(|message| match message {
			AcpMessage::Notification { method, params }
				if method == CLIENT_METHOD_NAMES.session_update =>
			{
				params
					.clone()
					.into_serde::<SessionNotification>()
					.unwrap()
					.update
					.xsome()
			}
			_ => None,
		})
		.collect()
}

/// Each update as a line a test reads: a chunk by its kind and text, a
/// tool call by its title and status.
fn describe(updates: &[SessionUpdate]) -> Vec<String> {
	let text = |block: &ContentBlock| match block {
		ContentBlock::Text(text) => text.text.clone(),
		other => format!("{other:?}"),
	};
	updates
		.iter()
		.map(|update| match update {
			SessionUpdate::UserMessageChunk(chunk) => {
				format!("user: {}", text(&chunk.content))
			}
			SessionUpdate::AgentMessageChunk(chunk) => {
				format!("agent: {}", text(&chunk.content))
			}
			SessionUpdate::AgentThoughtChunk(chunk) => {
				format!("thought: {}", text(&chunk.content))
			}
			SessionUpdate::ToolCall(call) => {
				format!("call {}: {:?}", call.title, call.status)
			}
			SessionUpdate::ToolCallUpdate(update) => {
				format!("update: {:?}", update.fields.status.unwrap())
			}
			other => format!("{other:?}"),
		})
		.collect()
}

/// Serve `template` as the agent of an [`AcpServer`] whose held thread
/// stops as soon as it is unattended, over a store holding a note, and
/// connect an editor.
async fn serve(template: &str) -> (App, Editor) {
	let mut app = App::new();
	app.add_plugins(MinimalPlugins)
		.install_types::<(ThreadPlugin, ServerPlugin)>();
	let (mut app, router, files) = url_space_in(
		app,
		&[("Agent.bsx", template), ("notes.md", "the notes")],
		"",
	)
	.await;
	ThreadStore::declare_folder(app.world_mut(), router, &files, "sessions");
	let (to_agent, lines) = async_channel::unbounded::<String>();
	let (outgoing, from_agent) = async_channel::unbounded::<String>();
	let server = app
		.world_mut()
		.spawn((
			ChildOf(router),
			AcpServer::default()
				.with_transport(move || (lines.clone(), outgoing.clone())),
			MountThreadStore::new(fwd_path!("sessions")),
			HoldThread {
				source: TemplateSource::document(fwd_path!("Agent.bsx")),
				until: HoldUntil::Unattended(Duration::ZERO),
			},
		))
		.id();
	// a live server parks its call, so its outcome is not the assertion
	app.world_mut()
		.entity_mut(server)
		.run_async_local(async move |server| {
			server
				.call::<Request, Response>(Request::from_cli_str(""))
				.await
				.ok();
			Ok(())
		});
	let editor = Editor {
		to_agent,
		from_agent,
		next_id: 0,
		received: Vec::new(),
	};
	(app, editor)
}

/// A session made and prompted is answered in the chunks its agent wrote,
/// the prompt never echoed, and the turn ends.
#[beet_core::test]
async fn answers_a_prompt_in_chunks() {
	let (mut app, mut editor) = serve(CHUNKS).await;
	editor
		.initialize(&mut app, false)
		.agent_capabilities
		.load_session
		.xpect_true();
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "hi");
	editor.pump_until(&mut app, "streamed the first chunk", |received| {
		!updates(received).is_empty()
	});
	describe(&editor.updates()).xpect_eq(vec!["agent: Hello".to_string()]);
	release(app.world_mut());
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
	describe(&editor.updates()).xpect_eq(vec![
		"agent: Hello".to_string(),
		"agent: , world".to_string(),
	]);
}

/// A tool call is reported as it is made and updated with its output, its
/// arguments the call's.
#[beet_core::test]
async fn reports_a_tool_call() {
	let (mut app, mut editor) = serve(TOOL).await;
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "read the notes");
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
	let updates = editor.updates();
	describe(&updates).xpect_eq(vec![
		"call read-blob: InProgress".to_string(),
		format!("update: {:?}", ToolCallStatus::Completed),
		"agent: read it".to_string(),
	]);
	match &updates[0] {
		SessionUpdate::ToolCall(call) => call
			.raw_input
			.as_ref()
			.unwrap()
			.to_string()
			.xpect_contains("notes.md"),
		other => panic!("no tool call: {other:?}"),
	};
}

/// A cancel interrupts the agent mid reply and ends the turn as
/// cancelled.
#[beet_core::test]
async fn a_cancel_ends_the_turn() {
	let (mut app, mut editor) = serve(HOLD).await;
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "think");
	editor.pump_until(&mut app, "started thinking", |received| {
		!updates(received).is_empty()
	});
	editor.notify(
		AGENT_METHOD_NAMES.session_cancel,
		CancelNotification::new(session.clone()),
	);
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::Cancelled);
}

/// An agent whose model is never reached: its turn begins and ends only by
/// an interrupt.
#[derive(Clone, Component)]
#[require(Action<(), Outcome> = Action::new_async(Self::action))]
struct Unreached;

impl PostStreamer for Unreached {
	fn provider_slug(&self) -> &str { "mock" }
	fn model_slug(&self) -> &str { "unreached" }
	fn stream_posts(
		&self,
		_caller: AsyncEntity,
	) -> BoxedFuture<'_, Result<PostStream>> {
		Box::pin(core::future::pending())
	}
}

/// REGRESSION: a cancel interrupted the turn being taken alone, so the next
/// agent of the sequence began, and the prompt ended between the two with it
/// still writing. That turn may be interrupted before its model is reached, so
/// it is the turns that are counted, never what the models were asked.
#[beet_core::test]
async fn a_cancel_stops_each_turn_the_prompt_begins() {
	let (mut app, mut editor) = serve(RELAY).await;
	let begun = Store::new(Vec::<Entity>::new());
	app.world_mut()
		.add_observer(move |ev: On<Add<AgentTurn>>| begun.push(ev.entity));
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "think");
	editor.pump_until(&mut app, "started thinking", |received| {
		!updates(received).is_empty()
	});
	let second = app
		.world_mut()
		.query_filtered::<Entity, (With<MockPostStreamer>, Without<AgentTurn>)>(
		)
		.single(app.world())
		.unwrap();
	app.world_mut()
		.entity_mut(second)
		.remove::<(MockPostStreamer, Action<(), Outcome>)>()
		.insert(Unreached);
	editor.notify(
		AGENT_METHOD_NAMES.session_cancel,
		CancelNotification::new(session.clone()),
	);
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::Cancelled);
	// neither agent still writes, nor does a turn begin after the prompt's end
	for _ in 0..10 {
		app.world_mut()
			.query::<&AgentTurn>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
		app.update();
	}
	let begun = begun.get();
	begun.len().xpect_eq(2);
	begun[1].xpect_eq(second);
}

/// REGRESSION: a session loaded while it was open had two windows, and the
/// client was sent each update by both.
#[beet_core::test]
async fn a_session_loaded_twice_says_each_update_once() {
	let (mut app, mut editor) = serve(ECHO).await;
	editor
		.initialize(&mut app, false)
		.agent_capabilities
		.session_capabilities
		.close
		.is_some()
		.xpect_true();
	let session = editor.new_session(&mut app);
	editor.call::<Value>(
		&mut app,
		AGENT_METHOD_NAMES.session_load,
		LoadSessionRequest::new(session.clone(), "/workspace"),
	);
	editor.received.clear();
	let prompt = editor.prompt(&session, "hi");
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
	describe(&editor.updates())
		.xpect_eq(vec!["agent: you said: hi".to_string()]);
}

/// A session is listed in the directory it was made in, and no other.
#[beet_core::test]
async fn lists_the_sessions_of_a_directory() {
	let (mut app, mut editor) = serve(ECHO).await;
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	for (cwd, listed) in [("/workspace", vec![session]), ("/elsewhere", vec![])]
	{
		editor
			.call::<ListSessionsResponse>(
				&mut app,
				AGENT_METHOD_NAMES.session_list,
				ListSessionsRequest::new().cwd(PathBuf::from(cwd)),
			)
			.sessions
			.into_iter()
			.map(|info| info.session_id)
			.collect::<Vec<_>>()
			.xpect_eq(listed);
	}
}

/// A turn cancelled before the agent says anything waits for the next
/// prompt, answering only that.
#[beet_core::test]
async fn a_cancel_before_a_word_waits_for_the_next_prompt() {
	let (mut app, mut editor) = serve(SILENT).await;
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "think");
	pump_until(&mut app, "began its turn", |world| {
		world
			.query::<&MockPostStreamer>()
			.iter(world)
			.any(|mock| mock.turns_begun() == 1)
	});
	editor.notify(
		AGENT_METHOD_NAMES.session_cancel,
		CancelNotification::new(session.clone()),
	);
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::Cancelled);
	editor.received.clear();
	let prompt = editor.prompt(&session, "again");
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
	describe(&editor.updates())
		.xpect_eq(vec!["agent: you said: again".to_string()]);
}

/// A session closed and loaded again replays its posts, the person's as
/// theirs, before the load answers, and is listed.
#[beet_core::test]
async fn a_loaded_session_replays_its_posts() {
	let (mut app, mut editor) = serve(ECHO).await;
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "hi");
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
	editor.call::<Value>(
		&mut app,
		AGENT_METHOD_NAMES.session_close,
		CloseSessionRequest::new(session.clone()),
	);
	pump_until(&mut app, "torn down", |world| held(world).is_empty());
	editor.received.clear();
	editor.call::<Value>(
		&mut app,
		AGENT_METHOD_NAMES.session_load,
		LoadSessionRequest::new(session.clone(), "/workspace"),
	);
	describe(&editor.updates()).xpect_eq(vec![
		"user: hi".to_string(),
		"agent: you said: hi".to_string(),
	]);
	editor
		.call::<ListSessionsResponse>(
			&mut app,
			AGENT_METHOD_NAMES.session_list,
			ListSessionsRequest::new(),
		)
		.sessions
		.into_iter()
		.map(|info| info.session_id)
		.collect::<Vec<_>>()
		.xpect_eq(vec![session]);
}

/// Loading a session no thread is refused as the protocol's unknown
/// session.
#[beet_core::test]
async fn refuses_an_unknown_session() {
	let (mut app, mut editor) = serve(ECHO).await;
	editor.initialize(&mut app, false);
	let id = editor.request(
		AGENT_METHOD_NAMES.session_load,
		LoadSessionRequest::new("1111111111111", "/workspace"),
	);
	let answered = id.clone();
	editor.pump_until(&mut app, "refused", move |received| {
		received.iter().any(|message| {
			matches!(message, AcpMessage::Response { id, result: Err(_) } if *id == answered)
		})
	});
}

/// A permission is asked about the call it gates, already reported, and
/// granted once the call runs.
#[beet_core::test]
async fn asks_a_permission() {
	let (mut app, mut editor) = serve(PERMISSION).await;
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "read the notes");
	let (id, request) = editor.agent_request::<RequestPermissionRequest>(
		&mut app,
		CLIENT_METHOD_NAMES.session_request_permission,
	);
	describe(&editor.updates())
		.xpect_eq(vec!["call read-blob: InProgress".to_string()]);
	request
		.options
		.iter()
		.map(|option| option.option_id.to_string())
		.collect::<Vec<_>>()
		.xpect_eq(
			Consent::ALL
				.iter()
				.map(|consent| consent.as_str().to_string())
				.collect::<Vec<_>>(),
		);
	editor.respond(
		id,
		RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
			SelectedPermissionOutcome::new(Consent::AllowOnce.as_str()),
		)),
	);
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
	describe(&editor.updates()).xpect_eq(vec![
		"call read-blob: InProgress".to_string(),
		format!("update: {:?}", ToolCallStatus::Completed),
		"agent: read it".to_string(),
	]);
}

/// A choice the agent puts is a form of its options to an editor drawing
/// forms, the option chosen the tool's answer.
#[beet_core::test]
async fn puts_a_choice_as_a_form() {
	let (mut app, mut editor) = serve(CHOICE).await;
	editor.initialize(&mut app, true);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "pick one");
	let (id, request) = editor.agent_request::<CreateElicitationRequest>(
		&mut app,
		CLIENT_METHOD_NAMES.elicitation_create,
	);
	request.message.xpect_eq("Which color?");
	editor.respond(
		id,
		CreateElicitationResponse::new(
			agent_client_protocol_schema::v1::ElicitationAction::Accept(
				ElicitationAcceptAction::new().content(BTreeMap::from([(
					"choice".to_string(),
					ElicitationContentValue::String("blue".into()),
				)])),
			),
		),
	);
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
	editor
		.updates()
		.iter()
		.any(|update| match update {
			SessionUpdate::ToolCallUpdate(update) => {
				update.fields.content.as_ref().is_some_and(|content| {
					format!("{content:?}").contains("blue")
				})
			}
			_ => false,
		})
		.xpect_true();
}

/// A choice put to an editor drawing no forms is a permission request
/// whose options are the choice's.
#[beet_core::test]
async fn puts_a_choice_as_options_without_forms() {
	let (mut app, mut editor) = serve(CHOICE).await;
	editor.initialize(&mut app, false);
	let session = editor.new_session(&mut app);
	let prompt = editor.prompt(&session, "pick one");
	let (id, request) = editor.agent_request::<RequestPermissionRequest>(
		&mut app,
		CLIENT_METHOD_NAMES.session_request_permission,
	);
	request
		.options
		.iter()
		.map(|option| option.name.clone())
		.collect::<Vec<_>>()
		.xpect_eq(vec!["red".to_string(), "blue".to_string()]);
	editor.respond(
		id,
		RequestPermissionResponse::new(RequestPermissionOutcome::Selected(
			SelectedPermissionOutcome::new("red"),
		)),
	);
	editor
		.stop_reason(&mut app, prompt)
		.xpect_eq(StopReason::EndTurn);
}

/// The editor closing its end resolves the parked call, so the process
/// exits like any completed run.
#[beet_core::test]
async fn the_editor_leaving_ends_the_run() {
	let (mut app, mut editor) = serve(ECHO).await;
	editor.initialize(&mut app, false);
	editor.new_session(&mut app);
	let server = app
		.world_mut()
		.query_filtered::<Entity, With<AcpServer>>()
		.single(app.world())
		.unwrap();
	app.world()
		.entity(server)
		.contains::<Running<Response>>()
		.xpect_true();
	let Editor { to_agent, .. } = editor;
	drop(to_agent);
	pump_until(&mut app, "ended the run", |world| {
		!world.entity(server).contains::<Running<Response>>()
	});
}
