//! [`RealtimeCall`]: an agent's connection while voice is on, and the pump
//! moving its events both ways.
use crate::prelude::*;
use crate::realtime::*;
use beet_core::prelude::*;
use futures::future;
use futures::future::Either;
use std::collections::VecDeque;

/// An agent's realtime connection while voice is on in its thread, on the
/// agent's behavior entity across turns, whoever's turn it is.
///
/// Its pump, the task it owns, opens the connection and moves events both
/// ways for as long as it is open: the transcripts in as posts, every post
/// it did not write out as an item ([`forward_posts`]). Removed, as voice
/// turns off or the behavior despawns, it drops the pump and the connection
/// hangs up.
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
	/// Each response asked for and not yet begun, in order.
	asks: VecDeque<Ask>,
	/// Each response begun, by its id.
	responding: HashMap<SmolStr, Ask>,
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
	/// The provider and model its posts' metadata names.
	model: (SmolStr, SmolStr),
	_pump: AsyncTask,
}

/// What the pump sends a connection.
enum CallCommand {
	Send(RealtimeClientEvent),
	Mute(bool),
}

/// One response an agent's turn asked for.
struct Ask {
	id: u64,
	/// Signalled as the response ends; `None` once the turn asking is gone.
	waiter: Option<OnceValue<ResponseEnd>>,
}

/// How a response a turn asked for ended.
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

impl RealtimeCall {
	/// Open a connection for every agent beneath `window` that speaks
	/// ([`RealtimeStreamer`]) and has none.
	///
	/// ## Errors
	///
	/// Errors as [`Self::open`] does.
	pub(crate) fn open_all(world: &mut World, window: Entity) -> Result {
		for agent in Self::speakers(world, window) {
			Self::open(world, agent)?;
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
	/// its context ([`RealtimePriming`]), through the transport declared at
	/// or above it, else the target's own ([`RealtimeConnection::connect`]).
	///
	/// ## Errors
	///
	/// Errors when the agent is in no window, or its streamer is refused.
	pub(crate) fn open(world: &mut World, agent: Entity) -> Result {
		if world.entity(agent).contains::<Self>() {
			return Ok(());
		}
		let streamer = world
			.get::<RealtimeStreamer>(agent)
			.cloned()
			.ok_or_else(|| {
				bevyhow!("the agent {agent} has no `RealtimeStreamer`")
			})?;
		streamer.refuse()?;
		let (priming, seen, person_muted, transport) =
			world.with_state::<(
				ThreadRecordsQuery,
				Query<&VoiceState>,
				AncestorQuery<&RealtimeTransport>,
			), _>(|(query, states, transports)| -> Result<_> {
				let actor = query.actor_id(agent)?;
				let window = query.thread_entity(agent)?;
				let records = query.records(agent)?;
				(
					RealtimePriming::new(records, &actor),
					records.revision(),
					states.get(window).is_ok_and(|state| state.muted()),
					transports.get(agent).ok().cloned(),
				)
					.xok()
			})?;
		let config = RealtimeConfig {
			session: streamer.session(priming.instructions)?,
			key: None,
		};
		let (outgoing, commands) = async_channel::unbounded();
		let mut call = Self {
			outgoing,
			seen,
			through: priming.through,
			own: default(),
			items: default(),
			asks: default(),
			responding: default(),
			next_ask: 0,
			turn_muted: None,
			person_muted,
			muted: false,
			failed: None,
			model: (streamer.provider_slug(), streamer.model_slug()),
			_pump: world.entity_mut(agent).run_task_local(move |agent| {
				Self::pump(agent, transport, config, commands)
			}),
		};
		for item in priming.items {
			call.send(RealtimeClientEvent::ItemCreate { item });
		}
		call.sync_mute();
		world.entity_mut(agent).insert(call);
		Ok(())
	}

	/// Queue `event` for the connection, in order behind what was queued
	/// before.
	fn send(&self, event: RealtimeClientEvent) {
		// a closed queue is a pump that has ended, which recorded why
		let _ = self.outgoing.try_send(CallCommand::Send(event));
	}

	/// Send the microphone's mute if it changed: muted while the person
	/// mutes it or a turn holds it.
	fn sync_mute(&mut self) {
		let muted = self.person_muted || self.turn_muted.is_some();
		if muted != self.muted {
			self.muted = muted;
			let _ = self.outgoing.try_send(CallCommand::Mute(muted));
		}
	}

	/// Ask for one response for the agent at `agent`'s turn, the microphone
	/// muted for it when `mute`, answering the ask's id and the end of its
	/// response.
	///
	/// ## Errors
	///
	/// Errors when the agent has no call, or its connection failed.
	pub(crate) fn ask(
		world: &mut World,
		agent: Entity,
		mute: bool,
	) -> Result<(u64, OnceValueRx<ResponseEnd>)> {
		Self::open(world, agent)?;
		let mut call = world.get_mut::<Self>(agent).unwrap();
		if let Some(failed) = &call.failed {
			bevybail!("{failed}");
		}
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

	/// Let go of the ask `id` of the agent at `agent`, its turn having
	/// ended, opening the microphone it muted. When `cancel`, its turn was
	/// cut short, so a response still to come or in progress is cancelled.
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

	/// Cancel the response of the ask `id`: in progress, at once; still to
	/// begin, as it does.
	fn cancel(&mut self, id: u64) {
		if let Some(ask) = self.asks.iter_mut().find(|ask| ask.id == id) {
			ask.waiter = None;
			return;
		}
		if let Some((_, ask)) =
			self.responding.iter_mut().find(|(_, ask)| ask.id == id)
		{
			ask.waiter = None;
			self.send(RealtimeClientEvent::ResponseCancel);
		}
	}

	/// Open the connection, then move events both ways until it closes or
	/// the call is removed, which drops this task.
	async fn pump(
		agent: AsyncEntity,
		transport: Option<RealtimeTransport>,
		config: RealtimeConfig,
		commands: async_channel::Receiver<CallCommand>,
	) -> Result {
		let connected = match transport {
			Some(transport) => transport.connect(config).await,
			None => RealtimeConnection::connect(config).await,
		};
		let mut connection = match connected {
			Ok(connection) => connection,
			Err(err) => {
				return Self::fail(
					&agent,
					format!("voice failed to connect: {err}"),
				)
				.await;
			}
		};
		loop {
			let next = {
				let command = core::pin::pin!(commands.recv());
				let event = core::pin::pin!(connection.recv());
				match future::select(command, event).await {
					Either::Left((command, _)) => Either::Left(command),
					Either::Right((event, _)) => Either::Right(event),
				}
			};
			match next {
				Either::Left(Ok(CallCommand::Send(event))) => {
					connection.send(&event)?;
				}
				Either::Left(Ok(CallCommand::Mute(muted))) => {
					connection.set_muted(muted);
				}
				// the call is gone, so hang up
				Either::Left(Err(_)) => return Ok(()),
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
				Either::Right(None) => {
					return Self::fail(
						&agent,
						"the voice connection closed".into(),
					)
					.await;
				}
			}
		}
	}

	/// Record that the connection of `agent` failed, as an error post by the
	/// agent, ending every turn waiting on it.
	async fn fail(agent: &AsyncEntity, message: String) -> Result {
		agent
			.with_world(move |world, entity| -> Result {
				error!("{message}");
				let (actor, thread) = world
					.with_state::<ThreadRecordsQuery, _>(
						|query| -> Result<_> {
							(query.actor_id(entity)?, query.thread_id(entity)?)
								.xok()
						},
					)?;
				world.with_state::<ThreadRecordsQuery, _>(|mut query| {
					query.push_post(
						entity,
						AgentPost::new_error(
							actor,
							thread,
							message.clone(),
							PostStatus::Completed,
						),
					)
				})?;
				if let Some(mut call) = world.get_mut::<Self>(entity) {
					call.end_all(ResponseEnd::Failed(message.clone()));
					call.failed = Some(message);
				}
				Ok(())
			})
			.await?
	}

	/// End every ask with `end`.
	fn end_all(&mut self, end: ResponseEnd) {
		let asks = self
			.asks
			.drain(..)
			.chain(self.responding.drain().map(|(_, ask)| ask))
			.collect::<Vec<_>>();
		for waiter in asks.into_iter().filter_map(|ask| ask.waiter) {
			waiter.signal(end.clone());
		}
	}

	/// Apply one server event to the records of the agent at `agent`.
	fn receive(
		world: &mut World,
		agent: Entity,
		event: RealtimeServerEvent,
	) -> Result {
		world
			.with_state::<(Query<&mut Self>, ThreadRecordsQuery, Query<&VoiceState>), _>(
				|(mut calls, mut query, states)| -> Result {
					let Ok(mut call) = calls.get_mut(agent) else {
						return Ok(());
					};
					let actor = query.actor_id(agent)?;
					let thread = query.thread_id(agent)?;
					let window = query.thread_entity(agent)?;
					let person = states
						.get(window)
						.ok()
						.and_then(|state| state.person().clone());
					let mut records = query.records_mut(agent)?;
					use RealtimeServerEvent::*;
					match event {
						InputTranscriptDelta { item_id, delta } => {
							let person = records.author(person.as_ref())?;
							call.transcribe(
								&mut records,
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
							call.transcribe(
								&mut records,
								item_id,
								(person, thread),
								Transcript::Done(transcript),
								None,
							);
						}
						ResponseCreated { response } => {
							match call.asks.pop_front() {
								Some(Ask { waiter: None, id }) => {
									// its turn was cut short before it began
									call.send(
										RealtimeClientEvent::ResponseCancel,
									);
									call.responding.insert(response.id, Ask {
										id,
										waiter: None,
									});
								}
								Some(ask) => {
									call.responding.insert(response.id, ask);
								}
								None => {}
							}
						}
						OutputTranscriptDelta {
							response_id,
							item_id,
							delta,
						} => {
							call.transcribe(
								&mut records,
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
						} => {
							call.transcribe(
								&mut records,
								item_id,
								(actor, thread),
								Transcript::Done(transcript),
								Some(response_id),
							);
						}
						ResponseDone { response } => {
							let cancelled = response.is_cancelled();
							if cancelled {
								call.close_interrupted(&mut records, &actor);
							}
							if let Some(ask) =
								call.responding.remove(&response.id)
							{
								if call.turn_muted == Some(ask.id) {
									call.turn_muted = None;
									call.sync_mute();
								}
								if let Some(waiter) = ask.waiter {
									waiter.signal(match cancelled {
										true => ResponseEnd::Cancelled,
										false => ResponseEnd::Completed,
									});
								}
							}
						}
						Error { error } => {
							warn!(
								"the realtime provider refused: {}",
								error.message
							);
							records.upsert_post(AgentPost::new_error(
								actor,
								thread,
								error.message,
								PostStatus::Completed,
							));
						}
						SessionCreated
						| SessionUpdated
						| SpeechStarted { .. }
						| SpeechStopped { .. }
						| ItemDone { .. }
						| Other => {}
					}
					Ok(())
				},
			)
	}

	/// Write a transcript's change as the post of `item`, by `author`,
	/// begun with its first text and completed with the whole of it, a
	/// response's post carrying its metadata.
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
		let post = match (existing, transcript) {
			(Some(mut post), Transcript::Delta(delta)) => {
				let text =
					format!("{}{delta}", post.text().unwrap_or_default());
				post.set_text(text);
				post
			}
			(Some(mut post), Transcript::Done(text)) => {
				post.set_text(text);
				post.set_status(PostStatus::Completed);
				post
			}
			(None, Transcript::Delta(delta)) => AgentPost::new_text(
				author,
				thread,
				delta,
				PostStatus::InProgress,
			),
			(None, Transcript::Done(text)) => {
				AgentPost::new_text(author, thread, text, PostStatus::Completed)
			}
		};
		let id = post.id();
		match post.status() {
			PostStatus::InProgress => self.items.insert(item, id),
			_ => self.items.remove(&item),
		};
		if let Some(response) = response
			&& records.meta(id).is_none()
		{
			records.set_meta(ResponseMeta {
				post_id: id,
				provider_slug: self.model.0.clone(),
				model_slug: self.model.1.clone(),
				response_id: response,
				response_stored: false,
				usage: None,
				read: records.read_through(),
			});
		}
		self.own.insert(id);
		records.upsert_post(post);
	}

	/// Close each of `agent`'s transcripts in progress as interrupted, a
	/// cancelled response's.
	fn close_interrupted(
		&mut self,
		records: &mut ThreadRecords,
		agent: &ActorId,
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
			post.set_status(PostStatus::Interrupted);
			records.upsert_post(post);
		}
	}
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

/// Forward to each connection every post it did not write that landed since
/// it last looked, as an item ([`RealtimePriming::forwarded`]), ie a typed
/// note or a delegate's progress.
pub(crate) fn forward_posts(
	mut calls: Populated<(Entity, &ActorRef, &mut RealtimeCall)>,
	query: ThreadRecordsQuery,
) {
	for (entity, actor, mut call) in calls.iter_mut() {
		let Ok(records) = query.records(entity) else {
			continue;
		};
		if records.revision() == call.seen {
			continue;
		}
		call.seen = records.revision();
		let (items, through) =
			RealtimePriming::forwarded(records, actor, call.through, &call.own);
		call.through = through;
		for item in items {
			call.send(RealtimeClientEvent::ItemCreate { item });
		}
	}
}
