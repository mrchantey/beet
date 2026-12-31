//! Turns, the words defined in the [`table`](crate::table) module docs: a
//! person's turn ([`UserInput`]), a wait on the records, and an agent's turn
//! cut short ([`InterruptTurn`], [`InterruptOnPost`]).
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Cuts short the running turn of the actor whose behavior entity it
/// targets, beet's own interrupt and the same for every provider.
///
/// A streamer's turn honors it: the model's stream is dropped, the post in
/// progress closed as [`PostStatus::Interrupted`], the turn's tool calls in
/// flight cancelled, each call without an output given one saying it was
/// interrupted, and the turn passes. Aimed at an agent holding a call
/// ([`Respond::Provider`]), whose turn is the call, it cuts short what the
/// agent is saying and leaves the call open, and at a spoken agent taking no
/// turn it silences what it last said. Aimed at any other actor not taking
/// a turn, or whose turn ignores it, ie a person's [`UserInput`], it does
/// nothing.
#[derive(Debug, Clone, EntityEvent)]
pub struct InterruptTurn {
	/// The actor's behavior entity.
	pub entity: Entity,
}

impl InterruptTurn {
	/// Interrupt the turn of the behavior entity `entity`.
	pub fn new(entity: Entity) -> Self { Self { entity } }
}

/// An agent's manners: any post by another actor during its turn, that is not
/// a log, interrupts it ([`InterruptTurn`]), whatever shape the thread has.
///
/// On a `Sequence` it makes the thread semi duplex; under a `Parallel` it is
/// how an agent chooses to yield when another speaks.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub struct InterruptOnPost;

/// A person's turn: a wait on the records, passing once a person is owed an
/// answer.
///
/// It reads no composer: a post passes it from whichever window it was made
/// in, so one made while another actor works passes it the moment it comes
/// round. Whose words it waits for is where it is put:
///
/// - on a User actor, `<Actor kind="Person" {DocMeta{title:".."}} {UserInput}/>`,
///   that actor's: it passes once the last word
///   ([`ThreadRecords::last_word`]) is theirs and no longer in progress, ie
///   an utterance transcribed whole;
/// - on an entity that is no actor, `<Sequence {UserInput}/>`, any
///   person's, one the scene never named included ([`EntryPosts`]): it
///   passes once a person's words are ones no agent has read
///   ([`ThreadRecords::unread_word`]), even where an agent has spoken since.
///
/// It passes too where an agent is owed its turn ([`OwedTurn`]).
#[action]
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn UserInput(cx: ActionContext) -> Result<Outcome> {
	let (signal, posted) = OnceValue::oneshot();
	cx.caller
		.insert(PersonTurn {
			since: None,
			passed: Some(signal),
		})
		.await?;
	// waiting on a person is not work
	AsyncSpawner::idle(posted.wait()).await;
	Ok(Pass(()))
}

/// `<LastWord actor="coach"/>`: a condition passing when the last word
/// ([`ThreadRecords::last_word`]) is `actor`'s, failing otherwise, at once:
/// the fact a person's [`UserInput`] waits on, under any holder. It fails
/// too where `actor` is owed its turn ([`OwedTurn`]), its last word being no
/// answer.
///
/// A behavior starting again, its agent's turn guarded, waits for the
/// person where the agent had spoken last:
///
/// ```bsx
/// <Fallback>
///     <LastWord actor="coach"/>
///     ..the agent's turn..
/// </Fallback>
/// ```
///
/// ## Errors
///
/// Errors outside a window.
#[action(no_default)]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn LastWord(
	/// The actor whose last word passes, by id.
	#[field]
	actor: ActorId,
	cx: ActionContext,
) -> Result<Outcome> {
	cx.caller
		.with_state::<(ThreadRecordsQuery, Query<&OwedTurn>), _>(
			move |entity, (query, owed)| -> Result<Outcome> {
				let is_owed = owed
					.get(query.thread_entity(entity)?)
					.is_ok_and(|owed| **owed == actor);
				match !is_owed
					&& query
						.records(entity)?
						.last_word()
						.is_some_and(|post| post.author() == &actor)
				{
					true => Outcome::PASS,
					false => Outcome::FAIL,
				}
				.xok()
			},
		)
		.await?
}

/// A [`UserInput`] turn waiting, signalled and removed by [`pass_person_turns`]
/// once a person is owed an answer.
#[derive(Component)]
pub(crate) struct PersonTurn {
	/// The revision of the records last read, so an unchanged window is
	/// skipped.
	since: Option<Revision>,
	/// Fired once, as it passes.
	passed: Option<OnceValue<()>>,
}

impl PersonTurn {
	/// Whether the turn has read `records` as they stand and still waits, so
	/// nobody's words are about to pass it.
	#[cfg(feature = "acp")]
	pub(crate) fn has_read(&self, records: &ThreadRecords) -> bool {
		self.passed.is_some() && self.since == Some(records.revision())
	}
}

/// An interruptible turn in progress on an agent's behavior entity, its
/// interrupt fired by the first [`InterruptTurn`].
#[derive(Component)]
pub struct AgentTurn {
	/// The newest post when the turn began: a post after it was made during
	/// the turn.
	since: Option<PostId>,
	/// Fired once, on the first [`InterruptTurn`].
	interrupt: Option<OnceValue<()>>,
}

impl AgentTurn {
	/// The newest post when the turn began.
	pub(crate) fn since(&self) -> Option<PostId> { self.since }
}

/// Holds an agent's turn open for the action taking it.
///
/// Closed by [`close`](Self::close) when the action ends on its own. Dropped
/// unclosed, ie its call cancelled by a `Race` or a failing `Parallel`, it
/// closes the turn as interrupted in a task of its own, the drop guard pattern
/// of `beet_action`'s README.
pub(crate) struct TurnGuard {
	caller: AsyncEntity,
	spawner: AsyncSpawner,
	closed: bool,
}

impl TurnGuard {
	/// Begin the turn of the behavior entity `caller`, answering its guard
	/// and the future resolving once it is interrupted.
	///
	/// The guard is held before the turn lands, so a call dropped while it
	/// lands still closes it: the guard's close is queued after the insert,
	/// and no [`AgentTurn`] is ever left without one. A turn owed is paid by
	/// it ([`OwedTurn`]).
	pub(crate) async fn begin(
		caller: AsyncEntity,
	) -> Result<(Self, impl Future<Output = ()>)> {
		let (interrupt, interrupted) = OnceValue::oneshot();
		let spawner = caller
			.world()
			.with(|world: &mut World| world.resource::<AsyncSpawner>().clone())
			.await;
		let guard = Self {
			caller: caller.clone(),
			spawner,
			closed: false,
		};
		caller
			.with_world(move |world, entity| -> Result {
				let (window, since) = world
					.with_state::<ThreadRecordsQuery, _>(
						|query| -> Result<(Entity, Option<PostId>)> {
							(
								query.thread_entity(entity)?,
								query
									.records(entity)?
									.last_post()
									.map(LoadedPost::id),
							)
								.xok()
						},
					)?;
				world.entity_mut(window).remove::<OwedTurn>();
				world.entity_mut(entity).insert(AgentTurn {
					since,
					interrupt: Some(interrupt),
				});
				Ok(())
			})
			.await??;
		(guard, interrupted.wait()).xok()
	}

	/// Whether any turn is still open at or under `entity`, ie one a dropped
	/// call's guard has yet to close.
	pub(crate) fn any_open(world: &mut World, entity: Entity) -> bool {
		world.with_state::<(Query<&Children>, Query<(), With<AgentTurn>>), _>(
			|(children, turns)| {
				children
					.iter_descendants_inclusive(entity)
					.any(|entity| turns.contains(entity))
			},
		)
	}

	/// End the turn, closing what it left open when `interrupted`.
	pub(crate) async fn close(mut self, interrupted: bool) -> Result {
		self.closed = true;
		self.caller
			.with_world(move |world, entity| {
				Self::close_turn(world, entity, interrupted)
			})
			.await?
	}

	/// Remove the [`AgentTurn`] of `entity`, its last word no longer
	/// mid-turn, and, when `interrupted`, close each of its actor's posts in
	/// progress as interrupted and answer each call of the turn left without
	/// an output.
	fn close_turn(
		world: &mut World,
		entity: Entity,
		interrupted: bool,
	) -> Result {
		let Some(turn) = world.entity_mut(entity).take::<AgentTurn>() else {
			return Ok(());
		};
		world.with_state::<ThreadRecordsQuery, _>(|mut query| -> Result {
			let actor = query.actor_id(entity)?;
			let thread = query.thread_id(entity)?;
			// read first, so a turn leaving nothing to close changes nothing
			let is_mid_turn = query.records(entity)?.is_mid_turn(&actor);
			if !interrupted && !is_mid_turn {
				return Ok(());
			}
			let mut records = query.records_mut(entity)?;
			if is_mid_turn {
				records.end_turn();
			}
			if interrupted {
				records.close_interrupted(&actor, thread, turn.since);
			}
			Ok(())
		})
	}
}

impl Drop for TurnGuard {
	fn drop(&mut self) {
		if self.closed {
			return;
		}
		let caller = self.caller.clone();
		self.spawner
			.spawn(async move {
				// a despawned entity has no turn left to close
				let _ = caller
					.with_world(|world, entity| {
						if let Err(err) = Self::close_turn(world, entity, true)
						{
							world.handle_command_error::<TurnGuard>(err);
						}
					})
					.await;
			})
			.detach();
	}
}

impl ThreadRecords {
	/// Close the turn of `actor` cut short: each of its posts in progress
	/// closed as [`PostStatus::Interrupted`], and each of its function calls
	/// after `since` without an output given one saying it was interrupted,
	/// itself interrupted, so a provider still reads every call answered.
	///
	/// A turn cut short before anyone said a word since `since` is recorded
	/// as an empty interrupted text of `actor`'s, its word, so the actor it
	/// answered waits for a new post ([`UserInput`]) rather than being
	/// answered again.
	pub(crate) fn close_interrupted(
		&mut self,
		actor: &ActorId,
		thread: ThreadId,
		since: Option<PostId>,
	) {
		if !self.posts_since(since).iter().any(|post| post.is_word()) {
			self.upsert_post(AgentPost::new_text(
				actor.clone(),
				thread,
				"",
				PostStatus::Interrupted,
			));
			return;
		}
		self.close_unfinished(actor, thread, since, |_| true);
	}

	/// Close each post of `actor` in progress as interrupted, and give each
	/// of its calls after `since` that is `unrun` and has no output one
	/// saying it was interrupted, the permission it waited on refused.
	pub(crate) fn close_unfinished(
		&mut self,
		actor: &ActorId,
		thread: ThreadId,
		since: Option<PostId>,
		unrun: impl Fn(&LoadedPost) -> bool,
	) {
		let in_progress = self
			.in_progress()
			.filter(|post| post.author() == actor)
			.cloned()
			.collect::<Vec<_>>();
		for mut post in in_progress {
			post.set_status(PostStatus::Interrupted);
			self.upsert_post(post);
		}
		// a call is answered by the output whose subject it is, which follows
		// it, so the turn's calls and their outputs are all after `since`
		let turn = self.posts_since(since);
		let answered = turn
			.iter()
			.filter(|post| post.is::<ToolOutput>())
			.filter_map(|post| post.subject())
			.collect::<HashSet<_>>();
		let unanswered = turn
			.iter()
			.filter(|post| {
				post.author() == actor
					&& unrun(post) && !answered.contains(&post.id())
			})
			.filter_map(|post| match AgentPost::new(post)? {
				AgentPost::FunctionCall(call) => (
					post.id(),
					call.call_id().to_string(),
					call.name().to_string(),
				)
					.xsome(),
				_ => None,
			})
			.collect::<Vec<_>>();
		for (call, call_id, name) in unanswered {
			self.refuse_unanswered(actor, thread, call);
			self.upsert_post(AgentPost::new_function_call_output(
				actor.clone(),
				thread,
				call,
				call_id,
				FunctionCallView::interrupted_output(&name),
				PostStatus::Interrupted,
			));
		}
	}

	/// The newest words of a person no agent has read, `None` where every
	/// person has been answered: a completed post, not deleted, by an actor
	/// of role User, after the newest post any agent's own words were written
	/// having read ([`ResponseMeta::read`]).
	///
	/// So a person speaking while an agent writes is unread, though the
	/// agent's post ends after theirs. A model call that failed read what it
	/// was given, so its person is told once and not asked for again.
	pub fn unread_word(&self) -> Option<&LoadedPost> {
		let is_of = |post: &LoadedPost, kind: ActorRole| {
			self.actor(post.author())
				.is_ok_and(|actor| actor.role() == kind)
		};
		let read = self
			.posts()
			.iter()
			.filter(|post| !post.is_log() && is_of(post, ActorRole::Agent))
			.filter_map(|post| match self.meta(post.id()) {
				Some(meta) => meta.read,
				// words no model call wrote, ie a seed or a turn cut short,
				// were written having read what is before them, a tool's
				// output and what was said elsewhere never
				None => (!post.is::<ToolOutput>() && post.origin().is_none())
					.then(|| post.id()),
			})
			.max();
		self.posts_since(read)
			.iter()
			.rev()
			.find(|post| {
				post.is_word()
					&& post.status() == PostStatus::Completed
					&& is_of(post, ActorRole::User)
			})
			.map(|post| &**post)
	}

	/// Whether an actor other than `actor` made a post that is not a log
	/// after `since`.
	fn posted_by_other_since(
		&self,
		actor: &ActorId,
		since: Option<PostId>,
	) -> bool {
		self.posts()
			.iter()
			.rev()
			.take_while(|post| since.is_none_or(|since| post.id() > since))
			.any(|post| post.author() != actor && !post.is_log())
	}
}

/// Fire the interrupt of the turn [`InterruptTurn`] targets, if it is taking
/// one.
pub(crate) fn interrupt_turn(
	ev: On<InterruptTurn>,
	mut turns: Query<&mut AgentTurn>,
) {
	if let Ok(mut turn) = turns.get_mut(ev.entity)
		&& let Some(interrupt) = turn.interrupt.take()
	{
		interrupt.signal(());
	}
}

/// Interrupt each [`InterruptOnPost`] agent taking a turn once another actor
/// posted during it, a post window sync received included.
pub(crate) fn interrupt_on_post(
	turns: Populated<(Entity, &ActorRef, &AgentTurn), With<InterruptOnPost>>,
	query: ThreadRecordsQuery,
	mut commands: Commands,
) {
	for (entity, actor, turn) in turns.iter() {
		if turn.interrupt.is_some()
			&& query.records(entity).is_ok_and(|records| {
				records.posted_by_other_since(actor, turn.since)
			}) {
			commands.trigger(InterruptTurn::new(entity));
		}
	}
}

/// Pass each [`UserInput`] turn whose person is owed an answer, or whose
/// thread owes an agent its turn.
pub(crate) fn pass_person_turns(
	mut turns: Populated<(Entity, Option<&ActorRef>, &mut PersonTurn)>,
	query: ThreadRecordsQuery,
	owed: Query<(), With<OwedTurn>>,
	mut commands: Commands,
) {
	for (entity, actor, mut turn) in turns.iter_mut() {
		let (Ok(window), Ok(records)) =
			(query.thread_entity(entity), query.records(entity))
		else {
			continue;
		};
		let is_owed = owed.contains(window);
		if !is_owed && turn.since == Some(records.revision()) {
			continue;
		}
		turn.since = Some(records.revision());
		let passed = is_owed
			|| match actor {
				Some(actor) => records.last_word().is_some_and(|post| {
					post.author() == &actor.0 && !post.in_progress()
				}),
				None => records.unread_word().is_some(),
			};
		if passed && let Some(signal) = turn.passed.take() {
			signal.signal(());
			commands.entity(entity).try_remove::<PersonTurn>();
		}
	}
}

#[cfg(all(test, feature = "agent"))]
mod test {
	use crate::prelude::*;
	use crate::types::hold_thread::held_test::pump_until;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;

	/// A person, posting `seed` first if given, taking turns when `typing`.
	fn person(seed: Option<&str>, typing: bool) -> impl Bundle {
		let seed = seed.map(String::from);
		(
			Actor::PERSON,
			DocMeta::titled("Person"),
			ActorRef(actor_id!("actor-1")),
			OnSpawn::new(move |entity| {
				if typing {
					entity.insert(UserInput);
				}
				if let Some(seed) = seed {
					entity.with_child(PostText::new(seed));
				}
			}),
		)
	}

	/// An agent `id` playing `script`, held by `gate`.
	fn agent(
		id: &'static str,
		gate: &MockGate,
		script: impl IntoIterator<Item = MockTurn>,
	) -> impl Bundle {
		(
			Actor::AGENT,
			ActorRef(ActorId::parse(id).unwrap()),
			MockPostStreamer::with_script(script).with_gate(gate.clone()),
		)
	}

	/// A tool route `wait` answering once `gate` is released, setting
	/// `landed` as it does.
	fn wait_tool(gate: &MockGate, landed: Store<bool>) -> impl Bundle {
		let gate = gate.clone();
		(Router, children![route::new(
			"wait",
			Action::<Request, Response>::new_async(
				move |_: ActionContext<Request>| {
					let gate = gate.clone();
					async move {
						gate.wait().await;
						landed.set(true);
						Response::ok().xok::<BevyError>()
					}
				}
			),
		)])
	}

	fn call_wait() -> MockTurn { MockTurn::call("wait", value!({})).unwrap() }

	/// An `App` over `root`, its threads reduced and its behavior called,
	/// answering the root and whether the call has resolved.
	fn run(root: impl Bundle) -> (App, Entity, Store<bool>) {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let root = app.world_mut().spawn(root).id();
		ThreadRecords::reduce_now(app.world_mut());
		let done = call(&mut app, root);
		(app, root, done)
	}

	/// Call `entity`'s behavior in a task, answering whether it resolved.
	fn call(app: &mut App, entity: Entity) -> Store<bool> {
		let done = Store::default();
		app.world_mut()
			.run_async(async move |world: AsyncWorld| -> Result {
				world.entity(entity).call::<(), Outcome>(()).await?;
				done.set(true);
				Ok(())
			});
		done
	}

	fn pump(app: &mut App) {
		for _ in 0..30 {
			app.update();
		}
	}

	/// The records of the one thread in `world`.
	fn records(world: &World) -> &ThreadRecords {
		world
			.iter_entities()
			.find_map(|entity| entity.get::<ThreadRecords>())
			.unwrap()
	}

	/// The thread's posts that are not logs, as `text` or `text (status)`
	/// when not completed, a call as `call` and its output as `output`.
	fn said(world: &World) -> Vec<String> {
		records(world)
			.content_posts()
			.map(|view| describe(view.post))
			.collect()
	}

	fn describe(post: &LoadedPost) -> String {
		let text = match AgentPost::new(post) {
			Some(AgentPost::FunctionCall(_)) => "call".to_string(),
			Some(AgentPost::FunctionCallOutput(_)) => "output".to_string(),
			_ => post.to_string(),
		};
		match post.status() {
			PostStatus::Completed => text,
			status => format!("{text} ({status:?})"),
		}
	}

	/// Whether the thread holds a post saying `text`, in any status.
	fn holds(world: &World, text: &str) -> bool {
		said(world).iter().any(|said| said.starts_with(text))
	}

	/// Push a completed post by the person into the window `thread`.
	fn post(app: &mut App, thread: Entity, text: &str) {
		let mut entity = app.world_mut().entity_mut(thread);
		let id = entity.get::<Thread>().unwrap().id();
		entity.get_mut::<ThreadRecords>().unwrap().upsert_post(
			AgentPost::new_text(
				actor_id!("actor-1"),
				id,
				text,
				PostStatus::Completed,
			),
		);
	}

	/// The window holding records.
	fn thread_entity(app: &mut App) -> Entity {
		app.world_mut()
			.query_filtered::<Entity, With<ThreadRecords>>()
			.single(app.world())
			.unwrap()
	}

	/// The behavior entity of the actor `id`.
	fn actor_entity(app: &mut App, id: &'static str) -> Entity {
		app.world_mut()
			.query::<(Entity, &ActorRef)>()
			.iter(app.world())
			.find(|(_, actor)| actor.0 == ActorId::parse(id).unwrap())
			.unwrap()
			.0
	}

	/// Turn based: a post made during a tool call stops nothing, and the next
	/// model call reads it after the call's output.
	#[beet_core::test]
	async fn a_post_mid_tool_call_is_read_after_its_output() {
		let gate = MockGate::default();
		let landed = Store::default();
		let (mut app, _, done) = run((
			RepeatWhileFunctionCallOutput,
			children![(Thread::default(), Sequence::new(), children![
				person(Some("go"), false),
				(agent("agent-2", &gate, [call_wait()]), children![
					wait_tool(&gate, landed)
				]),
			])],
		));
		pump_until(&mut app, "called the tool", |world| holds(world, "call"));
		let thread = thread_entity(&mut app);
		post(&mut app, thread, "by the way");
		gate.release();
		pump_until(&mut app, "finished", |_| done.get());
		landed.get().xpect_true();
		said(app.world()).xpect_eq(
			["go", "call", "by the way", "output", "you said: by the way"]
				.map(String::from)
				.to_vec(),
		);
		let records = records(app.world());
		records
			.model_posts(&records.shown(..), &actor_id!("agent-2"), None)
			.iter()
			.filter_map(ModelPost::post)
			.map(|view| describe(view.post))
			.collect::<Vec<_>>()
			.xpect_eq(
				["go", "call", "output", "by the way", "you said: by the way"]
					.map(String::from)
					.to_vec(),
			);
	}

	/// A chat looping a typing person's turn then `agent`'s, the person having
	/// said `go`.
	fn chat(agent: impl Bundle) -> impl Bundle {
		(Repeat::new(), children![(
			Thread::default(),
			Sequence::new(),
			children![person(Some("go"), true), agent]
		)])
	}

	/// A post made during the agent's last stream makes the person's turn
	/// pass at once, and the agent answers it.
	#[beet_core::test]
	async fn the_person_passes_at_once_after_posting_mid_stream() {
		let gate = MockGate::default();
		let (mut app, ..) =
			run(chat(agent("agent-2", &gate, [MockTurn::Hold(
				"thinking".into(),
			)])));
		pump_until(&mut app, "began thinking", |world| {
			holds(world, "thinking (InProgress)")
		});
		let thread = thread_entity(&mut app);
		post(&mut app, thread, "by the way");
		gate.release();
		pump_until(&mut app, "answered", |world| {
			holds(world, "you said: by the way")
		});
		pump(&mut app);
		said(app.world()).xpect_eq(
			["go", "thinking", "by the way", "you said: by the way"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// Semi duplex: a post cuts the turn of an agent carrying
	/// [`InterruptOnPost`], its post closed as interrupted, and is answered
	/// next.
	#[beet_core::test]
	async fn semi_duplex_cuts_the_turn_and_answers_next() {
		let gate = MockGate::default();
		let (mut app, ..) = run(chat((
			agent("agent-2", &gate, [
				MockTurn::Hold("thinking".into()),
				MockTurn::Text("answered".into()),
			]),
			InterruptOnPost,
		)));
		pump_until(&mut app, "began thinking", |world| {
			holds(world, "thinking (InProgress)")
		});
		let thread = thread_entity(&mut app);
		post(&mut app, thread, "by the way");
		pump_until(&mut app, "answered", |world| holds(world, "answered"));
		pump(&mut app);
		said(app.world()).xpect_eq(
			["go", "thinking (Interrupted)", "by the way", "answered"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A turn cut short before the agent said anything is recorded as its
	/// empty interrupted word, so the person's turn waits for their next post
	/// rather than the agent answering the last one again.
	#[beet_core::test]
	async fn a_turn_cut_before_a_word_keeps_the_person_waiting() {
		let gate = MockGate::default();
		let (mut app, ..) = run(chat(agent("agent-2", &gate, [
			MockTurn::Silent("late".into()),
			MockTurn::Text("answered".into()),
		])));
		pump_until(&mut app, "began its turn", |world| {
			world
				.query::<&MockPostStreamer>()
				.iter(world)
				.any(|mock| mock.turns_begun() == 1)
		});
		let agent = actor_entity(&mut app, "agent-2");
		app.world_mut().trigger(InterruptTurn::new(agent));
		for _ in 0..30 {
			app.update();
		}
		said(app.world())
			.xpect_eq(["go", " (Interrupted)"].map(String::from).to_vec());
		let records = records(app.world());
		records
			.model_posts(&records.shown(..), &actor_id!("agent-2"), None)
			.last()
			.unwrap()
			.xmap(|item| match item {
				ModelPost::Note(note) => note.clone(),
				_ => String::new(),
			})
			.xpect_eq(
				"<system>Agent was interrupted before saying anything.</system>",
			);
		let thread = thread_entity(&mut app);
		post(&mut app, thread, "next");
		pump_until(&mut app, "answered", |world| holds(world, "answered"));
	}

	/// An interrupted tool call's side effect never lands, its output says
	/// so, and the agent's tool loop ends with the turn.
	#[beet_core::test]
	async fn an_interrupted_tool_call_never_lands() {
		let gate = MockGate::default();
		let landed = Store::default();
		let (mut app, _, done) = run((
			RepeatWhileFunctionCallOutput,
			children![(Thread::default(), Sequence::new(), children![
				person(Some("go"), false),
				(agent("agent-2", &gate, [call_wait()]), children![
					wait_tool(&gate, landed)
				]),
			])],
		));
		pump_until(&mut app, "called the tool", |world| holds(world, "call"));
		let agent = actor_entity(&mut app, "agent-2");
		app.world_mut().trigger(InterruptTurn::new(agent));
		pump_until(&mut app, "finished", |_| done.get());
		gate.release();
		pump(&mut app);
		landed.get().xpect_false();
		said(app.world()).xpect_eq(
			["go", "call", "output (Interrupted)"]
				.map(String::from)
				.to_vec(),
		);
		records(app.world())
			.last_content_post()
			.unwrap()
			.to_string()
			.xpect_contains("Function call interrupted 'wait'");
	}

	/// A turn cut short as it asks to run a tool refuses the question it
	/// asked, so no window goes on offering it.
	#[beet_core::test]
	fn a_cut_turn_takes_back_its_question() {
		let thread = ThreadId::now();
		let mut records = ThreadRecords::new();
		records.insert_actor(ThreadActor::agent());
		let call = AgentPost::new_function_call(
			ActorId::AGENT,
			thread,
			"wait",
			"c1",
			"{}",
			PostStatus::Completed,
		);
		let question = Choice::permission("wait", Consent::ALL)
			.into_post(ActorId::AGENT, thread, Some(call.id()))
			.unwrap();
		records.upsert_post(call);
		records.upsert_post(question.clone());
		records.chosen(question.id()).xpect_none();
		records.close_interrupted(&ActorId::AGENT, thread, None);
		records
			.chosen(question.id())
			.as_deref()
			.xpect_eq(Some(Consent::RejectOnce.as_str()));
	}

	/// A chat whose agent, carrying [`InterruptOnPost`] in a tool loop, plays
	/// `script` over a tool held by `gate`.
	fn tool_chat(
		gate: &MockGate,
		landed: Store<bool>,
		script: impl IntoIterator<Item = MockTurn>,
	) -> impl Bundle {
		chat((RepeatWhileFunctionCallOutput, children![(
			agent("agent-2", gate, script),
			InterruptOnPost,
			children![wait_tool(gate, landed)]
		)]))
	}

	/// Semi duplex: a note cutting a tool call is the last word, though the
	/// output closing the call comes after it, so it is answered next.
	#[beet_core::test]
	async fn semi_duplex_cuts_a_tool_call_and_answers_next() {
		let gate = MockGate::default();
		let landed = Store::default();
		let (mut app, ..) = run(tool_chat(&gate, landed, [
			call_wait(),
			MockTurn::Text("answered".into()),
		]));
		pump_until(&mut app, "called the tool", |world| holds(world, "call"));
		let thread = thread_entity(&mut app);
		post(&mut app, thread, "by the way");
		pump_until(&mut app, "answered", |world| holds(world, "answered"));
		gate.release();
		pump(&mut app);
		landed.get().xpect_false();
		said(app.world()).xpect_eq(
			[
				"go",
				"call",
				"by the way",
				"output (Interrupted)",
				"answered",
			]
			.map(String::from)
			.to_vec(),
		);
	}

	/// A stop with no note leaves the cut call the last word, so the agent's
	/// loop ends and the person's turn waits.
	#[beet_core::test]
	async fn a_stopped_tool_call_waits_for_the_person() {
		let gate = MockGate::default();
		let landed = Store::default();
		let (mut app, ..) = run(tool_chat(&gate, landed, [
			call_wait(),
			MockTurn::Text("answered".into()),
		]));
		pump_until(&mut app, "called the tool", |world| holds(world, "call"));
		let agent = actor_entity(&mut app, "agent-2");
		app.world_mut().trigger(InterruptTurn::new(agent));
		pump_until(&mut app, "cut the call", |world| {
			holds(world, "output (Interrupted)")
		});
		pump(&mut app);
		said(app.world()).xpect_eq(
			["go", "call", "output (Interrupted)"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// Full duplex: two agents under a `Parallel` both stream into the
	/// records, neither cutting the other.
	#[beet_core::test]
	async fn full_duplex_streams_without_loss() {
		let (first, second) = (MockGate::default(), MockGate::default());
		let (mut app, _, done) =
			run((Thread::default(), Parallel::new(), children![
				person(Some("go"), false),
				agent("agent-2", &first, [MockTurn::Hold("one".into())]),
				agent("agent-3", &second, [MockTurn::Hold("two".into())]),
			]));
		pump_until(&mut app, "streamed both", |world| {
			holds(world, "one (InProgress)") && holds(world, "two (InProgress)")
		});
		first.release();
		second.release();
		pump_until(&mut app, "finished", |_| done.get());
		let mut said = said(app.world());
		said.sort();
		said.xpect_eq(["go", "one", "two"].map(String::from).to_vec());
	}

	/// Full duplex: a post by one agent cuts the other only where the other
	/// carries [`InterruptOnPost`]. The yielding agent takes it on once both
	/// are mid turn, so whichever of the plain agent's posts lands first in
	/// its turn, the call or its output, it is cut after it began.
	#[beet_core::test]
	async fn full_duplex_cuts_only_who_yields() {
		let (first, second) = (MockGate::default(), MockGate::default());
		let landed = Store::default();
		let (mut app, _, done) =
			run((Thread::default(), Parallel::new(), children![
				person(Some("go"), false),
				(agent("agent-2", &first, [call_wait()]), children![
					wait_tool(&first, landed)
				]),
				agent("agent-3", &second, [MockTurn::Hold("two".into())]),
			]));
		pump_until(&mut app, "began both turns", |world| {
			holds(world, "call") && holds(world, "two (InProgress)")
		});
		let yielding = app
			.world_mut()
			.query::<(Entity, &ActorRef)>()
			.iter(app.world())
			.find(|(_, actor)| actor.0 == actor_id!("agent-3"))
			.unwrap()
			.0;
		app.world_mut().entity_mut(yielding).insert(InterruptOnPost);
		first.release();
		// the yielding agent's gate is never released: only its cut ends it
		pump_until(&mut app, "finished", |_| done.get());
		landed.get().xpect_true();
		let mut said = said(app.world());
		said.sort();
		said.xpect_eq(
			["call", "go", "output", "two (Interrupted)"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A thread under a `Race` ends with its first actor, the other's post
	/// closed as interrupted.
	#[beet_core::test]
	async fn a_race_ends_with_its_first_actor() {
		let (first, second) = (MockGate::default(), MockGate::default());
		let (mut app, _, done) =
			run((Thread::default(), Race::new(), children![
				person(Some("go"), false),
				agent("agent-2", &first, [MockTurn::Hold("one".into())]),
				agent("agent-3", &second, [MockTurn::Hold("two".into())]),
			]));
		pump_until(&mut app, "streamed both", |world| {
			holds(world, "one (InProgress)") && holds(world, "two (InProgress)")
		});
		first.release();
		pump_until(&mut app, "closed the loser", |world| {
			done.get() && holds(world, "two (Interrupted)")
		});
		second.release();
		pump(&mut app);
		let mut said = said(app.world());
		said.sort();
		said.xpect_eq(
			["go", "one", "two (Interrupted)"]
				.map(String::from)
				.to_vec(),
		);
	}

	/// A post from a window with no behavior reaches the canonical window by
	/// window sync and interrupts its agent carrying [`InterruptOnPost`].
	#[beet_core::test]
	async fn a_view_window_post_interrupts_the_canonical_agent() {
		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		let root = app
			.world_mut()
			.spawn(TableStore::new(InMemoryTableStore::new()))
			.id();
		let gate = MockGate::default();
		let mount = || MountThreadStore::new(fwd_path!("threads"));
		let canonical = app
			.world_mut()
			.spawn((ChildOf(root), Thread::default(), mount(), children![
				person(None, false),
				(
					agent("agent-2", &gate, [MockTurn::Hold(
						"thinking".into()
					)]),
					InterruptOnPost
				),
			]))
			.id();
		let view = app
			.world_mut()
			.spawn((ChildOf(root), Thread::default(), mount(), children![
				person(None, false)
			]))
			.id();
		for window in [canonical, view] {
			app.world_mut()
				.run_async_local_then(
					async move |world: AsyncWorld| -> Result {
						Thread::enter(
							world.clone(),
							window,
							ThreadEntry::parse(
								Request::get("chat").parts().clone(),
							)?,
						)
						.await
					},
				)
				.await
				.unwrap();
		}
		let agent = actor_entity(&mut app, "agent-2");
		let done = call(&mut app, agent);
		let texts = move |world: &World, window: Entity| {
			world
				.get::<ThreadRecords>(window)
				.unwrap()
				.content_posts()
				.map(|view| describe(view.post))
				.collect::<Vec<_>>()
		};
		pump_until(&mut app, "streamed into the view", |world| {
			texts(world, view) == vec!["thinking (InProgress)".to_string()]
		});
		post(&mut app, view, "by the way");
		pump_until(&mut app, "interrupted the agent", |_| done.get());
		pump(&mut app);
		let expected = ["thinking (Interrupted)", "by the way"]
			.map(String::from)
			.to_vec();
		texts(app.world(), canonical).xpect_eq(expected.clone());
		texts(app.world(), view).xpect_eq(expected);
	}

	/// A held agent guarded by `<LastWord/>`: starting again it answers when
	/// the person had the last word, and makes no model call when it had.
	mod last_word {
		use crate::prelude::*;
		use crate::types::hold_thread::held_test::*;
		use beet_core::prelude::*;

		const GUARDED: &str = r#"
<Thread {Sequence}>
	<Fallback>
		<LastWord actor="agent"/>
		<Actor kind="Agent" {MockPostStreamer}/>
	</Fallback>
	<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}><PostText text="hi"/></Actor>
</Thread>
"#;

		/// The agent's answers in `window`.
		fn answers(world: &World, window: Entity) -> Vec<String> {
			window_texts(world, window)
				.into_iter()
				.filter(|text| text.starts_with("you said"))
				.collect()
		}

		#[beet_core::test]
		async fn guards_the_agent_starting_again() {
			let (mut app, router, _) = url_space(
				&[("Guarded.bsx", GUARDED)],
				r#"<Route path="last/:topic" {(MountThreadStore{path:"last/{topic}"}, HoldThread{source:Document("Guarded.bsx"), until:Unattended("0s")})}/>"#,
			)
			.await;
			let route = route(&mut app, "last/{topic}");
			let visit_again = async |app: &mut App| {
				let window = visit(app, router, route, request("last", "rust"))
					.await
					.unwrap();
				pump_for(app, Duration::from_millis(50));
				window
			};
			let leave = |app: &mut App, window: Entity| {
				app.world_mut().entity_mut(window).despawn();
				pump_until(app, "torn down", |world| held(world).is_empty());
			};
			// the person had the last word, its seed, so the agent answers
			let window = visit_again(&mut app).await;
			pump_until(&mut app, "answered", |world| {
				answers(world, window).len() == 1
			});
			leave(&mut app, window);
			// the agent had it, so starting again calls no model
			let window = visit_again(&mut app).await;
			answers(app.world(), window)
				.xpect_eq(vec!["you said: hi".to_string()]);
			post(app.world_mut(), window, actor_id!("person"), "again");
			pump_until(&mut app, "finished", |world| outcome(world).is_some());
			leave(&mut app, window);
			// the person had it again, so the agent answers again
			let window = visit_again(&mut app).await;
			pump_until(&mut app, "answered again", |world| {
				answers(world, window).len() == 2
			});
		}
	}

	/// A loop of a person's turn on no actor then an agent playing `script`,
	/// `landed` set as its tool `wait` lands, a person having said `go`.
	fn open_chat(
		gate: &MockGate,
		script: impl IntoIterator<Item = MockTurn>,
	) -> impl Bundle {
		(Repeat::new(), children![(
			Thread::default(),
			Sequence::new(),
			children![
				person(Some("go"), false),
				UserInput,
				(agent("agent-2", gate, script), children![wait_tool(
					gate,
					Store::default()
				)])
			]
		)])
	}

	/// A person's turn on no actor passes on words no agent has read, though
	/// an agent spoke since, then waits once they are read.
	#[beet_core::test]
	async fn a_turn_of_no_actor_passes_on_unread_words() {
		let gate = MockGate::default();
		let (mut app, ..) = run(open_chat(&gate, [
			call_wait(),
			MockTurn::Text("read".into()),
			MockTurn::Text("read again".into()),
		]));
		pump_until(&mut app, "called the tool", |world| holds(world, "call"));
		let thread = thread_entity(&mut app);
		post(&mut app, thread, "by the way");
		gate.release();
		pump_until(&mut app, "read", |world| holds(world, "read"));
		pump(&mut app);
		said(app.world()).xpect_eq(
			["go", "call", "by the way", "output", "read"]
				.map(String::from)
				.to_vec(),
		);
		records(app.world()).unread_word().xpect_none();
	}

	/// A person's turn waits for words still in progress, ie speech being
	/// transcribed, so an agent never answers half of what was said.
	#[beet_core::test]
	async fn a_turn_waits_for_words_in_progress() {
		let gate = MockGate::default();
		let (mut app, ..) =
			run((Thread::default(), Sequence::new(), children![
				person(None, true),
				agent("agent-2", &gate, [MockTurn::Text("answered".into())])
			]));
		let window = thread_entity(&mut app);
		let id = app.world().get::<Thread>(window).unwrap().id();
		let mut spoken = AgentPost::new_text(
			actor_id!("actor-1"),
			id,
			"hel",
			PostStatus::InProgress,
		);
		let write = |app: &mut App, post: &LoadedPost| {
			app.world_mut()
				.get_mut::<ThreadRecords>(window)
				.unwrap()
				.upsert_post(post.clone());
		};
		write(&mut app, &spoken);
		pump(&mut app);
		said(app.world()).xpect_eq(vec!["hel (InProgress)".to_string()]);
		spoken.set_text("hello");
		spoken.set_status(PostStatus::Completed);
		write(&mut app, &spoken);
		pump_until(&mut app, "answered", |world| holds(world, "answered"));
		said(app.world())
			.xpect_eq(["hello", "answered"].map(String::from).to_vec());
	}

	/// A model call that failed is not made again until a person speaks.
	#[beet_core::test]
	async fn a_failed_call_waits_for_new_words() {
		let gate = MockGate::default();
		let (mut app, ..) = run(open_chat(&gate, [
			MockTurn::Fail("no key".into()),
			MockTurn::Text("mended".into()),
		]));
		pump_until(&mut app, "failed", |world| holds(world, "no key"));
		pump(&mut app);
		said(app.world()).len().xpect_eq(2);
		let thread = thread_entity(&mut app);
		post(&mut app, thread, "try now");
		pump_until(&mut app, "answered", |world| holds(world, "mended"));
	}

	/// A thread's turn is open while its agent's tool runs, seen from any
	/// window, and a person's turn is none.
	#[beet_core::test]
	async fn an_agents_turn_is_open_until_it_ends() {
		fn is_open(world: &mut World) -> bool {
			let id = world.query::<&Thread>().iter(world).next().unwrap().id();
			world
				.with_state::<ThreadWindows, _>(|windows| windows.turn_open(id))
		}
		let gate = MockGate::default();
		let (mut app, ..) = run(open_chat(&gate, [call_wait()]));
		pump_until(&mut app, "called the tool", |world| holds(world, "call"));
		is_open(app.world_mut()).xpect_true();
		gate.release();
		pump_until(&mut app, "answered", |world| holds(world, "output"));
		pump(&mut app);
		is_open(app.world_mut()).xpect_false();
	}
}
