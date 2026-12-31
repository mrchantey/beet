//! [`RealtimeCall`]: an agent's connection while voice is on, and the pump
//! moving its events both ways.
use crate::prelude::*;
use crate::realtime::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// An agent's realtime connection while voice is on in its thread, on the
/// agent's behavior entity: across turns under [`Respond::Asked`], for the
/// turn holding it under [`Respond::Provider`].
///
/// Its pump, the task it owns, opens the connection and moves events both
/// ways for as long as it is open: the transcripts in as posts, every post
/// it did not write out as an item ([`forward_posts`]), each tool call
/// answered concurrently through the agent's routes, and a delegate's
/// progress out as it lands ([`forward_progress`]). Removed, as voice turns
/// off, a held call's turn ends or the behavior despawns, it drops the pump
/// and the connection hangs up.
#[derive(Component)]
pub(crate) struct RealtimeCall {
	/// What the pump sends the connection, in order.
	outgoing: async_channel::Sender<CallCommand>,
	/// The records' revision forwarded through.
	seen: Revision,
	/// The newest post in the provider's conversation, primed or forwarded.
	through: Option<PostId>,
	/// Every post the pump wrote, already in the provider's conversation.
	own: HashSet<PostId>,
	/// The post each streaming transcript is, by the provider's item id.
	items: HashMap<SmolStr, PostId>,
	/// The id of each person's utterance, by its item, minted as its
	/// speech started: its post is begun with its transcript, which may
	/// land after a response to it has begun, yet sorts where it was said.
	began: HashMap<SmolStr, PostId>,
	/// Each response asked for and not yet begun, in order.
	asks: VecDeque<Ask>,
	/// Each response begun and not yet settled, by its id.
	responses: HashMap<SmolStr, Responding>,
	/// Each response beet cancelled, whose transcripts are dropped as they
	/// land, until it ends.
	cancelled: HashSet<SmolStr>,
	/// Each tool call running, by its call id.
	tools: HashMap<SmolStr, ToolCall>,
	/// Each delegate running, by the post of its call.
	delegates: HashMap<PostId, RunningDelegate>,
	/// The turn holding the call, under [`Respond::Provider`].
	holder: Option<OnceValue<ResponseEnd>>,
	/// The id the next ask takes.
	next_ask: u64,
	/// The ask whose response the microphone is muted for.
	turn_muted: Option<u64>,
	/// Whether the person muted the microphone.
	person_muted: bool,
	/// The mute last sent.
	muted: bool,
	/// Why the connection failed or closed, once it has.
	failed: Option<String>,
	/// Whether the connection has opened, and why it is opening.
	phase: CallPhase,
	/// Whether the person is speaking, by the provider's voice detection.
	hearing: bool,
	/// Whether the speaker is playing a response's audio, which over WebRTC
	/// outlasts the response itself.
	playing: bool,
	/// The levels the pump last read, for the meters.
	levels: Arc<CallLevels>,
	/// The streamer whose connection it is.
	streamer: RealtimeStreamer,
	/// The task running the connection, which dropping the call cancels.
	pump: AsyncTask,
}

/// Whether a call's connection has opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallPhase {
	/// Opening, as voice turned on or a held call began.
	Connecting,
	/// Opening again on its agent's compacted context.
	Reconnecting,
	/// Open.
	Open,
}

/// What a connection of an agent opens with: its config, and the agent's
/// context as it is primed ([`RealtimePriming`]).
struct Dial {
	config: RealtimeConfig,
	/// The context after the instructions, sent as the connection opens.
	items: Vec<RealtimeItem>,
	/// The newest post the priming accounts for.
	through: Option<PostId>,
	/// The records' revision primed through.
	seen: Revision,
	/// Whether the person has muted the microphone.
	person_muted: bool,
	/// The transport a scene declares above the agent, if any.
	transport: Option<RealtimeTransport>,
}

impl Dial {
	/// What a connection of the agent at `agent`, speaking as `streamer`,
	/// opens with now.
	///
	/// ## Errors
	///
	/// Errors when the agent is in no window, or its tools or session are
	/// refused.
	fn new(
		world: &mut World,
		agent: Entity,
		streamer: &RealtimeStreamer,
	) -> Result<Self> {
		let tools = world.with_state::<ThreadQuery, _>(|query| {
			query.tools(agent).map(|tools| {
				tools.into_iter().map(|(_, tool)| tool).collect::<Vec<_>>()
			})
		})?;
		let (priming, seen, person_muted, transport) = world.with_state::<(
			ThreadRecordsQuery,
			Query<&VoiceState>,
			AncestorQuery<&RealtimeTransport>,
			RichTextsQuery,
		), _>(
			|(query, states, transports, texts)| -> Result<_> {
				let actor = query.actor_id(agent)?;
				let window = query.thread_entity(agent)?;
				let records = query.records(agent)?;
				let rich = texts.rendered(agent, window, records, &actor);
				(
					RealtimePriming::new(records, &actor, &rich),
					// looked at again where a document is still to render
					match rich.first_unrendered() {
						Some(_) => default(),
						None => records.revision(),
					},
					states.get(window).is_ok_and(|state| state.muted()),
					transports.get(agent).ok().cloned(),
				)
					.xok()
			},
		)?;
		let key = StoredSecret::nearest(world, agent, RealtimeApi::AUTH_ENV);
		Self {
			config: streamer.config(priming.instructions, &tools, Some(key))?,
			items: priming.items,
			through: priming.through,
			seen,
			person_muted,
			transport,
		}
		.xok()
	}
}

/// The levels a call's pump last read from its connection, and whether a
/// newer reading is asked for, so a meter asking every frame queues one.
#[derive(Debug, Default)]
struct CallLevels {
	levels: Mutex<AudioLevels>,
	asked: AtomicBool,
}

/// What the pump sends a connection.
enum CallCommand {
	Send(RealtimeClientEvent),
	Mute(bool),
	/// Silence the speaker ([`RealtimeConnection::silence`]).
	Silence,
	/// Read the levels ([`RealtimeConnection::levels`]) for the meters.
	Levels,
}

/// One response an agent's turn asked for.
struct Ask {
	id: u64,
	/// Signalled as the response ends; `None` once the turn asking is gone.
	waiter: Option<OnceValue<ResponseEnd>>,
}

/// A delegate running for a tool call.
struct RunningDelegate {
	/// The path of the call's post, which the delegate's thread names as what
	/// spawned it.
	path: DocPath,
	/// The posts of its thread already forwarded.
	forwarded: HashSet<PostId>,
}

/// One response begun, settled once it has ended and each of its tool calls
/// is answered.
#[derive(Default)]
struct Responding {
	/// The ask it answers, `None` for a response the provider created.
	ask: Option<Ask>,
	/// The item whose audio it speaks.
	item: Option<SmolStr>,
	/// Its tool calls yet to answer.
	calls: usize,
	/// Whether a call of it asks for a response once answered, which every
	/// call but the silence tool's does.
	follow: bool,
	/// How it ended, `true` when cancelled, `None` while it runs.
	ended: Option<bool>,
}

/// A tool call running, its task cancelled when dropped.
struct ToolCall {
	/// The response that made it.
	response: SmolStr,
	task: AsyncTask,
}

/// How a response a turn asked for ended, or a held call.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ResponseEnd {
	/// It said what it had to say.
	Completed,
	/// A cancel ended it, the provider's or beet's.
	Cancelled,
	/// The connection closed first, ie voice turned off.
	Closed,
	/// The connection failed.
	Failed(String),
}

/// What an event asks of the world once the call has applied it.
enum Effect {
	/// Cut the agent's turn short: speech started over its response.
	Interrupt,
	/// Answer a tool call the model made in `response`.
	Dispatch {
		response: SmolStr,
		call: OwnedFunctionCall,
	},
}

impl RealtimeCall {
	/// Open a connection for every agent beneath `window` that speaks
	/// ([`RealtimeStreamer`]) under [`Respond::Asked`] and has none; an agent
	/// the provider responds for opens its own as its turn holds it.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`] does.
	pub(crate) fn open_all(world: &mut World, window: Entity) -> Result {
		for agent in Self::speakers(world, window) {
			let asked = world
				.get::<RealtimeStreamer>(agent)
				.is_some_and(|streamer| streamer.respond == Respond::Asked);
			if asked {
				Self::open(world, agent)?;
			}
		}
		Ok(())
	}

	/// Close the connection of every agent beneath `window`.
	pub(crate) fn close_all(world: &mut World, window: Entity) {
		for agent in Self::speakers(world, window) {
			world.entity_mut(agent).remove::<Self>();
		}
	}

	/// Mute or open the person's microphone on every connection beneath
	/// `window`.
	pub(crate) fn mute_all(world: &mut World, window: Entity, muted: bool) {
		for agent in Self::speakers(world, window) {
			if let Some(mut call) = world.get_mut::<Self>(agent) {
				call.person_muted = muted;
				call.sync_mute();
			}
		}
	}

	/// The behavior entities beneath `window` carrying a
	/// [`RealtimeStreamer`].
	fn speakers(world: &mut World, window: Entity) -> Vec<Entity> {
		world
			.with_state::<(Query<&Children>, Query<(), With<RealtimeStreamer>>), _>(
				|(children, speakers)| {
					children
						.iter_descendants(window)
						.filter(|entity| speakers.contains(*entity))
						.collect()
				},
			)
	}

	/// Open the agent at `agent`'s connection if it has none: primed from
	/// its context ([`RealtimePriming`]), declaring its tools and voice's
	/// own, through the transport declared at or above it, else the
	/// target's own ([`RealtimeConnection::connect`]).
	///
	/// ## Errors
	///
	/// Errors when the agent is in no window, or its tools or session are
	/// refused.
	pub(crate) fn open(world: &mut World, agent: Entity) -> Result {
		Self::open_after(world, agent, async {})
	}

	/// [`Self::open`], dialing only once `after` resolves, ie the connection
	/// it replaces has closed.
	fn open_after(
		world: &mut World,
		agent: Entity,
		after: impl 'static + Send + Future<Output = ()>,
	) -> Result {
		if world.entity(agent).contains::<Self>() {
			return Ok(());
		}
		let streamer = world
			.get::<RealtimeStreamer>(agent)
			.cloned()
			.ok_or_else(|| {
				bevyhow!("the agent {agent} has no `RealtimeStreamer`")
			})?;
		let Dial {
			config,
			items,
			through,
			seen,
			person_muted,
			transport,
		} = Dial::new(world, agent, &streamer)?;
		let (outgoing, commands) = async_channel::unbounded();
		let levels = Arc::<CallLevels>::default();
		let mut call = Self {
			outgoing,
			seen,
			through,
			own: default(),
			items: default(),
			began: default(),
			asks: default(),
			responses: default(),
			cancelled: default(),
			tools: default(),
			delegates: default(),
			holder: None,
			next_ask: 0,
			turn_muted: None,
			person_muted,
			muted: false,
			failed: None,
			phase: CallPhase::Connecting,
			hearing: false,
			playing: false,
			levels: levels.clone(),
			streamer,
			pump: world.entity_mut(agent).run_task_local(
				move |agent| async move {
					after.await;
					Self::pump(agent, transport, config, levels, commands).await
				},
			),
		};
		for item in items {
			call.send(RealtimeClientEvent::ItemCreate { item });
		}
		call.sync_mute();
		world.entity_mut(agent).insert(call);
		Ok(())
	}

	/// The connection of the agent at `agent` dropped: close what was in
	/// flight on it, as an interrupt does, and prime the next connection
	/// from the agent's context as an opening one is, asking again for each
	/// response a turn still waits on, answering what to open it with. The
	/// person is told by a [`VoiceReconnecting`] log authored by the agent.
	/// The call takes a new queue for the pump, so nothing queued for the
	/// dropped connection reaches the next.
	///
	/// ## Errors
	///
	/// Errors when the call is gone, the agent is in no window, or its tools
	/// or session are refused.
	fn redial(
		world: &mut World,
		agent: Entity,
	) -> Result<(RealtimeConfig, async_channel::Receiver<CallCommand>)> {
		let streamer = world
			.get::<Self>(agent)
			.ok_or_else(|| bevyhow!("the agent {agent} has no call"))?
			.streamer
			.clone();
		world.with_state::<(Query<&mut Self>, ThreadRecordsQuery), _>(
			|(mut calls, mut query)| -> Result {
				let mut call = calls.get_mut(agent)?;
				let actor = query.actor_id(agent)?;
				let thread = query.thread_id(agent)?;
				let mut records = query.records_mut(agent)?;
				// what each side was saying ends where the connection did
				for (_, id) in call.items.drain() {
					if let Some(mut post) = records.post(id).cloned() {
						post.set_status(PostStatus::Interrupted);
						records.upsert_post(post);
					}
				}
				records.close_interrupted(&actor, thread, None);
				records.upsert_post(LoadedPost::new_log(
					actor,
					thread,
					&VoiceReconnecting {},
				)?);
				Ok(())
			},
		)?;
		let Dial {
			config,
			items,
			through,
			seen,
			person_muted,
			..
		} = Dial::new(world, agent, &streamer)?;
		let mut call = world.get_mut::<Self>(agent).unwrap();
		let (outgoing, commands) = async_channel::unbounded();
		call.outgoing = outgoing;
		let asks = call
			.responses
			.drain()
			.filter_map(|(_, responding)| responding.ask)
			.filter(|ask| ask.waiter.is_some())
			.collect::<Vec<_>>();
		for ask in asks.into_iter().rev() {
			call.asks.push_front(ask);
		}
		call.asks.retain(|ask| ask.waiter.is_some());
		call.began.clear();
		call.cancelled.clear();
		call.tools.clear();
		call.delegates.clear();
		call.seen = seen;
		call.through = through;
		call.person_muted = person_muted;
		call.phase = CallPhase::Reconnecting;
		call.hearing = false;
		call.playing = false;
		for item in items {
			call.send(RealtimeClientEvent::ItemCreate { item });
		}
		for _ in 0..call.asks.len() {
			call.send(RealtimeClientEvent::ResponseCreate);
		}
		// a new connection's microphone opens unmuted
		call.muted = false;
		call.sync_mute();
		(config, commands).xok()
	}

	/// Close the agent at `agent`'s connection, its context compacted, and
	/// open another primed from the summary once the first has closed, so
	/// the two never overlap, telling the person why the pause by a
	/// [`VoiceReconnecting`] log authored by the agent. An agent with no
	/// connection has nothing to reconnect.
	///
	/// ## Errors
	///
	/// Errors when the agent is in no window, or the call fails to open.
	pub(crate) fn reconnect(world: &mut World, agent: Entity) -> Result {
		let Some(closing) = world.entity_mut(agent).take::<Self>() else {
			return Ok(());
		};
		let closed = closing.pump.ended();
		drop(closing);
		world.with_state::<ThreadRecordsQuery, _>(|mut query| -> Result {
			let post = LoadedPost::new_log(
				query.actor_id(agent)?,
				query.thread_id(agent)?,
				&VoiceReconnecting {},
			)?;
			query.push_post(agent, post)
		})?;
		Self::open_after(world, agent, closed)?;
		world.get_mut::<Self>(agent).unwrap().phase = CallPhase::Reconnecting;
		Ok(())
	}

	/// What the call is doing, for the person to see.
	pub(crate) fn activity(&self) -> VoiceActivity {
		if let Some(failed) = &self.failed {
			return VoiceActivity::Failed(failed.clone());
		}
		match self.phase {
			CallPhase::Connecting => return VoiceActivity::Connecting,
			CallPhase::Reconnecting => return VoiceActivity::Reconnecting,
			CallPhase::Open => {}
		}
		let mut running = self
			.responses
			.values()
			.filter(|responding| responding.ended.is_none());
		if self.playing || running.clone().any(|r| r.item.is_some()) {
			VoiceActivity::Speaking
		} else if !self.tools.is_empty() {
			VoiceActivity::Working
		} else if running.next().is_some()
			|| self.asks.iter().any(|ask| ask.waiter.is_some())
		{
			VoiceActivity::Thinking
		} else if self.hearing {
			VoiceActivity::Hearing
		} else if self.muted {
			VoiceActivity::Muted
		} else {
			VoiceActivity::Listening
		}
	}

	/// The levels the pump last read, asking it for newer ones.
	pub(crate) fn read_levels(&self) -> AudioLevels {
		if !self.levels.asked.swap(true, Ordering::Relaxed) {
			self.command(CallCommand::Levels);
		}
		*self.levels.levels.lock().unwrap()
	}

	/// Queue `event` for the connection, in order behind what was queued
	/// before.
	fn send(&self, event: RealtimeClientEvent) {
		self.command(CallCommand::Send(event));
	}

	/// Queue `command` for the pump.
	fn command(&self, command: CallCommand) {
		// a closed queue is a pump that has ended, which recorded why
		let _ = self.outgoing.try_send(command);
	}

	/// Send the microphone's mute if it changed: muted while the person
	/// mutes it or a turn holds it.
	fn sync_mute(&mut self) {
		let muted = self.person_muted || self.turn_muted.is_some();
		if muted != self.muted {
			self.muted = muted;
			self.command(CallCommand::Mute(muted));
		}
	}

	/// The call of the agent at `agent`, opened if it has none, refusing
	/// one whose connection failed.
	///
	/// ## Errors
	///
	/// Errors when the call fails to open, or its connection failed.
	fn opened(world: &mut World, agent: Entity) -> Result<Mut<'_, Self>> {
		Self::open(world, agent)?;
		let call = world.get_mut::<Self>(agent).unwrap();
		if let Some(failed) = &call.failed {
			bevybail!("{failed}");
		}
		call.xok()
	}

	/// Ask for one response for the agent at `agent`'s turn, the microphone
	/// muted for it when `mute`, answering the ask's id and the end of its
	/// response, tool calls and the responses following them included.
	///
	/// ## Errors
	///
	/// Errors when the call fails to open, or its connection failed.
	pub(crate) fn ask(
		world: &mut World,
		agent: Entity,
		mute: bool,
	) -> Result<(u64, OnceValueRx<ResponseEnd>)> {
		Self::opened(world, agent)?;
		// what landed since is read by the response asked for
		world.run_system_cached(forward_posts)?;
		let mut call = Self::opened(world, agent)?;
		let id = call.next_ask;
		call.next_ask += 1;
		let (waiter, end) = OnceValue::oneshot();
		call.asks.push_back(Ask {
			id,
			waiter: Some(waiter),
		});
		if mute {
			call.turn_muted = Some(id);
			call.sync_mute();
		}
		call.send(RealtimeClientEvent::ResponseCreate);
		(id, end).xok()
	}

	/// Hold the agent at `agent`'s call for its turn, the provider
	/// responding as it sees fit, answering how the call ended.
	///
	/// ## Errors
	///
	/// Errors when the call fails to open, or its connection failed.
	pub(crate) fn hold(
		world: &mut World,
		agent: Entity,
	) -> Result<OnceValueRx<ResponseEnd>> {
		let mut call = Self::opened(world, agent)?;
		let (holder, end) = OnceValue::oneshot();
		call.holder = Some(holder);
		end.xok()
	}

	/// Let go of the ask `id` of the agent at `agent`, its turn having
	/// ended, opening the microphone it muted. When `cancel`, its turn was
	/// cut short, so a response still to come or in progress is cancelled
	/// and its tool calls with it.
	pub(crate) fn release(
		world: &mut World,
		agent: Entity,
		id: u64,
		cancel: bool,
	) {
		let Some(mut call) = world.get_mut::<Self>(agent) else {
			return;
		};
		if cancel {
			call.cancel(id);
		}
		if call.turn_muted == Some(id) {
			call.turn_muted = None;
			call.sync_mute();
		}
	}

	/// Hang up the call the agent at `agent`'s turn held.
	pub(crate) fn hang_up(world: &mut World, agent: Entity) {
		world.entity_mut(agent).remove::<Self>();
	}

	/// Cancel the response of the ask `id`: in progress, at once; still to
	/// begin, as it does. Begun, the speaker is silenced, which truncates
	/// its item to what was sent, since what it said may still be playing
	/// once it has ended.
	fn cancel(&mut self, id: u64) {
		if let Some(ask) = self.asks.iter_mut().find(|ask| ask.id == id) {
			ask.waiter = None;
			return;
		}
		let Some((response, responding)) =
			self.responses.iter_mut().find(|(_, responding)| {
				responding.ask.as_ref().is_some_and(|ask| ask.id == id)
			})
		else {
			return;
		};
		let response = response.clone();
		if let Some(ask) = &mut responding.ask {
			ask.waiter = None;
		}
		responding.calls = 0;
		let item = responding.item.clone();
		let running = responding.ended.is_none();
		self.tools.retain(|_, call| call.response != response);
		if running {
			self.send(RealtimeClientEvent::ResponseCancel);
			self.command(CallCommand::Silence);
			if let Some(item) = item {
				self.items.remove(&item);
			}
			self.cancelled.insert(response);
		} else {
			self.command(CallCommand::Silence);
			self.settle(&response);
		}
	}

	/// Cut short what a held call's agent is saying, leaving the call open:
	/// each response in progress cancelled, its post closing as interrupted
	/// as its end lands, and the speaker silenced. Its tool calls run on,
	/// their answers asking for no response after them.
	fn cut(&mut self) {
		let running = self
			.responses
			.iter()
			.filter(|(id, responding)| {
				responding.ended.is_none() && !self.cancelled.contains(*id)
			})
			.map(|(id, _)| id.clone())
			.collect::<Vec<_>>();
		for response in running {
			self.send(RealtimeClientEvent::ResponseCancel);
			self.cancelled.insert(response);
		}
		self.command(CallCommand::Silence);
	}

	/// Settle the response `id` once it has ended and every tool call it
	/// made is answered: a response asked for once calls are answered,
	/// unless the turn asking is gone, else its ask ended as it did.
	fn settle(&mut self, id: &SmolStr) {
		let Some(responding) = self.responses.get(id) else {
			return;
		};
		let (Some(cancelled), 0) = (responding.ended, responding.calls) else {
			return;
		};
		let Responding { ask, follow, .. } = self.responses.remove(id).unwrap();
		let wanted = ask.as_ref().is_none_or(|ask| ask.waiter.is_some());
		match (ask, follow && !cancelled && wanted) {
			(ask, true) => {
				self.send(RealtimeClientEvent::ResponseCreate);
				if let Some(ask) = ask {
					self.asks.push_front(ask);
				}
			}
			(Some(ask), false) => self.end_ask(ask, match cancelled {
				true => ResponseEnd::Cancelled,
				false => ResponseEnd::Completed,
			}),
			(None, false) => {}
		}
	}

	/// End `ask` with `end`, opening the microphone it muted.
	fn end_ask(&mut self, ask: Ask, end: ResponseEnd) {
		if self.turn_muted == Some(ask.id) {
			self.turn_muted = None;
			self.sync_mute();
		}
		if let Some(waiter) = ask.waiter {
			waiter.signal(end);
		}
	}

	/// Whether a turn is waiting on a response of this call.
	fn asking(&self) -> bool {
		self.asks
			.iter()
			.chain(self.responses.values().filter_map(|r| r.ask.as_ref()))
			.any(|ask| ask.waiter.is_some())
	}

	/// Open the connection, then move events both ways until the call is
	/// removed, which drops this task. A connection that drops is opened
	/// again ([`Self::redial`]), at once and then after a growing pause,
	/// until [`Self::RETRIES`] attempts in a row fail; a connection that
	/// fails to open the first time fails the call.
	async fn pump(
		agent: AsyncEntity,
		transport: Option<RealtimeTransport>,
		mut config: RealtimeConfig,
		levels: Arc<CallLevels>,
		mut commands: async_channel::Receiver<CallCommand>,
	) -> Result {
		// attempts in a row that failed to open or dropped soon after
		let mut failures = 0u32;
		loop {
			if failures > 1 {
				time_ext::sleep(Self::RETRY_PAUSE * (failures - 1)).await;
			}
			let connected = match &transport {
				Some(transport) => transport.connect(config.clone()).await,
				None => RealtimeConnection::connect(config.clone()).await,
			};
			let mut connection = match connected {
				Ok(connection) => connection,
				Err(err) if failures == 0 || failures >= Self::RETRIES => {
					return Self::fail(
						&agent,
						format!("voice failed to connect: {err}"),
					)
					.await;
				}
				Err(err) => {
					warn!("voice failed to reconnect: {err}");
					failures += 1;
					continue;
				}
			};
			agent
				.with_world(|world, entity| {
					if let Some(mut call) = world.get_mut::<Self>(entity) {
						call.phase = CallPhase::Open;
					}
				})
				.await?;
			let opened = Instant::now();
			if !Self::converse(&agent, &mut connection, &levels, &commands)
				.await?
			{
				return Ok(());
			}
			drop(connection);
			failures = match opened.elapsed() < Self::STABLE {
				true => failures + 1,
				false => 1,
			};
			if failures > Self::RETRIES {
				return Self::fail(
					&agent,
					"the voice connection closed".into(),
				)
				.await;
			}
			warn!("the voice connection dropped, reconnecting");
			(config, commands) = agent
				.with_world(|world, entity| Self::redial(world, entity))
				.await??;
		}
	}

	/// How many connections in a row may fail to open, or drop within
	/// [`Self::STABLE`] of opening, before the call fails.
	const RETRIES: u32 = 3;
	/// How long a connection stays open to count as having held.
	const STABLE: Duration = Duration::from_secs(10);
	/// The pause before each retry after the first, growing with each.
	const RETRY_PAUSE: Duration = Duration::from_secs(1);

	/// Move events both ways on `connection`, answering whether it dropped,
	/// `false` once the call is gone.
	async fn converse(
		agent: &AsyncEntity,
		connection: &mut RealtimeConnection,
		levels: &CallLevels,
		commands: &async_channel::Receiver<CallCommand>,
	) -> Result<bool> {
		loop {
			let next = {
				let command = core::pin::pin!(commands.recv());
				let event = core::pin::pin!(connection.recv());
				match async_ext::select(command, event).await {
					Either::Left((command, _)) => Either::Left(command),
					Either::Right((event, _)) => Either::Right(event),
				}
			};
			match next {
				Either::Left(Ok(CallCommand::Send(event))) => {
					if let Err(err) = connection.send(&event) {
						warn!("a realtime event failed to send: {err}");
						return Ok(true);
					}
				}
				Either::Left(Ok(CallCommand::Mute(muted))) => {
					connection.set_muted(muted);
				}
				Either::Left(Ok(CallCommand::Silence)) => {
					connection.silence();
				}
				Either::Left(Ok(CallCommand::Levels)) => {
					*levels.levels.lock().unwrap() = connection.levels();
					levels.asked.store(false, Ordering::Relaxed);
				}
				// the call is gone, so hang up
				Either::Left(Err(_)) => return Ok(false),
				Either::Right(Some(Ok(event))) => {
					agent
						.with_world(move |world, entity| {
							Self::receive(world, entity, event)
						})
						.await??;
				}
				Either::Right(Some(Err(err))) => {
					warn!("a realtime event failed to read: {err}");
				}
				Either::Right(None) => return Ok(true),
			}
		}
	}

	/// Record that the connection of `agent` failed, as an error post by the
	/// agent, ending every turn waiting on it.
	async fn fail(agent: &AsyncEntity, message: String) -> Result {
		agent
			.with_world(move |world, entity| -> Result {
				error!("{message}");
				world.with_state::<ThreadRecordsQuery, _>(
					|mut query| -> Result {
						let post = AgentPost::new_error(
							query.actor_id(entity)?,
							query.thread_id(entity)?,
							message.clone(),
							PostStatus::Completed,
						);
						query.push_post(entity, post)
					},
				)?;
				if let Some(mut call) = world.get_mut::<Self>(entity) {
					call.end_all(ResponseEnd::Failed(message.clone()));
					call.failed = Some(message);
				}
				Ok(())
			})
			.await?
	}

	/// End every ask, and the turn holding the call, with `end`.
	fn end_all(&mut self, end: ResponseEnd) {
		let asks = self
			.asks
			.drain(..)
			.chain(self.responses.drain().filter_map(|(_, r)| r.ask))
			.filter_map(|ask| ask.waiter)
			.chain(self.holder.take())
			.collect::<Vec<_>>();
		for waiter in asks {
			waiter.signal(end.clone());
		}
	}

	/// Apply one server event to the call and records of the agent at
	/// `agent`, then do what it asks of the world.
	fn receive(
		world: &mut World,
		agent: Entity,
		event: RealtimeServerEvent,
	) -> Result {
		let yields = world.entity(agent).contains::<InterruptOnPost>()
			&& world.entity(agent).contains::<AgentTurn>();
		let effects = world.with_state::<(
			Query<&mut Self>,
			ThreadRecordsQuery,
			Query<&VoiceState>,
		), _>(
			|(mut calls, mut query, states)| -> Result<_> {
				let Ok(mut call) = calls.get_mut(agent) else {
					return Ok(Vec::new());
				};
				let actor = query.actor_id(agent)?;
				let thread = query.thread_id(agent)?;
				let window = query.thread_entity(agent)?;
				let person = states
					.get(window)
					.ok()
					.and_then(|state| state.person().clone());
				let mut records = query.records_mut(agent)?;
				call.apply(&mut records, (actor, thread), person, yields, event)
			},
		)?;
		for effect in effects {
			match effect {
				Effect::Interrupt => {
					world.trigger(InterruptTurn::new(agent));
				}
				Effect::Dispatch { response, call } => {
					Self::dispatch(world, agent, response, call);
				}
			}
		}
		Ok(())
	}

	/// Apply one server event to `records`, as the agent `actor` whose
	/// call this is, answering what it asks of the world. `yields` when
	/// the agent yields to speech in the turn it is taking.
	fn apply(
		&mut self,
		records: &mut ThreadRecords,
		(actor, thread): (ActorId, ThreadId),
		person: Option<ActorId>,
		yields: bool,
		event: RealtimeServerEvent,
	) -> Result<Vec<Effect>> {
		use RealtimeServerEvent::*;
		let mut effects = Vec::new();
		match event {
			SpeechStarted { item_id } => {
				self.hearing = true;
				self.began.insert(item_id, PostId::now());
				// speech starting is the post it is about to be, so it cuts
				// short a turn that yields to one, beet's own interrupt
				if yields && self.asking() {
					effects.push(Effect::Interrupt);
				}
			}
			SpeechStopped { .. } => self.hearing = false,
			OutputAudioStarted => self.playing = true,
			OutputAudioStopped => self.playing = false,
			InputTranscriptDelta { item_id, delta } => {
				let person = records.author(person.as_ref())?;
				self.transcribe(
					records,
					item_id,
					(person, thread),
					Transcript::Delta(delta),
					None,
				);
			}
			InputTranscriptDone {
				item_id,
				transcript,
			} => {
				let person = records.author(person.as_ref())?;
				self.transcribe(
					records,
					item_id,
					(person, thread),
					Transcript::Done(transcript),
					None,
				);
			}
			ResponseCreated { response } => {
				let ask = self.asks.pop_front();
				// its turn was cut short before it began
				if ask.as_ref().is_some_and(|ask| ask.waiter.is_none()) {
					self.send(RealtimeClientEvent::ResponseCancel);
					self.cancelled.insert(response.id.clone());
				}
				self.responses
					.insert(response.id, Responding { ask, ..default() });
			}
			OutputTranscriptDelta {
				response_id,
				item_id,
				delta,
			} if !self.cancelled.contains(&response_id) => {
				self.speaks(&response_id, &item_id);
				self.transcribe(
					records,
					item_id,
					(actor, thread),
					Transcript::Delta(delta),
					Some(response_id),
				);
			}
			OutputTranscriptDone {
				response_id,
				item_id,
				transcript,
			} if !self.cancelled.contains(&response_id) => {
				self.speaks(&response_id, &item_id);
				self.transcribe(
					records,
					item_id,
					(actor, thread),
					Transcript::Done(transcript),
					Some(response_id),
				);
			}
			ResponseItemDone {
				response_id,
				item:
					RealtimeItem::FunctionCall {
						call_id,
						name,
						arguments,
					},
			} if !self.cancelled.contains(&response_id) => {
				let post = AgentPost::new_function_call(
					actor,
					thread,
					name.as_str(),
					call_id.as_str(),
					arguments,
					PostStatus::Completed,
				);
				self.write(records, post.clone(), Some(response_id.clone()));
				let responding =
					self.responses.entry(response_id.clone()).or_default();
				responding.calls += 1;
				responding.follow |= name != RealtimeStreamer::SILENCE;
				if let Some(AgentPost::FunctionCall(call)) =
					AgentPost::new(&post)
				{
					effects.push(Effect::Dispatch {
						response: response_id,
						call: call.into_owned(),
					});
				}
			}
			ResponseDone { response } => {
				let cancelled = response.is_cancelled();
				// its transcripts close with it, since the provider ends a
				// transcript before it reports the response cancelled
				self.close_spoken(records, &actor, match cancelled {
					true => PostStatus::Interrupted,
					false => PostStatus::Completed,
				});
				// the provider cancelled it, so what it had queued is dropped
				let ours = self.cancelled.remove(&response.id);
				if cancelled && !ours {
					self.command(CallCommand::Silence);
				}
				self.responses.entry(response.id.clone()).or_default().ended =
					Some(cancelled);
				self.settle(&response.id);
			}
			Error { error } => {
				warn!("the realtime provider refused: {}", error.message);
				records.upsert_post(AgentPost::new_error(
					actor,
					thread,
					error.message,
					PostStatus::Completed,
				));
			}
			_ => {}
		}
		effects.xok()
	}

	/// Note that `response` speaks the item `item`, the one a cancel
	/// truncates.
	fn speaks(&mut self, response: &SmolStr, item: &SmolStr) {
		if let Some(responding) = self.responses.get_mut(response) {
			responding.item = Some(item.clone());
		}
	}

	/// Write `post` as the call's own, with the metadata of `response` if
	/// it is a response's.
	fn write(
		&mut self,
		records: &mut ThreadRecords,
		post: LoadedPost,
		response: Option<SmolStr>,
	) {
		let id = post.id();
		if let Some(response) = response
			&& records.meta(id).is_none()
		{
			records.set_meta(ResponseMeta {
				post_id: id,
				provider_slug: self.streamer.provider_slug(),
				model_slug: self.streamer.model_slug(),
				response_id: response,
				response_stored: false,
				usage: None,
				read: records.read_through(),
				mid_turn: false,
			});
		}
		self.own.insert(id);
		records.upsert_post(post);
	}

	/// Answer the tool call `call` the model made in `response`, in a task
	/// of its own so speech continues while it runs: the silence tool at
	/// once, the delegate tool by the route it names, any other by the
	/// agent's routes.
	fn dispatch(
		world: &mut World,
		agent: Entity,
		response: SmolStr,
		call: OwnedFunctionCall,
	) {
		let Some(streamer) =
			world.get::<Self>(agent).map(|call| call.streamer.clone())
		else {
			return;
		};
		let now = |answer: ToolAnswer, world: &mut World| {
			if let Err(err) = Self::answered(
				world,
				agent,
				response.clone(),
				call.clone(),
				answer,
			) {
				world.handle_command_error::<Self>(err);
			}
		};
		if call.name() == RealtimeStreamer::SILENCE {
			now(ToolAnswer::Text("Silent: nothing was said.".into()), world);
			return;
		}
		let delegate = match call.name() == RealtimeStreamer::DELEGATE {
			true => {
				match Self::delegate_request(world, agent, &streamer, &call) {
					Ok(request) => Some(request),
					Err(err) => {
						now(
							ToolAnswer::Failed(format!(
								"Function call refused '{}': {err}",
								call.name()
							)),
							world,
						);
						return;
					}
				}
			}
			false => None,
		};
		let call_id = SmolStr::new(call.call_id());
		let answering = response.clone();
		let task = world.entity_mut(agent).run_task_local(
			move |entity: AsyncEntity| async move {
				let router = ToolAnswer::router(&entity).await?;
				let answer = match (delegate, router) {
					(Some(request), Some(router)) => {
						ToolAnswer::exchange(&entity, router, request, &call)
							.await
					}
					(_, router) => {
						ToolAnswer::call(&entity, router, &call).await
					}
				};
				entity
					.with_world(move |world, agent| {
						Self::answered(world, agent, answering, call, answer)
					})
					.await?
			},
		);
		if let Some(mut call) = world.get_mut::<Self>(agent) {
			call.tools.insert(call_id, ToolCall { response, task });
		}
	}

	/// The request the delegate tool's `call` makes of the route its
	/// streamer names: the person's words as `prompt`, the delegating post
	/// as `--spawned-by`, and as `--branch-of` too where the delegate
	/// continues the conversation, its progress watched from now.
	///
	/// ## Errors
	///
	/// Errors when the streamer names no delegate route, or the call holds
	/// no `prompt`.
	fn delegate_request(
		world: &mut World,
		agent: Entity,
		streamer: &RealtimeStreamer,
		call: &OwnedFunctionCall,
	) -> Result<Request> {
		if streamer.delegate.is_empty() {
			bevybail!("this agent names no delegate route");
		}
		let args = json_ext::from_str::<DelegateArgs>(call.arguments())?;
		let delegating = world
			.with_state::<(ThreadRecordsQuery, Query<&Thread>), _>(
				|(query, threads)| {
					threads
						.get(query.thread_entity(agent)?)?
						.post_path(call.post())
				},
			)?;
		let mut request = Request::get(streamer.delegate.as_str())
			.with_param("prompt", &args.prompt)
			.with_param("spawned-by", delegating.as_str());
		if streamer.branch {
			request = request.with_param("branch-of", delegating.as_str());
		}
		let call_post = call.post();
		if let Some(mut call) = world.get_mut::<Self>(agent) {
			call.delegates.insert(call_post, RunningDelegate {
				path: delegating,
				forwarded: default(),
			});
		}
		request.xok()
	}

	/// Write the output `answer` of `call`, made in `response`, as the
	/// call's own, send it to the connection and settle the response.
	///
	/// ## Errors
	///
	/// Errors when the agent is in no window.
	fn answered(
		world: &mut World,
		agent: Entity,
		response: SmolStr,
		call: OwnedFunctionCall,
		answer: ToolAnswer,
	) -> Result {
		world.with_state::<(Query<&mut Self>, ThreadRecordsQuery), _>(
			|(mut calls, mut query)| -> Result {
				let Ok(mut this) = calls.get_mut(agent) else {
					return Ok(());
				};
				let call_id = SmolStr::new(call.call_id());
				// the task answering is this call's own, so let it finish
				if let Some(ToolCall { task, .. }) = this.tools.remove(&call_id)
				{
					task.detach();
				}
				let post = answer.into_post(
					query.actor_id(agent)?,
					query.thread_id(agent)?,
					&call,
				);
				let output = RealtimePriming::output_text(&post);
				this.write(&mut *query.records_mut(agent)?, post, None);
				this.delegates.remove(&call.post());
				this.send(RealtimeClientEvent::ItemCreate {
					item: RealtimeItem::FunctionCallOutput { call_id, output },
				});
				if let Some(responding) = this.responses.get_mut(&response) {
					responding.calls = responding.calls.saturating_sub(1);
				}
				this.settle(&response);
				Ok(())
			},
		)
	}

	/// Write a transcript's change as the post of `item`, by `author`,
	/// begun with its first text, an empty one writing nothing. A person's
	/// takes the id minted as its speech started and completes with the
	/// whole of it; a response's, carrying its metadata, stays in progress
	/// until its response ends ([`Self::close_spoken`]), which may yet be
	/// cancelled.
	fn transcribe(
		&mut self,
		records: &mut ThreadRecords,
		item: SmolStr,
		(author, thread): (ActorId, ThreadId),
		transcript: Transcript,
		response: Option<SmolStr>,
	) {
		let existing = self
			.items
			.get(&item)
			.and_then(|id| records.post(*id))
			.cloned();
		// nothing heard is no post, ie noise transcribed as nothing, so it
		// never passes a person's turn
		let empty = match &transcript {
			Transcript::Delta(text) | Transcript::Done(text) => {
				text.trim().is_empty()
			}
		};
		if existing.is_none() && empty {
			if matches!(transcript, Transcript::Done(_)) {
				self.began.remove(&item);
			}
			return;
		}
		let post = match (existing, transcript) {
			(Some(mut post), Transcript::Delta(delta)) => {
				let text =
					format!("{}{delta}", post.text().unwrap_or_default());
				post.set_text(text);
				post
			}
			(Some(mut post), Transcript::Done(text)) => {
				post.set_text(text);
				if response.is_none() {
					post.set_status(PostStatus::Completed);
				}
				post
			}
			(None, Transcript::Delta(delta)) => AgentPost::new_text(
				author,
				thread,
				delta,
				PostStatus::InProgress,
			),
			(None, Transcript::Done(text)) => {
				AgentPost::new_text(author, thread, text, match response {
					None => PostStatus::Completed,
					Some(_) => PostStatus::InProgress,
				})
			}
		};
		// a person's utterance sorts as its speech started
		let post = match self.began.remove(&item) {
			Some(id) if response.is_none() => post.with_id(id),
			_ => post,
		};
		match post.status() {
			PostStatus::InProgress => self.items.insert(item, post.id()),
			_ => self.items.remove(&item),
		};
		self.write(records, post, response);
	}

	/// Close each of `agent`'s transcripts in progress as `status`, as its
	/// response ends: completed, or interrupted where it was cancelled.
	fn close_spoken(
		&mut self,
		records: &mut ThreadRecords,
		agent: &ActorId,
		status: PostStatus,
	) {
		let open = self
			.items
			.iter()
			.filter_map(|(item, id)| Some((item.clone(), records.post(*id)?)))
			.filter(|(_, post)| post.author() == agent)
			.map(|(item, post)| (item, post.clone()))
			.collect::<Vec<_>>();
		for (item, mut post) in open {
			self.items.remove(&item);
			post.set_status(status);
			records.upsert_post(post);
		}
	}
}

/// The arguments of the delegate tool.
#[derive(Deserialize)]
struct DelegateArgs {
	/// The person's own words, verbatim.
	prompt: String,
}

/// A change to a streaming transcript.
enum Transcript {
	Delta(String),
	Done(String),
}

impl Drop for RealtimeCall {
	/// End every turn waiting on the connection, which is hanging up.
	fn drop(&mut self) { self.end_all(ResponseEnd::Closed); }
}

/// The stop control and every other [`InterruptTurn`] on a spoken agent, for
/// its call: a held call's agent ([`Respond::Provider`]), whose turn is the
/// call, has what it is saying cut short and its call left open
/// ([`RealtimeCall::cut`]); an agent taking no turn has its speaker
/// silenced, since what it last said may still be playing. A turn asked
/// for is cancelled and silenced by its own guard, as it is cut short.
pub(crate) fn interrupt_call(
	ev: On<InterruptTurn>,
	mut calls: Query<&mut RealtimeCall>,
	turns: Query<(), With<AgentTurn>>,
) {
	let Ok(mut call) = calls.get_mut(ev.entity) else {
		return;
	};
	match (call.holder.is_some(), turns.contains(ev.entity)) {
		(true, _) => call.cut(),
		(false, false) => call.command(CallCommand::Silence),
		(false, true) => {}
	}
}

/// Forward to each connection every post it did not write that landed since
/// it last looked, as an item ([`RealtimePriming::forwarded`]), ie a typed
/// note or a delegate's answer.
pub(crate) fn forward_posts(
	mut commands: Commands,
	mut calls: Populated<(Entity, &ActorRef, &mut RealtimeCall)>,
	query: ThreadRecordsQuery,
	texts: RichTextsQuery,
) {
	for (entity, actor, mut call) in calls.iter_mut() {
		let (Ok(window), Ok(records)) =
			(query.thread_entity(entity), query.records(entity))
		else {
			continue;
		};
		if records.revision() == call.seen {
			continue;
		}
		call.seen = records.revision();
		let rich = texts.rendered(entity, window, records, actor);
		let (items, through) = RealtimePriming::forwarded(
			records,
			actor,
			call.through,
			&call.own,
			&rich,
		);
		call.through = through;
		for item in items {
			call.send(RealtimeClientEvent::ItemCreate { item });
		}
		// a document is rendered, then forwarded with what waited on it
		if rich.first_unrendered() > call.through {
			commands.entity(entity).queue_async_local(
				async |entity: AsyncEntity| -> Result {
					RichTexts::for_agent(&entity).await?;
					entity
						.with(|mut entity| {
							// the call may have closed since
							if let Some(mut call) =
								entity.get_mut::<RealtimeCall>()
							{
								call.seen = default();
							}
						})
						.await
				},
			);
		}
	}
}

/// Forward to each connection a running delegate's progress as it lands:
/// each completed text of an agent in a window its delegating post spawned
/// (the window's [`ThreadEntry`] naming it `spawned_by`), once.
pub(crate) fn forward_progress(
	mut calls: Populated<&mut RealtimeCall>,
	windows: Query<(&ThreadEntry, &ThreadRecords)>,
) {
	for mut call in calls.iter_mut().filter(|call| !call.delegates.is_empty()) {
		let mut items = Vec::new();
		for (entry, records) in windows.iter() {
			let Some(delegate) = entry
				.params()
				.spawned_by
				.as_ref()
				.and_then(|delegating| {
					call.delegates
						.values_mut()
						.find(|delegate| &delegate.path == delegating)
				})
			else {
				continue;
			};
			for view in records.content_posts().filter(|view| {
				view.actor.role() == ActorRole::Agent
					&& view.post.is::<PostText>()
					&& view.post.status() == PostStatus::Completed
			}) {
				if delegate.forwarded.insert(view.post.id()) {
					items.push(RealtimeItem::message(
						RealtimeRole::User,
						format!(
							"<progress author=\"{}\">{}</progress>",
							ModelText::attribute(view.actor.name()),
							ModelText::said(&view.post.to_string())
						),
					));
				}
			}
		}
		for item in items {
			call.send(RealtimeClientEvent::ItemCreate { item });
		}
	}
}

#[cfg(all(test, feature = "agent"))]
mod test {
	use crate::prelude::*;
	use crate::realtime::realtime_streamer::voice_test::*;
	use crate::realtime::*;
	use crate::streaming::rich_texts::test::rooms;
	use crate::types::hold_thread::held_test::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A tool answering once its writer's gate is released, ie slow work.
	const SLOW: &str = r#"
<Thread {(Sequence, MountThreadStore{path:"slow"})}>
	<Actor kind="Person" {DocMeta{title:"Asker"}}/>
	<Actor kind="Agent" {DocMeta{title:"Writer"}} {MockPostStreamer{script:[Hold("checked")]}}/>
</Thread>
"#;

	/// A delegate: a researcher reporting progress, then a writer answering
	/// once its gate is released.
	const WORKER: &str = r#"
<Thread {(Sequence, MountThreadStore{path:"work"})}>
	<Actor kind="Person" {DocMeta{title:"Asker"}}/>
	<Actor kind="Agent" {DocMeta{title:"Researcher"}} {MockPostStreamer{script:[Text("found it")]}}/>
	<Actor kind="Agent" {DocMeta{title:"Writer"}} {MockPostStreamer{script:[Hold("all done")]}}/>
</Thread>
"#;

	/// A call of `tool` with `arguments`, saying `say` after it.
	fn call(tool: &str, arguments: Value, say: &str) -> MockVoice {
		MockVoice::Call {
			tool: tool.into(),
			arguments,
			say: say.into(),
		}
	}

	/// Release every held writer of a tool's thread.
	fn release_writers(world: &mut World) {
		for streamer in world.query::<&MockPostStreamer>().iter(world) {
			streamer.gate().release();
		}
	}

	/// The names of the tools the mock's first connection declared.
	fn declared(world: &mut World) -> Vec<String> {
		mock(world)
			.records()
			.into_iter()
			.find_map(|record| match record {
				MockRecord::Connected(session) => Some(session.tools),
				_ => None,
			})
			.unwrap()
			.into_iter()
			.map(|tool| tool.name.to_string())
			.collect()
	}

	/// The outputs the connections were sent, in order.
	fn outputs(world: &mut World) -> Vec<String> {
		heard(world)
			.into_iter()
			.filter_map(|heard| {
				heard.strip_prefix("output: ").map(String::from)
			})
			.collect()
	}

	/// A document posted to an open call is sent as its render, what is
	/// posted after it waiting its turn.
	#[beet_core::test]
	async fn a_document_is_heard_as_its_render() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("hi".into()),
				MockVoice::Reply("hello".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		let rooms = rooms(&mut app, "120");
		let window = window(app.world_mut());
		let mut window = app.world_mut().entity_mut(window);
		let thread = window.get::<Thread>().unwrap().id();
		let mut records = window.get_mut::<ThreadRecords>().unwrap();
		let person = actor_id!("person");
		records.upsert_post(LoadedPost::from_value(
			person.clone(),
			thread,
			SceneBody::DEF,
			rooms,
			PostStatus::Completed,
		));
		records.upsert_post(AgentPost::new_text(
			person,
			thread,
			"which is cheaper?",
			PostStatus::Completed,
		));
		pump_until(&mut app, "both heard", |world| {
			heard(world).iter().any(|item| item.contains("cheaper"))
		});
		let heard = heard(app.world_mut());
		heard[heard.len() - 2]
			.as_str()
			.xpect_contains("Two are **free** tonight.")
			.xpect_contains("Garden, 120");
	}

	/// A spoken agent's tools are its routes, declared with voice's own: a
	/// call is answered through its router, one it lacks refused as its
	/// not-found, and each answer asks for the response that says it.
	#[beet_core::test]
	async fn a_call_is_answered_through_the_agents_routes() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("note.txt"), "a note".to_string())
			.await
			.unwrap();
		let (mut app, root) = spoken(
			&store,
			&chat_with(
				1,
				AGENT,
				"<Router><StoreToolset read_only=true/></Router>",
			),
			MockRealtime::with_script([
				MockVoice::Said("read it".into()),
				call("read-blob", value!({"path": "note.txt"}), ""),
				call("write-text", value!({"path": "b.txt", "text": "b"}), ""),
				MockVoice::Reply("it says a note".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		declared(app.world_mut()).xpect_eq(
			["list-blobs", "read-blob", "silence"]
				.map(String::from)
				.to_vec(),
		);
		let outputs = outputs(app.world_mut());
		outputs.len().xpect_eq(2);
		outputs[0].as_str().xpect_contains("a note");
		outputs[1]
			.as_str()
			.xpect_contains("write-text")
			.xpect_contains("404");
		heard(app.world_mut())
			.iter()
			.filter(|heard| *heard == "create")
			.count()
			.xpect_eq(3);
		said(app.world_mut())
			.last()
			.unwrap()
			.xpect_eq("agent: it says a note");
		// the call and its output are the connection's own, never sent back
		let window = window(app.world_mut());
		let records = app.world().get::<ThreadRecords>(window).unwrap();
		records
			.posts()
			.iter()
			.filter(|post| post.is::<ToolOutput>())
			.count()
			.xpect_eq(2);
		// a forwarded call would be an item with no text
		heard(app.world_mut())
			.contains(&"item: ".to_string())
			.xpect_false();
	}

	/// Speech continues while a tool runs: what the response says after
	/// calling it lands before the tool answers, and the answer is said
	/// once it does.
	#[beet_core::test]
	async fn speech_continues_while_a_tool_runs() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken_with(
			&store,
			&[("Slow.bsx", SLOW)],
			&chat_with(
				1,
				AGENT,
				r#"<Router><Route path="slow" {ThreadRoute{source:Document("Slow.bsx")}}/></Router>"#,
			),
			MockRealtime::with_script([
				MockVoice::Said("check it".into()),
				call("slow", value!({}), "one moment"),
				MockVoice::Reply("it checks out".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "spoke while the tool runs", |world| {
			said(world).contains(&"agent: one moment".to_string())
				&& world
					.query::<&ThreadRecords>()
					.iter(world)
					.any(|records| records.in_progress().next().is_some())
		});
		outputs(app.world_mut()).xpect_empty();
		release_writers(app.world_mut());
		pump_until(&mut app, "finished", |_| done.get());
		outputs(app.world_mut())[0]
			.as_str()
			.xpect_contains("checked");
		said(app.world_mut())
			.last()
			.unwrap()
			.xpect_eq("agent: it checks out");
	}

	/// The delegate tool hands the person's words to a text agent in a
	/// thread spawned by the delegating post: its progress reaches the
	/// connection as it lands, and its answer is the call's output.
	#[beet_core::test]
	async fn a_delegate_reports_its_progress() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken_with(
			&store,
			&[("Worker.bsx", WORKER)],
			&chat_with(
				1,
				r#"(MockPostStreamer, RealtimeStreamer{delegate:"work"})"#,
				r#"<Router><Route path="work" {ThreadRoute{source:Document("Worker.bsx"), message:"{prompt}"}}/></Router>"#,
			),
			MockRealtime::with_script([
				MockVoice::Said("write the report".into()),
				call(
					"delegate",
					value!({"prompt": "write the report"}),
					"on it",
				),
				MockVoice::Reply("the report is done".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		// either may land first
		pump_until(&mut app, "progressed while speaking", |world| {
			heard(world).contains(
				&"item: <progress author=\"Researcher\">found it</progress>"
					.to_string(),
			) && said(world).contains(&"agent: on it".to_string())
		});
		outputs(app.world_mut()).xpect_empty();
		declared(app.world_mut())
			.contains(&"delegate".to_string())
			.xpect_true();
		release_writers(app.world_mut());
		pump_until(&mut app, "finished", |_| done.get());
		outputs(app.world_mut())[0]
			.as_str()
			.xpect_contains("all done");
		said(app.world_mut())
			.last()
			.unwrap()
			.xpect_eq("agent: the report is done");
		// the delegate's thread records the delegating post
		let window = window(app.world_mut());
		let records = app.world().get::<ThreadRecords>(window).unwrap();
		let thread = app.world().get::<Thread>(window).unwrap();
		let delegating = records
			.posts()
			.iter()
			.find(|post| post.is::<ToolCall>())
			.unwrap()
			.id();
		let work = stored(&store, "work").await;
		work.len().xpect_eq(1);
		work[0]
			.0
			.spawned_by()
			.xpect_eq(Some(&thread.post_path(delegating).unwrap()));
		texts(&work[0].1)
			.contains(&"write the report".to_string())
			.xpect_true();
	}

	/// An interrupt aimed at a spoken agent taking no turn, ie the stop
	/// control once its reply has ended, silences what may still be playing
	/// of it.
	#[beet_core::test]
	async fn stopping_after_a_reply_silences_it() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("hello".into()),
				MockVoice::Reply("hi".into()),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		let agent = app
			.world_mut()
			.query_filtered::<Entity, With<RealtimeStreamer>>()
			.single(app.world())
			.unwrap();
		app.world_mut().trigger(InterruptTurn::new(agent));
		pump_until(&mut app, "silenced", |world| {
			heard(world).last().is_some_and(|heard| heard == "silenced")
		});
		heard(app.world_mut())
			.contains(&"cancel".to_string())
			.xpect_false();
	}

	/// The silence tool lets the model say nothing: answered at once, it
	/// asks for no response after it, so the turn ends with the one asked.
	#[beet_core::test]
	async fn silence_asks_for_nothing_after_it() {
		let store = BlobStore::temp();
		let (mut app, root) = spoken(
			&store,
			&chat(1),
			MockRealtime::with_script([
				MockVoice::Said("thanks".into()),
				call("silence", value!({}), ""),
			]),
		)
		.await;
		let done = start(&mut app, root, true);
		pump_until(&mut app, "finished", |_| done.get());
		outputs(app.world_mut())[0]
			.as_str()
			.xpect_contains("Silent");
		heard(app.world_mut())
			.iter()
			.filter(|heard| *heard == "create")
			.count()
			.xpect_eq(1);
	}
}
