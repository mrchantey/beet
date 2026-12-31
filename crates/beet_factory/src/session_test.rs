//! What the tests of the factory's sessions share: a factory holding one, and
//! a harness speaking ACP with no process.
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_net::prelude::*;
use beet_thread::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// A factory whose plan `chat` is held by the runner `r3`, its review's
/// summary written and its draft open, in a folder of the test's own.
pub fn factory() -> (TempDir, PathBuf, PathBuf) {
	let temp = TempDir::new().unwrap();
	let root = Path::new(temp.path().as_ref() as &str).to_path_buf();
	let factory = root.join("factory");
	let review = factory.join("plans/started/chat/reviews/1-words");
	fs_ext::create_dir_all(&review).unwrap();
	fs_ext::write(
		factory.join("plans/started/chat/index.md"),
		"+++\n[Goal]\nphase = \"1\"\nrepositories = [\"beet\"]\n+++\n\n# Chat\n",
	)
	.unwrap();
	fs_ext::write(review.join("1-summary.md"), "the summary").unwrap();
	fs_ext::write(review.join("2-draft.md"), "").unwrap();
	let runners = root.join("runners");
	fs_ext::create_dir_all(runners.join("r3/cache/factory")).unwrap();
	fs_ext::write(runners.join("r3/cache/factory/held"), "chat\n").unwrap();
	(temp, factory, runners)
}

/// Declare beneath `root` that its sessions' threads are kept as json in
/// `store`, over a package of its own where it has none.
pub fn keep_sessions(world: &mut World, root: Entity, store: &BlobStore) {
	let kept = world
		.spawn((
			ChildOf(root),
			store.clone(),
			JsonTableStore::over(store.clone()).unwrap(),
		))
		.id();
	world.spawn((ChildOf(root), DocFolder {
		path: fwd_path!("sessions"),
		store: Some(kept),
		partition: DocPartition::Child,
		backup: Duration::ZERO,
		..default()
	}));
	world
		.entity_mut(root)
		.insert_if_new(DocStore::new(TableDocStore::temp()));
}

/// A harness answering each prompt `done: <its last block>`, the
/// operator's post following the thread's notes, over the lines it is
/// given.
pub fn fake_harness(world: &mut World) -> AcpHarness {
	fake_harness_playing(world, [])
}

/// How a fake harness takes a prompt, those after its script answered.
#[derive(Clone, Copy)]
pub enum FakeTurn {
	/// Ends on an error, as a usage limit does.
	Fails,
	/// Says `working` and begins a tool call it never ends, as one whose
	/// service stops.
	Hangs,
}

/// [`fake_harness`], taking its first prompts by `script`.
pub fn fake_harness_playing(
	world: &mut World,
	script: impl IntoIterator<Item = FakeTurn>,
) -> AcpHarness {
	let mut script = script.into_iter().collect::<Vec<_>>().into_iter();
	let (to_harness, lines) = async_channel::unbounded::<String>();
	let (outgoing, from_harness) = async_channel::unbounded::<String>();
	world.run_async(async move |_| -> Result {
		let raw = outgoing.clone();
		let connection = AcpConnection::new(outgoing);
		while let Ok(line) = lines.recv().await {
			let AcpMessage::Request { id, method, params } =
				AcpMessage::parse(&line)?
			else {
				continue;
			};
			let answer = match method.as_str() {
				"initialize" => value!({
					"protocolVersion": 1,
					"agentCapabilities": { "loadSession": true }
				}),
				"session/new" => value!({ "sessionId": "held" }),
				"session/prompt" => match script.next() {
					Some(FakeTurn::Fails) => {
						raw.try_send(
							value!({
								"jsonrpc": "2.0",
								"id": Value::from_serde(&id)?,
								"error": { "code": -32603, "message": "usage limit reached" }
							})
							.to_json_string(),
						)?;
						continue;
					}
					Some(FakeTurn::Hangs) => {
						for update in [
							value!({
								"sessionUpdate": "agent_message_chunk",
								"content": { "type": "text", "text": "working" }
							}),
							value!({
								"sessionUpdate": "tool_call",
								"toolCallId": "c1",
								"title": "build",
								"status": "in_progress"
							}),
						] {
							connection.notify(
								"session/update",
								&value!({ "sessionId": "held", "update": update }),
							)?;
						}
						continue;
					}
					None => {
						let text = params
							.get("prompt")
							.and_then(|prompt| prompt.as_list().ok())
							.and_then(|prompt| prompt.last())
							.and_then(|block| block.get("text"))
							.and_then(|text| text.as_str().ok())
							.unwrap_or_default()
							.to_string();
						connection.notify(
							"session/update",
							&value!({
								"sessionId": "held",
								"update": {
									"sessionUpdate": "agent_message_chunk",
									"content": { "type": "text", "text": format!("done: {text}") }
								}
							}),
						)?;
						value!({ "stopReason": "end_turn" })
					}
				},
				_ => Value::Null,
			};
			connection.respond(id, Ok(answer))?;
		}
		Ok(())
	});
	AcpHarness::new("fake")
		.with_transport(move || (from_harness.clone(), to_harness.clone()))
}

/// Update `app` until `done` holds, failing as `what`, with what each session
/// was at, after ten seconds.
pub fn pump_until(
	app: &mut App,
	what: &str,
	done: impl Fn(&mut World) -> bool,
) {
	let started = Instant::now();
	while started.elapsed() < Duration::from_secs(10) {
		app.update();
		if done(app.world_mut()) {
			return;
		}
		std::thread::sleep(Duration::from_millis(10));
	}
	let world = app.world_mut();
	let states = world
		.query::<(&RunnerSession, &SessionState)>()
		.iter(world)
		.map(|(session, state)| format!("{}: {state:?}", session.plan))
		.collect::<Vec<_>>();
	let turns = world
		.query_filtered::<Entity, With<AgentTurn>>()
		.iter(world)
		.count();
	let posts = world
		.query::<&ThreadRecords>()
		.iter(world)
		.flat_map(|records| records.posts())
		.map(|post| format!("{post:?}"))
		.collect::<Vec<_>>();
	panic!(
		"never {what}\nsessions: {states:?}\nturns: {turns}\nposts: {posts:#?}"
	);
}
