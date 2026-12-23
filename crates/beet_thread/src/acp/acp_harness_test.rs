//! An [`AcpHarness`] speaking to an [`AcpServer`] in the same world, so
//! each half is proven against the other: the harness's thread records what
//! the server's held thread, its agent the mock, says.
use crate::prelude::*;
use crate::types::hold_thread::held_test::*;
use beet_action::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;

/// A person and an agent echoing each prompt.
const ECHO: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<CreateActor name="Person" kind="User" {UserInput}/>
		<CreateActor name="Agent" kind="Agent" {MockPostStreamer}/>
	</Sequence></Repeat>
</Thread>
"#;

/// An agent reading a file with a tool of its own, then saying so.
const TOOL: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<CreateActor name="Person" kind="User" {UserInput}/>
		<RepeatWhileFunctionCallOutput>
			<CreateActor name="Agent" kind="Agent" {MockPostStreamer{script:[Call{tool:"read-blob", arguments:{path:"notes.md"}}, Text("read it")]}}>
				<Router><StoreToolset read_only=true/></Router>
			</CreateActor>
		</RepeatWhileFunctionCallOutput>
	</Sequence></Repeat>
</Thread>
"#;

/// [`TOOL`], the call asking permission first.
const PERMISSION: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<CreateActor name="Person" kind="User" {UserInput}/>
		<RepeatWhileFunctionCallOutput>
			<CreateActor name="Agent" kind="Agent" {MockPostStreamer{script:[Call{tool:"read-blob", arguments:{path:"notes.md"}}, Text("read it")]}}>
				<Router {AskPermission}><StoreToolset read_only=true/></Router>
			</CreateActor>
		</RepeatWhileFunctionCallOutput>
	</Sequence></Repeat>
</Thread>
"#;

/// An agent writing until it is interrupted.
const HOLD: &str = r#"
<Thread {Sequence}>
	<Repeat><Sequence>
		<CreateActor name="Person" kind="User" {UserInput}/>
		<CreateActor name="Agent" kind="Agent" {MockPostStreamer{script:[Hold("thinking")]}}/>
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
	let (mut app, router, _) = url_space_in(
		app,
		&[("Agent.bsx", template), ("notes.md", "the notes")],
		"",
	)
	.await;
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
	let seed = seed.to_string();
	let root = app
		.world_mut()
		.spawn((Repeat::new(), children![(
			Thread::default(),
			Sequence::new(),
			children![
				(
					Actor::new_with_id(
						actor_id!("operator"),
						"Operator",
						ActorKind::User
					),
					UserInput,
					OnSpawn::new(move |entity| {
						entity.with_child(Post::spawn(seed));
					}),
				),
				(
					Actor::new_with_id(
						actor_id!("harness"),
						"Harness",
						ActorKind::Agent
					),
					harness,
				),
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
	(app, Client { window, agent })
}

impl Client {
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
			.any(|post| post.log::<Choice>().is_some())
	});
	let (choice, option) = client
		.records(app.world())
		.posts()
		.iter()
		.find_map(|post| {
			let put = post.log::<Choice>()?;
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
