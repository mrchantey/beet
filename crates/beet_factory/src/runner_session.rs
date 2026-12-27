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
use beet_router::prelude::OperatorOnly;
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
/// when its run starts again ([`CallOnStart`], a server above it spreading
/// that start by `SweepDescendants`), never a one-shot command of
/// the same entry, each continuing the newest thread its runner and
/// plan stored, and never one a plan started elsewhere, ie in an editor: a
/// plan moves to the service by being started from it.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(CallOnStart, LiveStates, Action<(), Outcome> = RunnerSessions::take_up())]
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
/// rather than a screen. Every machine's list shows it ([`LiveState`]).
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
	/// The turn ended on an error with no harness left running, ie it exited
	/// or never opened its session.
	Died,
}

impl SessionState {
	/// The state `word` names, ie `waiting`.
	pub fn parse(word: &str) -> Option<Self> {
		[
			Self::Running,
			Self::Asking,
			Self::Waiting,
			Self::Stopped,
			Self::Died,
		]
		.into_iter()
		.find(|state| state.as_str() == word)
	}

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

/// The log of a review's reply delivered to its session, authored by the
/// operator, the prompt to read it following.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct ReplyDelivered {
	/// The reply's path under the factory.
	reply: SmolStr,
}

impl LogKind for ReplyDelivered {
	const KIND: &'static str = "beet_factory/reply_delivered";
}

/// Why a session's run failed, ie its thread did not open.
#[derive(Debug, Clone, Component)]
pub(crate) struct SessionFailed {
	/// The run's error.
	error: String,
}

/// A session whose plan was set down, ending once its posts are stored.
#[derive(Component)]
pub(crate) struct SessionEnding;

/// The operator's actor in every session.
const OPERATOR: ActorId = actor_id!("operator");
/// The harness's actor in every session.
const HARNESS: ActorId = actor_id!("harness");

impl RunnerSessions {
	/// How often each session's state is read, and its reviews and the other
	/// machines' sessions with it. They are files, whose change wakes nobody.
	pub const TEND: Duration = Duration::from_millis(500);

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

	/// The factory of the runtime's one service.
	///
	/// ## Errors
	///
	/// Errors when `sessions` declares none.
	pub(crate) fn factory_of(sessions: &Query<&Self>) -> Result<PathBuf> {
		sessions
			.iter()
			.next()
			.ok_or_else(|| {
				bevyhow!("no `RunnerSessions` holds this machine's sessions")
			})?
			.factory()
	}

	/// This machine's name, `machine` beside the runners else its host's, as
	/// the factory's scripts read it.
	fn machine(&self) -> SmolStr {
		fs_ext::read_to_string(self.root().join("machine"))
			.map(|name| name.trim().into())
			.ok()
			.or_else(env_ext::host_name)
			.unwrap_or_default()
	}

	/// Whether the runner of `session` still names its plan, which
	/// `plan.sh` ends as the plan is set down.
	pub(crate) fn holds(&self, session: &RunnerSession) -> bool {
		fs_ext::read_to_string(self.held_file(&session.runner))
			.is_ok_and(|plan| plan.trim() == session.plan)
	}

	/// Where the runner `runner` names the plan its session holds.
	fn held_file(&self, runner: &str) -> PathBuf {
		self.root().join(runner).join("cache/factory/held")
	}

	/// System: asks for the frame that next tends the sessions, a server at
	/// rest updating only once a heartbeat.
	pub(crate) fn keep_pace(mut frames: MessageWriter<RequestFrameAt>) {
		frames.write(RequestFrameAt::after(Self::TEND));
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
							fs_ext::read_to_string(sessions.held_file(runner))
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
		harness.adapter = Some(self.harness.clone());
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
	/// task of the session's own, so the run outlives the caller. One that
	/// fails leaves its [`SessionFailed`].
	pub async fn run(session: &AsyncEntity, request: Request) -> Result {
		session
			.with_world(move |world, entity| {
				world.entity_mut(entity).run_async_local(
					async move |session| match session
						.call::<Request, Outcome>(request)
						.await
					{
						Ok(_) => Ok(()),
						Err(err) => {
							let error = err.to_string();
							error!("a runner's session failed: {error}");
							session.insert(SessionFailed { error }).await
						}
					},
				);
			})
			.await
	}

	/// End the session, its posts stored first, its harness going with it.
	fn end(world: &mut World, session: Entity) {
		let window = Self::window(world, session);
		world.entity_mut(session).insert(SessionEnding);
		world.run_async(async move |world: AsyncWorld| -> Result {
			let session = world.entity(session);
			if let Some(window) = window
				&& let Err(err) =
					ThreadStore::flush(&world.entity(window)).await
			{
				// tended again, so tried again
				session.take::<SessionEnding>().await?;
				return Err(err);
			}
			session.despawn().await.ok();
			Ok(())
		});
	}

	/// The session's thread window, the first [`Thread`] beneath it, once its
	/// actors have joined.
	pub fn window(world: &World, session: Entity) -> Option<Entity> {
		world.get::<Children>(session)?.iter().find(|child| {
			// its records are held before its actors join, and a prompt
			// posted between would be read before their joins
			world.get::<PresentActors>(*child).is_some()
		})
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

	/// Prompt the session with the submitted `reply`, a path under the
	/// factory, its [`ReplyDelivered`] posted before it.
	///
	/// ## Errors
	///
	/// Errors when the session holds no thread yet.
	fn deliver(world: &mut World, session: Entity, reply: &str) -> Result {
		let window = Self::window(world, session)
			.ok_or_else(|| bevyhow!("the session {session} holds no thread"))?;
		let thread = world
			.get::<Thread>(window)
			.ok_or_else(|| bevyhow!("the session {session} holds no thread"))?
			.id();
		let delivered = Post::new_log(OPERATOR, thread, &ReplyDelivered {
			reply: reply.into(),
		})?;
		world
			.get_mut::<ThreadRecords>(window)
			.ok_or_else(|| bevyhow!("the session {session} holds no thread"))?
			.upsert_post(delivered);
		Self::post(
			world,
			session,
			&format!("The reply `{reply}` is submitted: read it and continue."),
		)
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
			return match world.get::<SessionFailed>(session) {
				Some(_) => SessionState::Died,
				None => SessionState::Stopped,
			};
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
			Some(AgentPost::Error(_)) => {
				let is_there = Self::harness(world, window)
					.and_then(|harness| world.get::<AcpHarnessLink>(harness))
					.is_some_and(AcpHarnessLink::is_open);
				match is_there {
					true => SessionState::Stopped,
					false => SessionState::Died,
				}
			}
			Some(_) if awaiting() => SessionState::Waiting,
			_ => SessionState::Stopped,
		}
	}
}

/// Whether the plan `plan` under `factory` has a review whose latest turn
/// is a summary or question with its draft open, so its reply is the
/// operator's.
fn awaits_reply(factory: &Path, plan: &str) -> bool {
	newest_turn(factory, plan)
		.is_some_and(|turn| turn.kind.awaits_reply() && turn.draft)
}

/// A turn of a plan's review, as its files stand.
pub(crate) struct TurnFile {
	/// The turn's file.
	pub path: PathBuf,
	/// Its place in its review, from `1`.
	pub number: u32,
	/// Who wrote it, and why.
	pub kind: TurnKind,
	/// Whether a reply to it is being written, its draft beside it.
	pub draft: bool,
}

impl TurnFile {
	/// The review's folder.
	pub fn folder(&self) -> &Path { self.path.parent().unwrap_or(&self.path) }
}

/// The last turn of the plan's newest review, the one a turn was written in
/// last.
pub(crate) fn newest_turn(factory: &Path, plan: &str) -> Option<TurnFile> {
	let reviews = factory.join("plans/started").join(plan).join("reviews");
	std::fs::read_dir(reviews)
		.ok()?
		.filter_map(|entry| {
			let folder = entry.ok()?.path();
			let mut newest = None::<TurnFile>;
			let mut written = None;
			let mut drafts = Vec::new();
			for entry in std::fs::read_dir(&folder).ok()?.flatten() {
				let path = entry.path();
				let Some((number, word)) = path
					.file_name()
					.and_then(|name| name.to_str())
					.and_then(|name| name.strip_suffix(".md"))
					.and_then(|name| name.split_once('-'))
					.and_then(|(number, word)| {
						(number.parse::<u32>().ok()?, word.to_string()).xsome()
					})
				else {
					continue;
				};
				if word == "draft" {
					drafts.push(number);
					continue;
				}
				let Some(kind) = TurnKind::parse(&word) else {
					continue;
				};
				written = written.max(entry.metadata().ok()?.modified().ok());
				if newest.as_ref().is_none_or(|held| held.number < number) {
					newest = Some(TurnFile {
						path,
						number,
						kind,
						draft: false,
					});
				}
			}
			let mut newest = newest?;
			newest.draft = drafts.contains(&(newest.number + 1));
			(written, folder, newest).xsome()
		})
		// reviews written at one time, ie by a sync, are in folder order
		.max_by(|left, right| (left.0, &left.1).cmp(&(right.0, &right.1)))
		.map(|(_, _, turn)| turn)
}

/// The newest submitted reply of `plan`, as its path under the factory,
/// none while its newest turn is not one.
fn newest_reply(factory: &Path, plan: &str) -> Option<String> {
	newest_turn(factory, plan)
		.filter(|turn| turn.kind == TurnKind::Reply)
		.and_then(|turn| {
			turn.path
				.strip_prefix(factory)
				.ok()
				.map(|path| path.to_string_lossy().to_string())
		})
}

/// Keep each session's [`SessionState`] and act on its changes: a reply
/// submitted since the session's turn ended is delivered as a prompt, and
/// a turn that ended on an error is prompted again after a backoff, ie a
/// usage limit's reset. A change of state is written beside the plan
/// ([`SESSION_FILE`]) and synced, so another machine reads it. A session
/// whose plan was set down ends with its turn.
pub(crate) fn tend_sessions(world: &mut World) {
	let mut changed = Vec::new();
	let sessions = world
		.query_filtered::<(Entity, &RunnerSession, &SessionState, &ChildOf), Without<SessionEnding>>()
		.iter(world)
		.map(|(entity, session, state, parent)| {
			(entity, session.clone(), *state, parent.parent())
		})
		.collect::<Vec<_>>();
	for (entity, session, before, parent) in sessions {
		let Some(service) = world.get::<RunnerSessions>(parent).cloned() else {
			continue;
		};
		let Ok(factory) = service.factory() else {
			continue;
		};
		let state = RunnerSession::read_state(world, entity, || {
			awaits_reply(&factory, &session.plan)
		});
		let is_over =
			!matches!(state, SessionState::Running | SessionState::Asking);
		// before its state is kept, a plan set down having none to show
		if is_over && !service.holds(&session) {
			RunnerSession::end(world, entity);
			continue;
		}
		if state != before {
			world.entity_mut(entity).insert(state);
			// an end or death is synced, a state within a turn never
			if is_over {
				changed.push((
					factory.clone(),
					service.machine(),
					session.clone(),
					state,
				));
			}
		}
		if !is_over {
			continue;
		}
		// a reply submitted and not yet delivered is the next prompt
		if let Some(reply) = newest_reply(&factory, &session.plan)
			&& !RunnerSession::delivered(world, entity, &reply)
		{
			if let Err(err) = RunnerSession::deliver(world, entity, &reply) {
				warn!("the reply `{reply}` was not delivered: {err}");
			}
			continue;
		}
		RunnerSession::retry(world, entity);
	}
	for (factory, machine, session, state) in changed {
		write_state(world, factory, &machine, session, state);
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
	/// last turn ended on an error; a turn ended cleanly clears the retry.
	fn retry(world: &mut World, session: Entity) {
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

	/// Whether `reply` has been delivered to the session already.
	fn delivered(world: &World, session: Entity, reply: &str) -> bool {
		Self::window(world, session)
			.and_then(|window| world.get::<ThreadRecords>(window))
			.is_some_and(|records| {
				records.posts().iter().any(|post| {
					post.log::<ReplyDelivered>()
						.is_some_and(|delivered| delivered.reply == reply)
				})
			})
	}
}

/// Write `state` beside the plan and sync it, in a task, so another
/// machine's listing reads it.
fn write_state(
	world: &mut World,
	factory: PathBuf,
	machine: &str,
	session: RunnerSession,
	state: SessionState,
) {
	let relative = format!("plans/started/{}/{SESSION_FILE}", session.plan);
	let text = format!(
		"State: {}, {} on {machine}\n",
		state.as_str(),
		session.runner
	);
	// not `fs_ext::write`, which would create the folder of a plan since moved
	if let Err(err) = std::fs::write(factory.join(&relative), text) {
		warn!("the state of {} was not written: {err}", session.plan);
		return;
	}
	let message = format!(
		"{} session {} {}",
		session.runner,
		session.plan,
		state.as_str()
	);
	let path = factory.join(relative);
	sync_factory(world, factory, message, path);
}

/// Sync `path` of `factory` to every machine as `message`, in a task. A
/// factory with no sync, ie a test's, keeps its files to itself.
pub(crate) fn sync_factory(
	world: &mut World,
	factory: PathBuf,
	message: String,
	path: PathBuf,
) {
	let sync = factory.join(".agents/scripts/factory-sync.sh");
	if !sync.exists() {
		return;
	}
	world.run_async(async move |_| -> Result {
		ChildProcess::new(sync.to_string_lossy().to_string())
			.with_args([
				"-C".to_string(),
				factory.to_string_lossy().to_string(),
				"-m".to_string(),
				message,
				"--".to_string(),
				path.to_string_lossy().to_string(),
			])
			.run_async()
			.await?;
		Ok(())
	});
}

/// Start the plan `plan` in a runner of this machine's [`RunnerSessions`]:
/// claim the first free runner in its order through the factory's
/// `plan.sh`, provision the repositories its goal names, and start its
/// session with the prompt to execute it. Mounted as
/// `<Route path="start" {StartPlan}/>`:
///
/// ```sh
/// beet start factory-chat
/// beet start factory-chat --urgent    # r1 and r2 first
/// ```
///
/// It starts a program as the operator, so it takes nobody else's request
/// ([`OperatorOnly`]).
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
#[require(OperatorOnly)]
pub async fn StartPlan(
	/// The plan to start, an approved plan's folder name.
	#[param(path)]
	plan: SmolStr,
	/// Take the runners kept for urgent work first.
	#[param]
	urgent: bool,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let runner =
		RunnerSessions::start(cx.caller.world(), plan.clone(), urgent).await?;
	format!("started {plan} in {runner}").xok()
}

impl RunnerSessions {
	/// How long a started session has to open its thread.
	const OPEN: Duration = Duration::from_secs(60);

	/// Start `plan` in a free runner of the runtime's one service, answering
	/// which. One that cannot start is handed back, its runner free.
	///
	/// ## Errors
	///
	/// Errors where no runner is free, the plan names no phase, its
	/// repositories are not provisioned or its session opens no thread,
	/// saying where the plan was not handed back.
	pub(crate) async fn start(
		world: &AsyncWorld,
		plan: SmolStr,
		urgent: bool,
	) -> Result<SmolStr> {
		let (service, sessions) = world
			.with(|world: &mut World| {
				world
					.query::<(Entity, &Self)>()
					.iter(world)
					.next()
					.map(|(entity, sessions)| (entity, sessions.clone()))
			})
			.await
			.ok_or_else(|| {
				bevyhow!("no `RunnerSessions` holds this machine's sessions")
			})?;
		let pool = sessions
			.urgent
			.iter()
			.filter(|_| urgent)
			.chain(&sessions.order)
			.map(ToString::to_string);
		// the claim is plan.sh's, so the goal stays the one record of assignment
		let runner = sessions
			.plan_script(
				["start".to_string(), plan.to_string()]
					.into_iter()
					.chain(pool),
			)
			.await?;
		let runner: SmolStr = Path::new(runner.trim())
			.file_name()
			.map(|name| name.to_string_lossy().to_string())
			.ok_or_else(|| bevyhow!("`plan.sh start` named no runner"))?
			.into();
		let session = RunnerSession {
			runner: runner.clone(),
			plan: plan.clone(),
		};
		let Err(err) = sessions.open(world, service, session).await else {
			return runner.xok();
		};
		// nothing drives the runner, so the plan is another's to start
		fs_ext::remove(sessions.held_file(&runner)).ok();
		match sessions
			.plan_script(["handoff".to_string(), plan.to_string()])
			.await
		{
			Ok(_) => Err(err),
			Err(kept) => {
				bevybail!("{err}\n{plan} is still assigned {runner}: {kept}")
			}
		}
	}

	/// Run the factory's `plan.sh` with `args`, answering what it prints.
	async fn plan_script(
		&self,
		args: impl IntoIterator<Item = String>,
	) -> Result<String> {
		let factory = self.factory()?;
		ChildProcess::new(
			factory
				.join(".agents/scripts/plan.sh")
				.to_string_lossy()
				.to_string(),
		)
		.with_cwd(AbsPath::new(&factory)?)
		.with_args(args)
		.run_async_stdout()
		.await
	}

	/// Provision the runner of `session`, whose plan it is assigned, and open
	/// its thread with the prompt to execute the plan, a child of `service`.
	///
	/// ## Errors
	///
	/// As [`Self::start`], no session left behind.
	async fn open(
		&self,
		world: &AsyncWorld,
		service: Entity,
		session: RunnerSession,
	) -> Result {
		let factory = self.factory()?;
		let plan = session.plan.clone();
		let index = fs_ext::read_to_string(
			factory
				.join("plans/started")
				.join(plan.as_str())
				.join("index.md"),
		)?;
		let goal = world
			.with(move |world: &mut World| {
				GoalReader::from_world(world).read(&index)
			})
			.await?;
		if goal.phase.is_none() {
			bevybail!("the goal {plan} names no phase to start");
		}
		let runner_path = self.root().join(session.runner.as_str());
		ChildProcess::new(
			factory
				.join(".agents/skills/runner-provision/provision.sh")
				.to_string_lossy()
				.to_string(),
		)
		.with_args(
			std::iter::once(runner_path.to_string_lossy().to_string())
				.chain(goal.repositories.iter().map(ToString::to_string)),
		)
		.run_async()
		.await?;
		fs_ext::write(self.held_file(&session.runner), format!("{plan}\n"))?;
		let bundle = self.session_bundle(session);
		let entity = world
			.with(move |world: &mut World| {
				world.spawn((ChildOf(service), bundle)).id()
			})
			.await;
		let session = world.entity(entity);
		let opened =
			Self::prompt_first(&session, format!("/plan-execute {plan}")).await;
		if opened.is_err() {
			session.despawn().await.ok();
		}
		opened
	}

	/// Run `session` in a fresh thread and post `prompt` once it is open.
	async fn prompt_first(session: &AsyncEntity, prompt: String) -> Result {
		RunnerSession::run(session, Request::from_cli_str("--new")).await?;
		let started = Instant::now();
		while started.elapsed() < Self::OPEN {
			let prompt = prompt.clone();
			let posted = session
				.with_world(move |world, entity| -> Result<bool> {
					if let Some(failed) = world.get::<SessionFailed>(entity) {
						bevybail!(
							"the session did not start: {}",
							failed.error
						);
					}
					RunnerSession::post(world, entity, &prompt).is_ok().xok()
				})
				.await??;
			if posted {
				return Ok(());
			}
			time_ext::sleep_millis(50).await;
		}
		bevybail!("the session opened no thread in {:?}", Self::OPEN)
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::session_test::*;

	/// A retry waits a minute, doubling to an hour.
	#[beet_core::test]
	fn retry_waits_double() {
		SessionRetry::wait(0).xpect_eq(Duration::from_secs(60));
		SessionRetry::wait(1).xpect_eq(Duration::from_secs(120));
		SessionRetry::wait(20).xpect_eq(SessionRetry::LONGEST);
	}

	/// The session entity and its state.
	fn state(world: &mut World) -> Option<SessionState> {
		world.query::<&SessionState>().iter(world).next().copied()
	}

	/// Whether both of the session's actors have joined its thread, so a
	/// post made now follows the note of their joining.
	fn joined(world: &mut World) -> bool {
		world.query::<&ThreadRecords>().iter(world).any(|records| {
			records
				.posts()
				.iter()
				.filter(|post| post.kind() == &PostKind::SessionOpened)
				.count() >= 2
		})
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

	/// A server at rest updates as often as its sessions are tended, rather
	/// than once a heartbeat.
	#[beet_core::test]
	fn tends_a_server_at_rest() {
		const REST: Duration = Duration::from_secs(60);
		let started = Instant::now();
		let mut app = App::new();
		app.add_plugins(
			MinimalPlugins
				.build()
				.disable::<bevy::app::ScheduleRunnerPlugin>()
				.add(WakeRunnerPlugin {
					rest: REST,
					..WakeRunnerPlugin::new(Duration::from_millis(1))
				}),
		)
		.install_types::<(beet_thread::prelude::ThreadPlugin, FactoryPlugin)>()
		.add_systems(
			Update,
			|time: Res<Time<Real>>, mut exit: MessageWriter<AppExit>| {
				if time.elapsed() > RunnerSessions::TEND * 4 {
					exit.write(AppExit::Success);
				}
			},
		);
		let root = app
			.world_mut()
			.spawn((
				SweepDescendants::<StartRunning<Request>>::default(),
				children![RunnerSessions::default()],
			))
			.id();
		app.world_mut()
			.entity_mut(root)
			.trigger(|entity| StartRunning::new(entity, Request::default()));
		app.run().xpect_eq(AppExit::Success);
		started.elapsed().xpect_less_than(REST / 2);
	}

	/// A service over `store` holding the factory's session, its harness
	/// taking its first prompts by `script`, and the session once its thread
	/// is open.
	fn service(
		factory: &Path,
		runners: &Path,
		store: &BlobStore,
		script: impl IntoIterator<Item = FakeTurn>,
	) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<(beet_thread::prelude::ThreadPlugin, FactoryPlugin)>(
			);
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
		let fake = fake_harness_playing(app.world_mut(), script);
		app.world_mut().entity_mut(harness).insert(fake);
		pump_until(&mut app, "opened its thread", joined);
		let session = app
			.world_mut()
			.query_filtered::<Entity, With<RunnerSession>>()
			.single(app.world())
			.unwrap();
		(app, session)
	}

	/// A held runner's session is taken up as the service starts, its
	/// prompt answered and its state waiting on the open review, then a
	/// reply submitted is delivered as its next prompt.
	#[beet_core::test]
	fn takes_up_a_session_and_delivers_its_reply() {
		let (_temp, factory, runners) = factory();
		let (mut app, session) =
			service(&factory, &runners, &BlobStore::temp(), []);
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
		fs_ext::read_to_string(factory.join("plans/started/chat/session.md"))
			.unwrap()
			.xpect_contains("State: waiting, r3 on");
		let review = factory.join("plans/started/chat/reviews/1-words");
		// a prompt that only names the reply is not its delivery
		RunnerSession::post(
			app.world_mut(),
			session,
			"I will write `plans/started/chat/reviews/1-words/2-reply.md` soon",
		)
		.unwrap();
		fs_ext::rename(review.join("2-draft.md"), review.join("2-reply.md"))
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
		let (_temp, factory, runners) = factory();
		let (mut app, session) =
			service(&factory, &runners, &BlobStore::temp(), [FakeTurn::Fails]);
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

	/// A service stopped mid-turn, the harness's own words the last thing
	/// stored, takes the turn again as it starts, once, in the same session.
	#[beet_core::test]
	fn takes_a_stopped_turn_again() {
		let (_temp, factory, runners) = factory();
		let store = BlobStore::temp();
		let (mut app, session) =
			service(&factory, &runners, &store, [FakeTurn::Hangs]);
		RunnerSession::post(app.world_mut(), session, "/plan-execute chat")
			.unwrap();
		pump_until(&mut app, "said it was working", |world| {
			holds(world, "working")
		});
		// stored, as the window's flush is due soon after
		for _ in 0..100 {
			app.update();
			std::thread::sleep(Duration::from_millis(10));
		}
		state(app.world_mut()).xpect_eq(Some(SessionState::Running));
		drop(app);

		let carried_on = |world: &mut World| {
			world
				.query::<&ThreadRecords>()
				.iter(world)
				.flat_map(|records| records.posts())
				.filter(|post| {
					post.text().is_some_and(|text| {
						text.starts_with("done: ") && text.contains("Carry on")
					})
				})
				.count()
		};
		let (mut app, _) = service(&factory, &runners, &store, []);
		pump_until(&mut app, "carried on and waited", |world| {
			carried_on(world) == 1
				&& state(world) == Some(SessionState::Waiting)
		});
		for _ in 0..30 {
			app.update();
		}
		carried_on(app.world_mut()).xpect_eq(1);
		drop(app);

		// ended, so a service started again owes it nothing
		let (mut app, _) = service(&factory, &runners, &store, []);
		pump_until(&mut app, "opened its thread again", |world| {
			carried_on(world) == 1
		});
		for _ in 0..60 {
			app.update();
			std::thread::sleep(Duration::from_millis(10));
		}
		carried_on(app.world_mut()).xpect_eq(1);
	}

	/// A session whose plan is set down ends with its turn, its harness with
	/// it, and its runner's machine is named as the scripts name it.
	#[beet_core::test]
	fn ends_a_session_whose_plan_is_set_down() {
		let (_temp, factory, runners) = factory();
		fs_ext::write(runners.join("machine"), "garden\n").unwrap();
		let (mut app, session) =
			service(&factory, &runners, &BlobStore::temp(), []);
		RunnerSession::post(app.world_mut(), session, "/plan-execute chat")
			.unwrap();
		let state_file = factory.join("plans/started/chat").join(SESSION_FILE);
		pump_until(&mut app, "wrote its state", |_| {
			fs_ext::read_to_string(&state_file)
				.is_ok_and(|text| text.contains("r3 on garden"))
		});
		fs_ext::remove(runners.join("r3/cache/factory/held")).unwrap();
		pump_until(&mut app, "ended the session", |world| {
			world
				.query_filtered::<(), With<RunnerSession>>()
				.iter(world)
				.next()
				.is_none()
		});
	}

	/// A plan whose session opens no thread is handed back with the thread's
	/// own error, its runner holding nothing.
	#[beet_core::test]
	async fn hands_back_a_plan_that_does_not_start() {
		let (_temp, factory, runners) = factory();
		let held = runners.join("r3/cache/factory/held");
		fs_ext::remove(&held).unwrap();
		let script = |path: &str, text: &str| {
			use std::os::unix::fs::PermissionsExt;
			let path = factory.join(path);
			fs_ext::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
			std::fs::set_permissions(
				path,
				std::fs::Permissions::from_mode(0o755),
			)
			.unwrap();
		};
		script(
			".agents/scripts/plan.sh",
			"echo \"$@\" >>calls\n[ \"$1\" != start ] || echo /runners/r3",
		);
		script(".agents/skills/runner-provision/provision.sh", "");
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<(beet_thread::prelude::ThreadPlugin, FactoryPlugin)>(
			);
		// no store above it, so its thread has nowhere to open
		app.world_mut().spawn(RunnerSessions {
			order: vec!["r3".into()],
			root: runners.to_string_lossy().into(),
			factory: factory.to_string_lossy().into(),
			..default()
		});
		app.world_mut()
			.run_async_then(async |world: AsyncWorld| {
				RunnerSessions::start(&world, "chat".into(), false).await
			})
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the session did not start: ");
		fs_ext::read_to_string(factory.join("calls"))
			.unwrap()
			.xpect_eq("start chat r3\nhandoff chat\n");
		fs_ext::exists(&held).unwrap().xpect_false();
		app.world_mut()
			.query_filtered::<(), With<RunnerSession>>()
			.iter(app.world())
			.count()
			.xpect_eq(0);
	}
}
