//! The sessions the factory's service holds, a harness live in each runner
//! working a plan.
//!
//! Two ideas meet here and stay separate. A [`Runner`] is the environment,
//! ie `/runners/r3`, its clones, its build cache and its slice of the
//! machine. A [`Thread`] is the conversation, the posts its actors write.
//! A session joins them: the harness is an actor of the thread whose
//! process runs in the runner.
//!
//! ```mermaid
//! flowchart TD
//!     sessions["RunnerSessions, the service's"] --> session["RunnerSession, r3 working a plan"]
//!     session --> thread["Thread, sessions/r3/plan"]
//!     thread --> operator["Operator actor, posts prompts and replies"]
//!     thread --> harness["Harness actor, AcpHarness"]
//!     harness --> process["claude-agent-acp, in agents-r3.slice, cwd /runners/r3"]
//! ```
//!
//! The thread outlives the process. A harness that dies, or a service that
//! restarts, is started again and loads the session the thread recorded,
//! so the conversation is whole while the process is replaceable.
//!
//! - [`RunnerSessions`] holds every session on this machine, taking each up
//!   again as the service starts.
//! - [`RunnerSession`] is one, its [`SessionState`] read from the thread
//!   and the plan's reviews.
//! - [`StartPlan`] starts one, claiming a runner for a plan.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_net::prelude::*;
use beet_thread::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// The sessions the factory's service holds, each a plan's in a runner of
/// this machine, a child [`RunnerSession`] each. Declared in a table store,
/// where each session's thread is kept:
///
/// ```bsx
/// <FsStore path=".beet/sessions" {JsonTableStore}>
///     <RunnerSessions harness="claude-agent-acp" mode="bypassPermissions" order=["r3","r4","r5","r6"] urgent=["r1","r2"]/>
/// </FsStore>
/// ```
///
/// A runner holds a session while its `cache/factory/held` names the plan,
/// written by [`StartPlan`], so the service takes up every session it held
/// when its run starts again ([`CallOnStart`]), never a one-shot command of
/// the same entry, each continuing the newest thread its runner and
/// plan stored, and never one a plan started elsewhere, ie in an editor: a
/// plan moves to the service by being started from it.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(CallOnStart, Action<(), Outcome> = RunnerSessions::take_up())]
pub struct RunnerSessions {
	/// The harness's ACP adapter, ie `claude-agent-acp`.
	pub harness: SmolStr,
	/// The session mode a session is set to, ie `bypassPermissions`, the
	/// harness's own where unset.
	pub mode: Option<SmolStr>,
	/// The runners a start takes, in order, the first free first.
	pub order: Vec<SmolStr>,
	/// The runners an urgent start takes before [`order`](Self::order).
	pub urgent: Vec<SmolStr>,
	/// The folder holding the runners, [`Runner::ROOT`] where empty.
	pub root: SmolStr,
	/// The factory's folder, the process's own where empty.
	pub factory: SmolStr,
	/// The prefix of a runner's slice, `agents` where empty, so the runner
	/// `r3`'s harness runs in `agents-r3.slice`.
	pub slice: SmolStr,
}

impl Default for RunnerSessions {
	fn default() -> Self {
		Self {
			harness: "claude-agent-acp".into(),
			mode: None,
			order: Vec::new(),
			urgent: Vec::new(),
			root: default(),
			factory: default(),
			slice: default(),
		}
	}
}

/// One plan's session in a runner, held by [`RunnerSessions`]: the runner
/// it works in and the plan it works, its children the thread of the
/// operator and the harness taking turns, mounted under
/// `sessions/<runner>/<plan>`. The harness's process runs in the runner's
/// slice with the runner as its working directory, and is replaced when it
/// dies, while the thread, and so the session, carries on.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
#[require(SessionState)]
pub struct RunnerSession {
	/// The runner, ie `r3`.
	pub runner: SmolStr,
	/// The plan it runs.
	pub plan: SmolStr,
}

/// Where a [`RunnerSession`] stands, read from its thread and its plan
/// rather than a screen.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub enum SessionState {
	/// A turn is in flight.
	Running,
	/// A turn is in flight, a permission or choice it put unanswered.
	Asking,
	/// The turn ended with a review's draft open, so on the operator.
	Waiting,
	/// The turn ended any other way, ie at a usage limit or with no review,
	/// or none has begun.
	#[default]
	Stopped,
	/// The harness exited before its turn ended.
	Died,
}

impl SessionState {
	/// The state's word, ie `waiting`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Running => "running",
			Self::Asking => "asking",
			Self::Waiting => "waiting",
			Self::Stopped => "stopped",
			Self::Died => "died",
		}
	}
}

/// The operator's actor in every session.
const OPERATOR: ActorId = actor_id!("operator");
/// The harness's actor in every session.
const HARNESS: ActorId = actor_id!("harness");
/// What the harness says when it exits mid-turn ([`AcpHarness`]).
const LEFT: &str = "the harness left before ending its turn";

impl RunnerSessions {
	/// The folder holding the runners.
	pub fn root(&self) -> PathBuf {
		match self.root.is_empty() {
			true => PathBuf::from(Runner::ROOT),
			false => PathBuf::from(self.root.as_str()),
		}
	}

	/// The factory's folder.
	pub fn factory(&self) -> Result<PathBuf> {
		match self.factory.is_empty() {
			true => std::env::current_dir()?.xok(),
			false => PathBuf::from(self.factory.as_str()).xok(),
		}
	}

	/// Where the runner `runner` names the plan its session holds.
	fn held_file(&self, runner: &str) -> PathBuf {
		self.root().join(runner).join("cache/factory/held")
	}

	/// Take up each session a runner holds as the run starts, each a child
	/// whose thread is entered and run in a task of its own.
	fn take_up() -> Action<(), Outcome> {
		Action::new_async(async |cx: ActionContext| -> Result<Outcome> {
			let held = cx
				.caller
				.with_world(|world, entity| -> Result<Vec<Entity>> {
					let sessions =
						world.get::<Self>(entity).cloned().ok_or_else(
							|| bevyhow!("no `RunnerSessions` on {entity}"),
						)?;
					let mut held = Vec::new();
					for runner in sessions.urgent.iter().chain(&sessions.order)
					{
						let Ok(plan) =
							std::fs::read_to_string(sessions.held_file(runner))
						else {
							continue;
						};
						let plan = plan.trim();
						if plan.is_empty() {
							continue;
						}
						let session = RunnerSession {
							runner: runner.clone(),
							plan: plan.into(),
						};
						held.push(
							world
								.spawn((
									ChildOf(entity),
									sessions.session_bundle(session),
								))
								.id(),
						);
					}
					held.xok()
				})
				.await??;
			for session in held {
				RunnerSession::run(
					&cx.caller.world().entity(session),
					Request::default(),
				)
				.await?;
			}
			Outcome::PASS.xok()
		})
	}

	/// The bundle of `session`: its thread under a [`Repeat`] the run
	/// starts ([`RunThread`]), the operator posting and the harness
	/// answering.
	pub fn session_bundle(&self, session: RunnerSession) -> impl Bundle {
		let slice = match self.slice.is_empty() {
			true => "agents",
			false => self.slice.as_str(),
		};
		let mut harness = AcpHarness::new("systemd-run");
		// a scope of the runner's slice, so its cost is the runner's
		harness.args = vec![
			"--user".into(),
			"--scope".into(),
			"--quiet".into(),
			"--collect".into(),
			format!("--slice={slice}-{}.slice", session.runner).into(),
			"--".into(),
			self.harness.clone(),
		];
		harness.cwd = Some(
			self.root()
				.join(session.runner.as_str())
				.to_string_lossy()
				.into(),
		);
		harness.mode = self.mode.clone();
		let path = format!("sessions/{}/{}", session.runner, session.plan);
		(session, Repeat::new(), RunThread, children![(
			Thread::default(),
			Sequence::new(),
			MountThreadStore::new(FwdPath::new(path).unwrap_or_default()),
			children![
				(
					Actor::new_with_id(OPERATOR, "Operator", ActorKind::User),
					UserInput,
				),
				(
					Actor::new_with_id(HARNESS, "Harness", ActorKind::Agent),
					harness
				),
			]
		)])
	}
}

impl RunnerSession {
	/// Enter the session's thread with `request` and run its turns, in a
	/// task of the session's own, so the run outlives the caller.
	pub async fn run(session: &AsyncEntity, request: Request) -> Result {
		session
			.with_world(move |world, entity| {
				world.entity_mut(entity).run_async_local(
					async move |session| {
						session.call::<Request, Outcome>(request).await?;
						Ok(())
					},
				);
			})
			.await
	}

	/// The session's thread window, the first [`Thread`] beneath it.
	pub fn window(world: &World, session: Entity) -> Option<Entity> {
		world
			.get::<Children>(session)?
			.iter()
			.find(|child| world.get::<ThreadRecords>(*child).is_some())
	}

	/// The harness's behavior entity, the one carrying its [`AcpHarness`].
	fn harness(world: &World, window: Entity) -> Option<Entity> {
		world
			.get::<Children>(window)?
			.iter()
			.find(|child| world.get::<AcpHarness>(*child).is_some())
	}

	/// Post `text` as the operator in the session's thread, the prompt of
	/// the harness's next turn.
	///
	/// ## Errors
	///
	/// Errors when the session holds no thread yet.
	pub fn post(world: &mut World, session: Entity, text: &str) -> Result {
		let window = Self::window(world, session)
			.ok_or_else(|| bevyhow!("the session {session} holds no thread"))?;
		let thread = world
			.get::<Thread>(window)
			.ok_or_else(|| bevyhow!("the session {session} holds no thread"))?
			.id();
		world
			.get_mut::<ThreadRecords>(window)
			.ok_or_else(|| bevyhow!("the session {session} holds no thread"))?
			.upsert_post(AgentPost::new_text(
				OPERATOR,
				thread,
				text,
				PostStatus::Completed,
			));
		Ok(())
	}

	/// The state of the session, its turn read from its thread and a turn
	/// ended read against `awaiting`, whether its plan has a review awaiting
	/// the operator's reply.
	fn read_state(
		world: &World,
		session: Entity,
		awaiting: impl FnOnce() -> bool,
	) -> SessionState {
		let Some(window) = Self::window(world, session) else {
			return SessionState::Stopped;
		};
		let records = world.get::<ThreadRecords>(window);
		let asking = records.is_some_and(|records| {
			records.posts().iter().any(|post| {
				post.log::<Choice>().is_some()
					&& records.chosen(post.id()).is_none()
			})
		});
		let running = Self::harness(world, window)
			.is_some_and(|harness| world.get::<AgentTurn>(harness).is_some());
		match (running, asking) {
			(true, true) => return SessionState::Asking,
			(true, false) => return SessionState::Running,
			_ => {}
		}
		match Self::last_harness_post(world, session) {
			Some(AgentPost::Error(error)) if error.text().contains(LEFT) => {
				SessionState::Died
			}
			Some(AgentPost::Error(_)) => SessionState::Stopped,
			Some(_) if awaiting() => SessionState::Waiting,
			_ => SessionState::Stopped,
		}
	}
}

/// Whether the plan `plan` under `factory` has a review whose latest turn
/// is a summary or question with its draft open, so its reply is the
/// operator's.
fn awaits_reply(factory: &Path, plan: &str) -> bool {
	newest_turns(factory, plan)
		.is_some_and(|(turn, draft)| draft && !turn.ends_with("-reply.md"))
}

/// The plan's newest review turn's file name, and whether a draft follows
/// it.
fn newest_turns(factory: &Path, plan: &str) -> Option<(String, bool)> {
	let reviews = factory.join("plans/started").join(plan).join("reviews");
	let mut turns = std::fs::read_dir(&reviews)
		.ok()?
		.filter_map(|entry| entry.ok().map(|entry| entry.path()))
		.filter(|path| path.is_dir())
		.flat_map(|folder| {
			std::fs::read_dir(&folder)
				.into_iter()
				.flatten()
				.filter_map(|entry| entry.ok().map(|entry| entry.path()))
				.collect::<Vec<_>>()
		})
		.filter_map(|path| {
			let modified = path.metadata().ok()?.modified().ok()?;
			let name = path.file_name()?.to_string_lossy().to_string();
			let number = name.split('-').next()?.parse::<u32>().ok()?;
			(modified, number, name, path).xsome()
		})
		.collect::<Vec<_>>();
	turns.sort();
	let (_, _, name, path) = turns.pop()?;
	let draft = name.ends_with("-draft.md");
	let turn = match draft {
		true => turns
			.iter()
			.rev()
			.find(|(_, _, _, other)| other.parent() == path.parent())
			.map(|(_, _, name, _)| name.clone())?,
		false => name,
	};
	(turn, draft).xsome()
}

/// The newest submitted reply of `plan`, as its path under the factory,
/// none while its newest turn is not one.
fn newest_reply(factory: &Path, plan: &str) -> Option<String> {
	let reviews = format!("plans/started/{plan}/reviews");
	let (turn, draft) = newest_turns(factory, plan)?;
	if draft || !turn.ends_with("-reply.md") {
		return None;
	}
	std::fs::read_dir(factory.join(&reviews))
		.ok()?
		.filter_map(|entry| entry.ok().map(|entry| entry.path()))
		.find(|folder| folder.join(&turn).exists())
		.and_then(|folder| {
			folder
				.file_name()
				.map(|name| name.to_string_lossy().to_string())
		})
		.map(|folder| format!("{reviews}/{folder}/{turn}"))
}

/// Keep each session's [`SessionState`] and act on its changes: a reply
/// submitted since the session's turn ended is delivered as a prompt, and
/// a turn that ended on an error is prompted again after a backoff, ie a
/// usage limit's reset. A change of state is written beside the plan
/// ([`SESSION_FILE`]) and synced, so another machine reads it.
pub(crate) fn tend_sessions(world: &mut World) {
	let mut changed = Vec::new();
	let sessions = world
		.query::<(Entity, &RunnerSession, &SessionState, &ChildOf)>()
		.iter(world)
		.map(|(entity, session, state, parent)| {
			(entity, session.clone(), *state, parent.parent())
		})
		.collect::<Vec<_>>();
	for (entity, session, before, parent) in sessions {
		let Some(factory) = world
			.get::<RunnerSessions>(parent)
			.and_then(|sessions| sessions.factory().ok())
		else {
			continue;
		};
		let state = RunnerSession::read_state(world, entity, || {
			awaits_reply(&factory, &session.plan)
		});
		if state != before {
			world.entity_mut(entity).insert(state);
			// an end or death is synced, a state within a turn never
			if !matches!(state, SessionState::Running | SessionState::Asking) {
				changed.push((factory.clone(), session.clone(), state));
			}
		}
		if matches!(state, SessionState::Running | SessionState::Asking) {
			continue;
		}
		// a reply submitted and not yet delivered is the next prompt
		if let Some(reply) = newest_reply(&factory, &session.plan)
			&& !RunnerSession::delivered(world, entity, &reply)
		{
			let prompt = format!(
				"The reply `{reply}` is submitted: read it and continue."
			);
			if let Err(err) = RunnerSession::post(world, entity, &prompt) {
				warn!("the reply `{reply}` was not delivered: {err}");
			}
			continue;
		}
		RunnerSession::retry(world, entity, state);
	}
	for (factory, session, state) in changed {
		write_state(world, factory, session, state);
	}
}

/// Refresh the factory of each [`RunnerSessions`] holding a session that
/// waits on a reply, in a task, so a reply submitted on another machine
/// arrives by the sync ([`tend_sessions`] delivers it).
pub(crate) fn refresh_factories(world: &mut World) {
	let factories = world
		.query::<(&SessionState, &ChildOf)>()
		.iter(world)
		.filter(|(state, _)| **state == SessionState::Waiting)
		.map(|(_, parent)| parent.parent())
		.collect::<Vec<_>>()
		.into_iter()
		.filter_map(|parent| {
			world.get::<RunnerSessions>(parent)?.factory().ok()
		})
		.collect::<std::collections::BTreeSet<_>>();
	for factory in factories {
		let sync = factory.join(".agents/scripts/factory-sync.sh");
		if !sync.exists() {
			continue;
		}
		world.run_async(async move |_| -> Result {
			ChildProcess::new(sync.to_string_lossy().to_string())
				.with_args([
					"-C".to_string(),
					factory.to_string_lossy().to_string(),
				])
				.run_async()
				.await?;
			Ok(())
		});
	}
}

/// The file beside a plan's index holding its session's state, as the
/// service last wrote it, ie `State: waiting, r3 on rainbow-cat`.
pub const SESSION_FILE: &str = "session.md";

/// A session's turn that ended on an error, ie a usage limit or a harness
/// that exited, prompted again at [`at`](Self::at), the wait doubling from
/// a minute to an hour with each attempt.
#[derive(Debug, Clone, Component)]
pub struct SessionRetry {
	/// The prompts sent since the session last ended a turn cleanly.
	pub attempts: u32,
	/// When the next is sent, as the app's [`Time<Real>`] elapsed.
	pub at: Duration,
}

impl SessionRetry {
	/// The first wait.
	pub const FIRST: Duration = Duration::from_secs(60);
	/// The longest wait.
	pub const LONGEST: Duration = Duration::from_secs(60 * 60);
	/// The prompt a retry sends.
	pub const PROMPT: &str =
		"Your last turn ended on an error: continue where you left off.";

	/// The wait after `attempts` prompts.
	pub fn wait(attempts: u32) -> Duration {
		Self::FIRST
			.saturating_mul(2u32.saturating_pow(attempts))
			.min(Self::LONGEST)
	}
}

impl RunnerSession {
	/// Prompt the session again once its [`SessionRetry`] is due, while its
	/// last turn ended on an error, a harness that exited given a fresh link
	/// loading its session; a turn ended cleanly clears the retry.
	fn retry(world: &mut World, session: Entity, state: SessionState) {
		let now = world
			.get_resource::<Time<Real>>()
			.map(Time::elapsed)
			.unwrap_or_default();
		let errored = Self::last_harness_post(world, session)
			.is_some_and(|post| matches!(post, AgentPost::Error(_)));
		if !errored {
			world.entity_mut(session).remove::<SessionRetry>();
			return;
		}
		let Some(retry) = world.get::<SessionRetry>(session).cloned() else {
			world.entity_mut(session).insert(SessionRetry {
				attempts: 0,
				at: now + SessionRetry::wait(0),
			});
			return;
		};
		if now < retry.at {
			return;
		}
		if state == SessionState::Died
			&& let Some(harness) = Self::window(world, session)
				.and_then(|window| Self::harness(world, window))
		{
			world.entity_mut(harness).remove::<AcpHarnessLink>();
		}
		if let Err(err) = Self::post(world, session, SessionRetry::PROMPT) {
			warn!("the session {session} was not prompted again: {err}");
		}
		let attempts = retry.attempts + 1;
		world.entity_mut(session).insert(SessionRetry {
			attempts,
			at: now + SessionRetry::wait(attempts),
		});
	}

	/// The harness's last post that is not a log, ie its answer or error.
	fn last_harness_post(
		world: &World,
		session: Entity,
	) -> Option<AgentPost<'_>> {
		let window = Self::window(world, session)?;
		let records = world.get::<ThreadRecords>(window)?;
		records
			.posts()
			.iter()
			.rev()
			.find(|post| post.author() == &HARNESS && !post.is_log())
			.and_then(|post| post.as_agent_post())
	}

	/// Whether the operator has posted `reply` into the session already.
	fn delivered(world: &World, session: Entity, reply: &str) -> bool {
		Self::window(world, session)
			.and_then(|window| world.get::<ThreadRecords>(window))
			.is_some_and(|records| {
				records.posts().iter().any(|post| {
					post.author() == &OPERATOR
						&& post.text().is_some_and(|text| text.contains(reply))
				})
			})
	}
}

/// Write `state` beside the plan and sync it, in a task, so another
/// machine's listing reads it.
fn write_state(
	world: &mut World,
	factory: PathBuf,
	session: RunnerSession,
	state: SessionState,
) {
	let machine = ChildProcess::new("uname")
		.with_args(["-n"])
		.run_stdout()
		.map(|name| name.trim().to_string())
		.unwrap_or_default();
	let relative = format!("plans/started/{}/{SESSION_FILE}", session.plan);
	let text = format!(
		"State: {}, {} on {machine}\n",
		state.as_str(),
		session.runner
	);
	if let Err(err) = std::fs::write(factory.join(&relative), text) {
		warn!("the state of {} was not written: {err}", session.plan);
		return;
	}
	let sync = factory.join(".agents/scripts/factory-sync.sh");
	// a factory with no sync, ie a test's, keeps its state to itself
	if !sync.exists() {
		return;
	}
	world.run_async(async move |_| -> Result {
		ChildProcess::new(
			factory
				.join(".agents/scripts/factory-sync.sh")
				.to_string_lossy()
				.to_string(),
		)
		.with_args([
			"-C".to_string(),
			factory.to_string_lossy().to_string(),
			"-m".to_string(),
			format!(
				"{} session {} {}",
				session.runner,
				session.plan,
				state.as_str()
			),
			"--".to_string(),
			relative,
		])
		.run_async()
		.await?;
		Ok(())
	});
}

/// Start the plan `plan` in a runner of this machine's [`RunnerSessions`]:
/// claim the first free runner in its order through the factory's
/// `plan.sh`, provision the repositories its Next's phase names, and start
/// its session with the prompt to execute it.
///
/// ```sh
/// beet start factory-chat
/// beet start factory-chat --urgent    # r1 and r2 first
/// ```
#[action(route = "start/:plan")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn StartPlan(
	/// The plan to start, an approved plan's folder name.
	#[param]
	plan: SmolStr,
	/// Take the runners kept for urgent work first.
	#[param]
	urgent: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let world = cx.caller.world();
	let (sessions_entity, sessions) = world
		.with(|world: &mut World| {
			world
				.query::<(Entity, &RunnerSessions)>()
				.iter(world)
				.next()
				.map(|(entity, sessions)| (entity, sessions.clone()))
		})
		.await
		.ok_or_else(|| {
			bevyhow!("no `RunnerSessions` holds this machine's sessions")
		})?;
	let factory = sessions.factory()?;
	let scripts = factory.join(".agents/scripts");
	let pool = match urgent {
		true => sessions
			.urgent
			.iter()
			.chain(&sessions.order)
			.cloned()
			.collect::<Vec<_>>(),
		false => sessions.order.clone(),
	};
	// the claim is plan.sh's, so Next stays the one record of assignment
	let runner_path = ChildProcess::new(
		scripts.join("plan.sh").to_string_lossy().to_string(),
	)
	.with_cwd(AbsPath::new(&factory)?)
	.with_args(
		["start".to_string(), plan.to_string()]
			.into_iter()
			.chain(pool.iter().map(ToString::to_string)),
	)
	.run_async_stdout()
	.await?;
	let runner_path = PathBuf::from(runner_path.trim());
	let runner: SmolStr = runner_path
		.file_name()
		.map(|name| name.to_string_lossy().to_string())
		.ok_or_else(|| bevyhow!("`plan.sh start` named no runner"))?
		.into();
	let repos = phase_repos(
		&factory
			.join("plans/started")
			.join(plan.as_str())
			.join("index.md"),
	)?;
	ChildProcess::new(
		factory
			.join(".agents/skills/runner-provision/provision.sh")
			.to_string_lossy()
			.to_string(),
	)
	.with_args(
		std::iter::once(runner_path.to_string_lossy().to_string()).chain(repos),
	)
	.run_async()
	.await?;
	let held = sessions.held_file(&runner);
	if let Some(folder) = held.parent() {
		std::fs::create_dir_all(folder)?;
	}
	std::fs::write(&held, format!("{plan}\n"))?;
	let session = RunnerSession {
		runner: runner.clone(),
		plan: plan.clone(),
	};
	let entity = world
		.with(move |world: &mut World| {
			world
				.spawn((
					ChildOf(sessions_entity),
					sessions.session_bundle(session),
				))
				.id()
		})
		.await;
	// a fresh thread, entered before the prompt is posted
	RunnerSession::run(&world.entity(entity), Request::from_cli_str("--new"))
		.await?;
	let prompt = format!("/plan-execute {plan}");
	let mut posted = false;
	for _ in 0..100 {
		let prompt = prompt.clone();
		posted = world
			.with(move |world: &mut World| {
				RunnerSession::post(world, entity, &prompt).is_ok()
			})
			.await;
		if posted {
			break;
		}
		time_ext::sleep_millis(50).await;
	}
	if !posted {
		bevybail!("the session of {plan} in {runner} never opened its thread");
	}
	format!("started {plan} in {runner}").xok()
}

/// The repositories the phase a plan's Next names lists after its verb, ie
/// `beet` for `Phase: 3 (build, beet)`, the factory never among them.
fn phase_repos(index: &Path) -> Result<Vec<String>> {
	let text = std::fs::read_to_string(index)?;
	let line = text
		.lines()
		.find(|line| line.starts_with("Phase:"))
		.ok_or_else(|| {
			bevyhow!("{} names no phase in its Next", index.display())
		})?;
	let inside = line
		.split_once('(')
		.and_then(|(_, rest)| rest.split_once(')'))
		.map(|(inside, _)| inside)
		.unwrap_or_default();
	inside
		.split(',')
		.skip(1)
		.map(|repo| repo.trim().to_string())
		.filter(|repo| !repo.is_empty() && repo != "factory")
		.collect::<Vec<_>>()
		.xok()
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_core::exports::async_channel;

	/// A Next's phase names its repositories after its verb.
	#[beet_core::test]
	fn reads_the_phase_repos() {
		let folder = std::env::temp_dir().join("beet_factory_phase_repos");
		std::fs::create_dir_all(&folder).unwrap();
		let index = folder.join("index.md");
		std::fs::write(
			&index,
			"# A\n\n## Next\n\nPhase: 3 (build, beet, beet_linux), the work\n",
		)
		.unwrap();
		phase_repos(&index)
			.unwrap()
			.xpect_eq(vec!["beet".to_string(), "beet_linux".to_string()]);
		std::fs::write(&index, "# A\n\n## Next\n\nPhase: 2 (settle)\n")
			.unwrap();
		phase_repos(&index).unwrap().xpect_empty();
	}

	/// A retry waits a minute, doubling to an hour.
	#[beet_core::test]
	fn retry_waits_double() {
		SessionRetry::wait(0).xpect_eq(Duration::from_secs(60));
		SessionRetry::wait(1).xpect_eq(Duration::from_secs(120));
		SessionRetry::wait(20).xpect_eq(SessionRetry::LONGEST);
	}

	/// A factory whose plan `chat` is held by the runner `r3`, its review's
	/// summary written and its draft open.
	fn factory() -> (PathBuf, PathBuf) {
		let root = std::env::temp_dir()
			.join(format!("beet_factory_sessions_{}", std::process::id()));
		let factory = root.join("factory");
		let review = factory.join("plans/started/chat/reviews/1-words");
		std::fs::create_dir_all(&review).unwrap();
		std::fs::write(
			factory.join("plans/started/chat/index.md"),
			"# Chat\n\n## Next\n\nPhase: 1 (build, beet)\n",
		)
		.unwrap();
		std::fs::write(review.join("1-summary.md"), "the summary").unwrap();
		std::fs::write(review.join("2-draft.md"), "").unwrap();
		let runners = root.join("runners");
		std::fs::create_dir_all(runners.join("r3/cache/factory")).unwrap();
		std::fs::write(runners.join("r3/cache/factory/held"), "chat\n")
			.unwrap();
		(factory, runners)
	}

	/// A harness answering each prompt `done: <its last block>`, the
	/// operator's post following the thread's notes, over the lines it is
	/// given.
	fn fake_harness(world: &mut World) -> AcpHarness {
		fake_harness_failing(world, 0)
	}

	/// [`fake_harness`], answering its first `failures` prompts with an
	/// error, as a usage limit does.
	fn fake_harness_failing(world: &mut World, failures: usize) -> AcpHarness {
		let (to_harness, lines) = async_channel::unbounded::<String>();
		let (outgoing, from_harness) = async_channel::unbounded::<String>();
		world.run_async(async move |_| -> Result {
			let raw = outgoing.clone();
			let mut failures = failures;
			let connection = AcpConnection::new(outgoing);
			while let Ok(line) = lines.recv().await {
				let AcpMessage::Request { id, method, params } =
					AcpMessage::parse(&line)?
				else {
					continue;
				};
				let answer = match method.as_str() {
					"initialize" => value!({ "protocolVersion": 1 }),
					"session/new" => value!({ "sessionId": "held" }),
					"session/prompt" if failures > 0 => {
						failures -= 1;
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
					"session/prompt" => {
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
					_ => Value::Null,
				};
				connection.respond(id, Ok(answer))?;
			}
			Ok(())
		});
		AcpHarness::new("fake")
			.with_transport(move || (from_harness.clone(), to_harness.clone()))
	}

	/// Update `app` until `done` holds, failing as `what` after ten seconds.
	fn pump_until(
		app: &mut App,
		what: &str,
		done: impl Fn(&mut World) -> bool,
	) {
		for _ in 0..1000 {
			app.update();
			if done(app.world_mut()) {
				return;
			}
			std::thread::sleep(Duration::from_millis(10));
		}
		panic!("never {what}");
	}

	/// The session entity and its state.
	fn state(world: &mut World) -> Option<SessionState> {
		world.query::<&SessionState>().iter(world).next().copied()
	}

	/// Whether the session's thread holds a post saying `text`.
	fn holds(world: &mut World, text: &str) -> bool {
		let session = world
			.query_filtered::<Entity, With<RunnerSession>>()
			.iter(world)
			.next();
		session
			.and_then(|session| RunnerSession::window(world, session))
			.and_then(|window| world.get::<ThreadRecords>(window))
			.is_some_and(|records| {
				records.posts().iter().any(|post| post.text() == Some(text))
			})
	}

	/// A held runner's session is taken up as the service starts, its
	/// prompt answered and its state waiting on the open review, then a
	/// reply submitted is delivered as its next prompt.
	#[beet_core::test]
	fn takes_up_a_session_and_delivers_its_reply() {
		let (factory, runners) = factory();
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<(beet_thread::prelude::ThreadPlugin, FactoryPlugin)>(
			);
		let store = BlobStore::temp();
		let root = app
			.world_mut()
			.spawn((
				SweepDescendants::<StartRunning<Request>>::default(),
				store.clone(),
				JsonTableStore::over(store.clone()).unwrap(),
				children![RunnerSessions {
					order: vec!["r3".into()],
					root: runners.to_string_lossy().into(),
					factory: factory.to_string_lossy().into(),
					..default()
				}],
			))
			.id();
		app.world_mut()
			.entity_mut(root)
			.trigger(|entity| StartRunning::new(entity, Request::default()));
		pump_until(&mut app, "took up the session", |world| {
			world
				.query_filtered::<(), With<AcpHarness>>()
				.iter(world)
				.next()
				.is_some()
		});
		// the harness speaks to a fake rather than a process, before its
		// first turn, which waits on the operator
		let harness = app
			.world_mut()
			.query_filtered::<Entity, With<AcpHarness>>()
			.single(app.world())
			.unwrap();
		let fake = fake_harness(app.world_mut());
		app.world_mut().entity_mut(harness).insert(fake);
		pump_until(&mut app, "opened its thread", |world| {
			let session = world
				.query_filtered::<Entity, With<RunnerSession>>()
				.iter(world)
				.next()
				.unwrap();
			RunnerSession::window(world, session).is_some()
		});
		let session = app
			.world_mut()
			.query_filtered::<Entity, With<RunnerSession>>()
			.single(app.world())
			.unwrap();
		RunnerSession::post(app.world_mut(), session, "/plan-execute chat")
			.unwrap();
		pump_until(&mut app, "answered and waited", |world| {
			holds(world, "done: /plan-execute chat")
				&& state(world) == Some(SessionState::Waiting)
		});
		// taken up once, so answered once
		let session_entity = session;
		let window =
			RunnerSession::window(app.world(), session_entity).unwrap();
		app.world()
			.get::<ThreadRecords>(window)
			.unwrap()
			.posts()
			.iter()
			.filter(|post| post.text() == Some("done: /plan-execute chat"))
			.count()
			.xpect_eq(1);
		std::fs::read_to_string(factory.join("plans/started/chat/session.md"))
			.unwrap()
			.xpect_contains("State: waiting, r3 on");
		let review = factory.join("plans/started/chat/reviews/1-words");
		std::fs::rename(review.join("2-draft.md"), review.join("2-reply.md"))
			.unwrap();
		let prompt = "The reply `plans/started/chat/reviews/1-words/2-reply.md` is submitted: read it and continue.";
		pump_until(&mut app, "delivered the reply", |world| {
			holds(world, &format!("done: {prompt}"))
		});
	}

	/// A turn ended on an error is prompted again once its retry is due, and
	/// a clean answer clears the retry.
	#[beet_core::test]
	fn prompts_again_after_an_error() {
		let (factory, runners) = factory();
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<(beet_thread::prelude::ThreadPlugin, FactoryPlugin)>(
			);
		let store = BlobStore::temp();
		let root = app
			.world_mut()
			.spawn((
				SweepDescendants::<StartRunning<Request>>::default(),
				store.clone(),
				JsonTableStore::over(store.clone()).unwrap(),
				children![RunnerSessions {
					order: vec!["r3".into()],
					root: runners.to_string_lossy().into(),
					factory: factory.to_string_lossy().into(),
					..default()
				}],
			))
			.id();
		app.world_mut()
			.entity_mut(root)
			.trigger(|entity| StartRunning::new(entity, Request::default()));
		pump_until(&mut app, "took up the session", |world| {
			world
				.query_filtered::<(), With<AcpHarness>>()
				.iter(world)
				.next()
				.is_some()
		});
		let harness = app
			.world_mut()
			.query_filtered::<Entity, With<AcpHarness>>()
			.single(app.world())
			.unwrap();
		let fake = fake_harness_failing(app.world_mut(), 1);
		app.world_mut().entity_mut(harness).insert(fake);
		pump_until(&mut app, "opened its thread", |world| {
			let session = world
				.query_filtered::<Entity, With<RunnerSession>>()
				.iter(world)
				.next()
				.unwrap();
			RunnerSession::window(world, session).is_some()
		});
		let session = app
			.world_mut()
			.query_filtered::<Entity, With<RunnerSession>>()
			.single(app.world())
			.unwrap();
		RunnerSession::post(app.world_mut(), session, "/plan-execute chat")
			.unwrap();
		pump_until(&mut app, "set a retry", |world| {
			world.get::<SessionRetry>(session).is_some()
		});
		// due now, rather than in a minute
		app.world_mut().entity_mut(session).insert(SessionRetry {
			attempts: 0,
			at: Duration::ZERO,
		});
		let prompt = format!("done: {}", SessionRetry::PROMPT);
		pump_until(&mut app, "prompted again and cleared", |world| {
			holds(world, &prompt)
				&& world.get::<SessionRetry>(session).is_none()
		});
	}
}
