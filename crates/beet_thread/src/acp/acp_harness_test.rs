//! An [`AcpHarness`] speaking to an [`AcpServer`] in the same world, so
//! each half is proven against the other: the harness's thread records what
//! the server's held thread, its agent the mock, says. What a server of
//! beet's never does is a [`Peer`]'s, answering by hand.
use crate::prelude::*;
use crate::types::hold_thread::held_test::*;
use agent_client_protocol_schema::v1::Error as AcpError;
use agent_client_protocol_schema::v1::RequestId;
use beet_action::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// A person and an agent echoing each prompt.
const ECHO: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer}/>
	</Sequence></Repeat>
</Thread>
"#;

/// An agent reading a file with a tool of its own, then saying so.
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

/// [`TOOL`], the call asking permission first.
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

/// An agent writing until it is interrupted.
const HOLD: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer{script:[Hold("thinking")]}}/>
	</Sequence></Repeat>
</Thread>
"#;

/// The harness's client thread: its window, and its agent's entity.
struct Client {
	window: Entity,
	agent: Entity,
}

/// An `App` whose [`AcpServer`] holds `template`, and a client thread whose
/// person opens with `seed` and whose agent is a harness speaking to the
/// server.
async fn serve(template: &str, seed: &str) -> (App, Client) {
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
	let (to_server, server_lines) = async_channel::unbounded::<String>();
	let (server_out, from_server) = async_channel::unbounded::<String>();
	let server = app
		.world_mut()
		.spawn((
			ChildOf(router),
			AcpServer::default().with_transport(move || {
				(server_lines.clone(), server_out.clone())
			}),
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
	let harness = AcpHarness::new("mock-harness")
		.with_transport(move || (from_server.clone(), to_server.clone()));
	let client = Client::spawn(&mut app, harness, seed);
	(app, client)
}

impl Client {
	/// A thread whose person opens with `seed` and whose agent is `harness`,
	/// running.
	fn spawn(app: &mut App, harness: AcpHarness, seed: &str) -> Self {
		let seed = seed.to_string();
		let root = app
			.world_mut()
			.spawn((Repeat::new(), children![(
				Thread::default(),
				Sequence::new(),
				children![
					(
						Actor::PERSON,
						DocMeta::titled("Operator"),
						UserInput,
						OnSpawn::new(move |entity| {
							entity.with_child(PostText::new(seed));
						}),
					),
					(Actor::AGENT, DocMeta::titled("Harness"), harness,),
				]
			)]))
			.id();
		ThreadRecords::reduce_now(app.world_mut());
		app.world_mut()
			.run_async(async move |world: AsyncWorld| -> Result {
				world.entity(root).call::<(), Outcome>(()).await?;
				Ok(())
			});
		let window = app.world().entity(root).get::<Children>().unwrap()[0];
		let agent = app
			.world_mut()
			.query::<(Entity, &ActorRef)>()
			.iter(app.world())
			.find(|(_, actor)| actor.0 == actor_id!("harness"))
			.unwrap()
			.0;
		Self { window, agent }
	}

	fn records<'a>(&self, world: &'a World) -> &'a ThreadRecords {
		world.get::<ThreadRecords>(self.window).unwrap()
	}

	/// Whether the client's thread holds a completed post of the harness
	/// saying `text`.
	fn holds(&self, world: &World, text: &str) -> bool {
		self.records(world).posts().iter().any(|post| {
			post.author() == &actor_id!("harness")
				&& post.status() == PostStatus::Completed
				&& post.text() == Some(text)
		})
	}

	/// The sessions the harness's posts name, oldest first.
	fn sessions(&self, world: &World) -> Vec<SmolStr> {
		let records = self.records(world);
		records
			.posts()
			.iter()
			.filter(|post| post.author() == &actor_id!("harness"))
			.filter_map(|post| records.meta(post.id()))
			.map(|meta| meta.response_id.clone())
			.collect()
	}

	/// What each error post of the harness says.
	fn errors(&self, world: &World) -> Vec<String> {
		self.records(world)
			.posts()
			.iter()
			.filter_map(|post| match AgentPost::new(post)? {
				AgentPost::ResponseError(error) => {
					error.text().to_string().xsome()
				}
				_ => None,
			})
			.collect()
	}

	/// The choice put to the thread, if any.
	fn choice(&self, world: &World) -> Option<PostId> {
		self.records(world)
			.posts()
			.iter()
			.find(|post| post.content::<Choice>().is_some())
			.map(|post| post.id())
	}

	/// Post `text` as the operator.
	fn post(&self, app: &mut App, text: &str) {
		let mut entity = app.world_mut().entity_mut(self.window);
		let thread = entity.get::<Thread>().unwrap().id();
		entity.get_mut::<ThreadRecords>().unwrap().upsert_post(
			AgentPost::new_text(
				actor_id!("operator"),
				thread,
				text,
				PostStatus::Completed,
			),
		);
	}
}

/// The harness prompts with what the thread holds and records the
/// server's agent's answer as its own, every turn in the one session.
#[beet_core::test]
async fn records_each_answer_in_one_session() {
	let (mut app, client) = serve(ECHO, "hi").await;
	pump_until(&mut app, "answered the first prompt", |world| {
		client.holds(world, "you said: hi")
	});
	client.post(&mut app, "again");
	pump_until(&mut app, "answered the second", |world| {
		client.holds(world, "you said: again")
	});
	let sessions = client.sessions(app.world());
	sessions.len().xpect_eq(2);
	sessions[0].xpect_eq(sessions[1].clone());
}

/// A harness started again, ie after a restart, loads the session its
/// thread recorded rather than opening another.
#[beet_core::test]
async fn a_new_link_loads_the_recorded_session() {
	let (mut app, client) = serve(ECHO, "hi").await;
	pump_until(&mut app, "answered the first prompt", |world| {
		client.holds(world, "you said: hi")
	});
	// a restart ends the adapter and its windows with the client's link
	app.world_mut()
		.entity_mut(client.agent)
		.remove::<AcpHarnessLink>();
	let windows = app
		.world_mut()
		.query_filtered::<Entity, With<AcpSession>>()
		.iter(app.world())
		.collect::<Vec<_>>();
	for window in windows {
		app.world_mut().entity_mut(window).despawn();
	}
	client.post(&mut app, "again");
	pump_until(&mut app, "answered after loading", |world| {
		client.holds(world, "you said: again")
	});
	let sessions = client.sessions(app.world());
	sessions[0].xpect_eq(sessions[1].clone());
}

/// The harness's own tool call is recorded with its output and never run
/// by the client, which has no tools.
#[beet_core::test]
async fn records_a_tool_call_without_running_it() {
	let (mut app, client) = serve(TOOL, "read the notes").await;
	pump_until(&mut app, "said it read them", |world| {
		client.holds(world, "read it")
	});
	let records = client.records(app.world());
	let output = records
		.posts()
		.iter()
		.find_map(|post| match AgentPost::new(post) {
			Some(AgentPost::FunctionCallOutput(output)) => {
				output.output().to_string().xsome()
			}
			_ => None,
		})
		.unwrap();
	output.xpect_contains("the notes");
	records
		.posts()
		.iter()
		.filter(|post| {
			matches!(AgentPost::new(post), Some(AgentPost::FunctionCall(_)))
		})
		.count()
		.xpect_eq(1);
}

/// A permission the harness asks is a choice in the client's thread, and
/// the option chosen there answers it.
#[beet_core::test]
async fn a_permission_is_a_choice_in_the_thread() {
	let (mut app, client) = serve(PERMISSION, "read the notes").await;
	pump_until(&mut app, "put the permission", |world| {
		client
			.records(world)
			.posts()
			.iter()
			.any(|post| post.content::<Choice>().is_some())
	});
	let (choice, option) = client
		.records(app.world())
		.posts()
		.iter()
		.find_map(|post| {
			let put = post.content::<Choice>()?;
			let allow = put
				.options
				.iter()
				.find(|option| option.label.to_lowercase().contains("allow"))?;
			(post.id(), allow.id.clone()).xsome()
		})
		.unwrap();
	let thread = app.world().get::<Thread>(client.window).unwrap().id();
	app.world_mut()
		.get_mut::<ThreadRecords>(client.window)
		.unwrap()
		.upsert_post(
			Chosen { option }
				.into_post(actor_id!("operator"), thread, choice)
				.unwrap(),
		);
	pump_until(&mut app, "said it read them", |world| {
		client.holds(world, "read it")
	});
}

/// Interrupting the harness's turn cancels the session's prompt, closing
/// the turn as interrupted.
#[beet_core::test]
async fn an_interrupt_cancels_the_prompt() {
	let (mut app, client) = serve(HOLD, "think").await;
	pump_until(&mut app, "began thinking", |world| {
		client.records(world).posts().iter().any(|post| {
			post.author() == &actor_id!("harness")
				&& post.text().is_some_and(|text| text.starts_with("thinking"))
		})
	});
	app.world_mut().trigger(InterruptTurn::new(client.agent));
	pump_until(&mut app, "closed the turn", |world| {
		client.records(world).posts().iter().any(|post| {
			post.author() == &actor_id!("harness")
				&& post.status() == PostStatus::Interrupted
		})
	});
}

/// A harness played by the test, reading what the client asks and answering
/// it in the order the test says.
struct Peer {
	lines: async_channel::Receiver<String>,
	connection: AcpConnection,
	/// What the connection writes to, for a request answered by the test.
	raw: async_channel::Sender<String>,
}

impl Peer {
	/// An `App` whose client speaks to a peer, its person opening with
	/// `seed`.
	fn serve(seed: &str) -> (App, Client, Self) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<(ThreadPlugin, ServerPlugin)>();
		app.init();
		let (to_peer, lines) = async_channel::unbounded::<String>();
		let (outgoing, from_peer) = async_channel::unbounded::<String>();
		let harness = AcpHarness::new("peer")
			.with_transport(move || (from_peer.clone(), to_peer.clone()))
			// never up while the suite's other tests hold the thread
			.with_cancel_wait(Duration::from_secs(60 * 60));
		let client = Client::spawn(&mut app, harness, seed);
		(app, client, Self {
			lines,
			connection: AcpConnection::new(outgoing.clone()),
			raw: outgoing,
		})
	}

	/// The next message the client sends, yielding to the host between
	/// updates, as wasm runs no timer in a synchronous loop.
	async fn next(&self, app: &mut App) -> AcpMessage {
		let started = OwnClock::start();
		while started.elapsed() < Duration::from_secs(10) {
			app.update();
			if let Ok(line) = self.lines.try_recv() {
				return AcpMessage::parse(&line).unwrap();
			}
			time_ext::sleep_millis(1).await;
		}
		panic!("the client sent nothing");
	}

	/// The client's next message, a request of `method`: answers it with
	/// `result`, and its params.
	async fn answer(
		&self,
		app: &mut App,
		method: &str,
		result: Value,
	) -> Value {
		self.reply(app, method, Ok(result)).await
	}

	/// As [`Self::answer`], `result` maybe an error.
	async fn reply(
		&self,
		app: &mut App,
		method: &str,
		result: Result<Value, AcpError>,
	) -> Value {
		let (id, params) = self.asked(app, method).await;
		self.connection.respond(id, result).unwrap();
		params
	}

	/// The client's next message, a request of `method`: its id and params.
	async fn asked(&self, app: &mut App, method: &str) -> (RequestId, Value) {
		match self.next(app).await {
			AcpMessage::Request {
				id,
				method: asked,
				params,
			} => {
				asked.as_str().xpect_eq(method);
				(id, params)
			}
			other => panic!("asked `{method}`, got {other:?}"),
		}
	}

	/// Open the session `s1`, loading none.
	async fn open(&self, app: &mut App) {
		self.answer(app, "initialize", value!({ "protocolVersion": 1 }))
			.await;
		self.answer(app, "session/new", value!({ "sessionId": "s1" }))
			.await;
	}

	/// Say `text` in the session `session`.
	fn say(&self, session: &str, text: &str) {
		self.connection
			.notify(
				"session/update",
				&value!({
					"sessionId": session,
					"update": {
						"sessionUpdate": "agent_message_chunk",
						"content": { "type": "text", "text": text }
					}
				}),
			)
			.unwrap();
	}

	/// Ask permission in the session `s1`, answering the request's id.
	fn ask_permission(&self) -> RequestId {
		let id = RequestId::Number(77);
		let request = value!({
			"jsonrpc": "2.0",
			"id": 77,
			"method": "session/request_permission",
			"params": {
				"sessionId": "s1",
				"toolCall": { "toolCallId": "c1", "title": "rm" },
				"options": [
					{ "optionId": "yes", "name": "Allow", "kind": "allow_once" },
					{ "optionId": "no", "name": "Reject", "kind": "reject_once" }
				]
			}
		});
		self.raw.try_send(request.to_json_string()).unwrap();
		id
	}

	/// Assert the client sends nothing over a while of updates, yielding as
	/// [`Self::next`] does.
	async fn hears_nothing(&self, app: &mut App) {
		for _ in 0..50 {
			app.update();
			time_ext::sleep_millis(2).await;
		}
		core::iter::from_fn(|| self.lines.try_recv().ok())
			.collect::<Vec<_>>()
			.xpect_empty();
	}
}

/// The end of a turn the harness meant.
fn end_turn() -> Value { value!({ "stopReason": "end_turn" }) }

/// The text of a prompt's blocks.
fn prompted(params: &Value) -> String { params.to_json_string() }

/// Restart the harness of `client`, as a service started again does.
fn restart(app: &mut App, client: &Client) {
	app.world_mut()
		.entity_mut(client.agent)
		.remove::<AcpHarnessLink>();
	for _ in 0..5 {
		app.update();
	}
}

/// A harness that lost its session is given a new one, told the whole thread,
/// its own words included.
#[beet_core::test]
async fn a_lost_session_begins_again_with_the_thread() {
	let (mut app, client, peer) = Peer::serve("hi");
	peer.open(&mut app).await;
	let (prompt, _) = peer.asked(&mut app, "session/prompt").await;
	peer.say("s1", "hello there");
	peer.connection.respond(prompt, Ok(end_turn())).unwrap();
	pump_until(&mut app, "answered", |world| {
		client.holds(world, "hello there")
	});
	restart(&mut app, &client);
	client.post(&mut app, "again");
	peer.answer(
		&mut app,
		"initialize",
		value!({ "protocolVersion": 1, "agentCapabilities": { "loadSession": true } }),
	).await;
	peer.reply(
		&mut app,
		"session/load",
		Err(AcpError::session_not_found("s1")),
	)
	.await;
	peer.answer(&mut app, "session/new", value!({ "sessionId": "s2" }))
		.await;
	let (prompt, params) = peer.asked(&mut app, "session/prompt").await;
	prompted(&params)
		.xpect_contains("s2")
		.xpect_contains("hi")
		.xpect_contains("hello there")
		.xpect_contains("again");
	peer.say("s2", "back");
	peer.connection.respond(prompt, Ok(end_turn())).unwrap();
	pump_until(&mut app, "answered in the new session", |world| {
		client.holds(world, "back")
	});
}

/// A session refused for any other reason fails its turn, and the next turn
/// asks a harness afresh rather than one with no session.
#[beet_core::test]
async fn a_refused_session_is_asked_for_again() {
	let (mut app, client, peer) = Peer::serve("hi");
	peer.answer(&mut app, "initialize", value!({ "protocolVersion": 1 }))
		.await;
	peer.reply(&mut app, "session/new", Err(AcpError::auth_required()))
		.await;
	pump_until(&mut app, "said it was refused", |world| {
		client.errors(world).len() == 1
	});
	app.world()
		.entity(client.agent)
		.contains::<AcpHarnessLink>()
		.xpect_false();
	client.post(&mut app, "again");
	peer.open(&mut app).await;
	peer.asked(&mut app, "session/prompt").await;
}

/// An interrupt answers the permission asked in its turn as cancelled and
/// closes its choice, and the next prompt waits for the turn to end, holding
/// nothing the old one said after.
#[beet_core::test]
async fn an_interrupt_ends_all_its_turn_asked() {
	let (mut app, client, peer) = Peer::serve("clean up");
	peer.open(&mut app).await;
	let (prompt, _) = peer.asked(&mut app, "session/prompt").await;
	peer.say("s1", "I will");
	let asked = peer.ask_permission();
	pump_until(&mut app, "put the permission", |world| {
		client.choice(world).is_some()
	});
	let choice = client.choice(app.world()).unwrap();
	app.world_mut().trigger(InterruptTurn::new(client.agent));

	// the cancel and the permission's answer, in either order
	let mut is_cancelled = false;
	let mut outcome = None;
	while !is_cancelled || outcome.is_none() {
		match peer.next(&mut app).await {
			AcpMessage::Notification { method, .. } => {
				method.as_str().xpect_eq("session/cancel");
				is_cancelled = true;
			}
			AcpMessage::Response { id, result } => {
				id.xpect_eq(asked.clone());
				outcome = Some(result.unwrap());
			}
			other => panic!("unexpected {other:?}"),
		}
	}
	outcome
		.unwrap()
		.to_json_string()
		.xpect_contains("cancelled");
	// the option rejecting stands, so no window offers it still
	client
		.records(app.world())
		.chosen(choice)
		.xpect_eq(Some("no".into()));

	client.post(&mut app, "stop there");
	peer.hears_nothing(&mut app).await;
	// REGRESSION: a turn interrupted as it waited forgot what it waited for,
	// so the one after it prompted over the turn still ending
	app.world_mut().trigger(InterruptTurn::new(client.agent));
	client.post(&mut app, "stop here instead");
	peer.hears_nothing(&mut app).await;
	peer.say("s1", "the tail of it");
	peer.connection
		.respond(prompt, Ok(value!({ "stopReason": "cancelled" })))
		.unwrap();
	let (prompt, params) = peer.asked(&mut app, "session/prompt").await;
	prompted(&params).xpect_contains("stop there");
	peer.say("s1", "stopped");
	peer.connection.respond(prompt, Ok(end_turn())).unwrap();
	pump_until(&mut app, "answered", |world| client.holds(world, "stopped"));
	client
		.records(app.world())
		.posts()
		.iter()
		.any(|post| post.text().is_some_and(|text| text.contains("the tail")))
		.xpect_false();
}

/// A harness that never ends the turn it was told to cancel is replaced once
/// its wait is up, the next prompt going to another.
#[beet_core::test]
async fn a_harness_that_never_cancels_is_replaced() {
	let (mut app, client, peer) = Peer::serve("clean up");
	peer.open(&mut app).await;
	peer.asked(&mut app, "session/prompt").await;
	app.world_mut()
		.get_mut::<AcpHarness>(client.agent)
		.unwrap()
		.cancel_wait = Duration::from_millis(1);
	app.world_mut().trigger(InterruptTurn::new(client.agent));
	match peer.next(&mut app).await {
		AcpMessage::Notification { method, .. } => {
			method.as_str().xpect_eq("session/cancel")
		}
		other => panic!("unexpected {other:?}"),
	};
	client.post(&mut app, "stop there");
	peer.asked(&mut app, "initialize").await;
}

/// A turn that ends having said nothing answers its prompt, which is not sent
/// again.
#[beet_core::test]
async fn a_silent_turn_is_not_prompted_again() {
	let (mut app, client, peer) = Peer::serve("hush");
	peer.open(&mut app).await;
	peer.answer(&mut app, "session/prompt", end_turn()).await;
	pump_until(&mut app, "recorded the silence", |world| {
		client.holds(world, "")
	});
	peer.hears_nothing(&mut app).await;
}

/// A turn a refusal or a limit ends is an error saying which, after what the
/// harness said.
#[beet_core::test]
async fn a_turn_cut_short_says_why() {
	let (mut app, client, peer) = Peer::serve("go on");
	peer.open(&mut app).await;
	let (prompt, _) = peer.asked(&mut app, "session/prompt").await;
	peer.say("s1", "so far");
	peer.connection
		.respond(prompt, Ok(value!({ "stopReason": "max_turn_requests" })))
		.unwrap();
	pump_until(&mut app, "said why", |world| {
		client.errors(world).len() == 1
	});
	client.holds(app.world(), "so far").xpect_true();
	client
		.errors(app.world())
		.remove(0)
		.xpect_contains("limit of requests");
	peer.hears_nothing(&mut app).await;
}
