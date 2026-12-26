//! [`PtyReplica`]: a session a holder holds, as this runtime shows it.
use super::holder_connection::*;
use super::holder_messages::*;
use crate::prelude::*;
use crate::pty_view::pty_terminal::PtyUnseen;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;

/// On a [`PtySession`] another process holds: what this runtime last asked of
/// it there, each told again only as it changes.
///
/// The session's log and terminal are fed from the holder's, so a view reads
/// the same components it does on a session held here, and finds no
/// difference between them.
#[derive(Component)]
pub struct PtyReplica {
	asks: Sender<AttachedOp>,
	/// The lease as the holder was last asked for it.
	is_leased: bool,
	/// How many times this runtime took the lease.
	takes: u64,
	offered: Option<PtySize>,
	is_focused: bool,
	seen: u64,
}

impl PtyReplica {
	fn new(asks: Sender<AttachedOp>, seen: u64) -> Self {
		Self {
			asks,
			is_leased: false,
			takes: 0,
			offered: None,
			is_focused: false,
			seen,
		}
	}

	/// Asks the holder for `op`, in the order asked.
	fn ask(&self, op: AttachedOp) {
		// closed only as the replica leaves
		self.asks.try_send(op).ok();
	}
}

/// Passes on what a [`PtySession`] is asked of its size and its end.
struct ReplicaControl {
	asks: Sender<AttachedOp>,
	/// Each a reason it could not be ended, closed once it is gone.
	refusals: Receiver<String>,
}

impl PtyControl for ReplicaControl {
	fn resize(&self, size: PtySize) -> Result {
		self.asks
			.try_send(AttachedOp::Resize(size))
			.map_err(|_| bevyhow!("the PTY session is gone"))
	}

	fn end(&self) -> SendBoxedFuture<Result> {
		let asks = self.asks.clone();
		let refusals = self.refusals.clone();
		Box::pin(async move {
			if asks.send(AttachedOp::End).await.is_err() {
				// gone already
				return OK;
			}
			match refusals.recv().await {
				Ok(reason) => bevybail!("{reason}"),
				Err(_) => OK,
			}
		})
	}
}

/// How a connection of a replica ended.
enum Detached {
	/// The session is gone.
	Gone,
	/// The holder, or the way to it, is.
	HungUp,
}

/// A replica being kept, by the task following its session.
pub struct ReplicaFeed {
	world: AsyncWorld,
	dial: HolderDial,
	held: HeldSession,
	/// The replica once the holder has told of its terminal.
	replica: Option<Entity>,
	/// Its log.
	log: PtyLog,
	/// Whether it is told what the holder's log keeps from before.
	with_log: bool,
	asks: (Sender<AttachedOp>, Receiver<AttachedOp>),
	refusals: (Sender<String>, Receiver<String>),
	/// Closed once the replica is here.
	showing: Sender<()>,
	/// Closed with it.
	shown: Receiver<()>,
}

impl ReplicaFeed {
	/// What keeps a replica of `held` in `world`, told of it over what `dial`
	/// opens.
	pub fn new(world: AsyncWorld, dial: HolderDial, held: HeldSession) -> Self {
		let (showing, shown) = async_channel::bounded(1);
		Self {
			world,
			dial,
			held,
			replica: None,
			log: PtyLog::new(PtyLog::DEFAULT_BOUND),
			with_log: false,
			asks: async_channel::unbounded(),
			refusals: async_channel::unbounded(),
			showing,
			shown,
		}
	}

	/// Told all the holder's log keeps, as well as what follows, so a reader
	/// here is answered from any cursor one there is.
	pub fn with_log(mut self) -> Self {
		self.with_log = true;
		self
	}

	/// Closed once the replica is here, or never will be.
	pub fn shown(&self) -> Receiver<()> { self.shown.clone() }

	/// Keeps the replica until the session is gone.
	///
	/// Where the holder goes without a word the replica says its session is
	/// lost, and stays for its owner to read what it last showed.
	///
	/// ## Errors
	/// Errors where the holder tells of no such session.
	pub async fn follow(mut self) -> Result {
		// one connection cut is taken up again where it was, a holder gone
		// answers no second
		let mut told = self.attach().await;
		if matches!(told, Ok(Detached::HungUp)) {
			told = self.attach().await;
		}
		self.refusals.0.close();
		let Some(replica) = self.replica else {
			return told.map(|_| ());
		};
		match told {
			Ok(Detached::Gone) => {
				self.world.entity(replica).despawn().await.ok();
				OK
			}
			_ => {
				let failure = match told {
					Err(err) => err.to_string().trim().into(),
					Ok(_) => SmolStr::new_static("what held it is gone"),
				};
				// typed to and asked no more
				self.asks.0.close();
				if self.log.entries().is_over() {
					// how its program ended stands
					return OK;
				}
				let next = self.log.entries().last_seq() + 1;
				self.log.mirror([PtyEntry {
					seq: next,
					event: PtyEvent::Ended(PtyExit {
						code: None,
						failure: Some(failure.clone()),
					}),
				}]);
				self.world
					.entity(replica)
					.insert(PtySessionState::Ended {
						exit: PtyExit {
							code: None,
							failure: Some(failure),
						},
						ended: Timestamp::now(),
					})
					.await
					.ok();
				OK
			}
		}
	}

	async fn attach(&mut self) -> Result<Detached> {
		let Ok(HolderConnection {
			mut read,
			mut write,
		}) = self.dial.dial(&self.world).await
		else {
			return Detached::HungUp.xok();
		};
		let Some(greeting) = read.next::<HolderGreeting>().await? else {
			return Detached::HungUp.xok();
		};
		greeting.check()?;
		let cursor = self.replica.map(|_| self.log.entries().last_seq());
		write
			.send(&HolderAsk::Attach {
				key: self.held.key,
				caller: self.held.owner.clone(),
				cursor,
				with_log: self.with_log,
			})
			.await?;

		let asks = self.asks.1.clone();
		let asking = async move {
			while let Ok(op) = asks.recv().await {
				if write.send(&op).await.is_err() {
					break;
				}
			}
			// what reads the holder decides how it ended
			core::future::pending::<Result<Detached>>().await
		};
		let telling = async {
			while let Some(told) =
				AsyncSpawner::idle(read.next::<AttachTold>()).await?
			{
				if self.take(told).await? {
					return Detached::Gone.xok();
				}
			}
			Detached::HungUp.xok()
		};
		futures_lite::future::or(telling, asking).await
	}
}

impl ReplicaFeed {
	/// Takes up what the holder told, whether the session is gone.
	async fn take(&mut self, told: AttachTold) -> Result<bool> {
		match told {
			AttachTold::Log { bound } => self.log = PtyLog::new(bound),
			AttachTold::Terminal(terminal) => {
				self.take_terminal(terminal).await?
			}
			AttachTold::Entries(entries) => self.take_entries(entries).await?,
			AttachTold::LeaseLost { take } => {
				if let Some(replica) = self.replica {
					self.world
						.entity(replica)
						.with_world(move |world, replica| {
							Self::lose_lease(world, replica, take)
						})
						.await
						.ok();
				}
			}
			AttachTold::NotEnded { reason } => {
				self.refusals.0.try_send(reason).ok();
			}
			AttachTold::Gone => return true.xok(),
		}
		false.xok()
	}

	/// The session's terminal is now `terminal`, the replica made of it where
	/// there is none.
	async fn take_terminal(&mut self, terminal: HeldTerminal) -> Result {
		let log = self.log.clone();
		if let Some(replica) = self.replica {
			return self
				.world
				.entity(replica)
				.with_world(move |world, replica| {
					Self::restore(world, replica, &log, terminal)
				})
				.await?;
		}
		let held = HeldPtySession {
			key: self.held.key,
			owner: self.held.owner.clone(),
			command: terminal.command.clone(),
			pid: terminal.pid,
			size: terminal.snapshot.size,
			log: log.clone(),
			control: Arc::new(ReplicaControl {
				asks: self.asks.0.clone(),
				refusals: self.refusals.1.clone(),
			}),
		};
		let replica = PtyReplica::new(self.asks.0.clone(), terminal.unseen);
		let typing = Self::type_to(
			self.world.clone(),
			self.dial.clone(),
			self.held.clone(),
		);
		let entity = self
			.world
			.with(move |world: &mut World| -> Result<Entity> {
				// where its terminal stands before it is given one
				log.resume_after(terminal.seq);
				let entity = PtySession::replicate(world, held, typing);
				world.flush();
				world
					.entity_mut(entity)
					.insert((replica, PtyUnseen(terminal.unseen)));
				Self::restore(world, entity, &log, terminal)?;
				entity.xok()
			})
			.await?;
		self.replica = Some(entity);
		self.showing.close();
		OK
	}

	/// The terminal of `replica` is `terminal`, all it had yet to read before
	/// it passed over.
	fn restore(
		world: &mut World,
		replica: Entity,
		log: &PtyLog,
		terminal: HeldTerminal,
	) -> Result {
		log.resume_after(terminal.seq);
		let mut replica = world.get_entity_mut(replica)?;
		if replica.get::<PtySize>() != Some(&terminal.snapshot.size) {
			replica.insert(terminal.snapshot.size);
		}
		if replica.get::<PtySessionState>() != Some(&terminal.state) {
			replica.insert(terminal.state);
		}
		if let Some(mut feed) = replica.get_mut::<TerminalFeed>() {
			feed.clear();
		}
		replica
			.get_mut::<TerminalEmulator>()
			.ok_or_else(|| bevyhow!("a session here has no terminal"))?
			.restore(terminal.snapshot);
		OK
	}

	/// Tells the log what follows, and the session its size and its end. The
	/// holder is read no faster than the terminal here reads.
	async fn take_entries(&self, entries: Vec<PtyEntry>) -> Result {
		let log = &self.log;
		let Some(replica) = self.replica else {
			// what it printed before, its terminal yet to be told
			log.mirror(entries);
			return OK;
		};
		log.paced().await;
		let size = entries.iter().rev().find_map(|entry| match &entry.event {
			PtyEvent::Resized(size) => Some(*size),
			_ => None,
		});
		let exit = entries.iter().find_map(|entry| match &entry.event {
			PtyEvent::Ended(exit) => Some(exit.clone()),
			_ => None,
		});
		log.mirror(entries);
		if size.is_none() && exit.is_none() {
			return OK;
		}
		self.world
			.entity(replica)
			.with(move |mut replica| {
				if let Some(size) = size {
					replica.insert(size);
				}
				if let Some(exit) = exit {
					replica.insert(PtySessionState::Ended {
						exit,
						ended: Timestamp::now(),
					});
				}
			})
			.await
	}

	/// The lease taken `take`th is another runtime's, unless it was taken here
	/// again since.
	fn lose_lease(world: &mut World, replica: Entity, take: u64) {
		let Ok(mut entity) = world.get_entity_mut(replica) else {
			return;
		};
		let holder = entity.get::<LeaseHolder>().map(LeaseHolder::view);
		let Some(mut state) = entity.get_mut::<PtyReplica>() else {
			return;
		};
		if state.takes != take {
			return;
		}
		state.is_leased = false;
		state.offered = None;
		state.is_focused = false;
		if let Some(holder) = holder {
			world.entity_mut(holder).remove::<LeaseHolderOf>();
		}
	}

	/// Passes what is typed to `held`'s program, over a connection of its own
	/// so a program reading nothing holds up no other ask of it.
	fn type_to(
		world: AsyncWorld,
		dial: HolderDial,
		held: HeldSession,
	) -> impl 'static + Send + FnOnce(PtyTyped) -> SendBoxedFuture<()> {
		move |typed: PtyTyped| {
			Box::pin(async move {
				// opened by a write, most replicas being typed nothing, and
				// again by the next one after a connection is lost
				while let Some(first) = AsyncSpawner::idle(typed.next()).await {
					match Self::typing(&world, &dial, &held).await {
						Ok(lines) => {
							AsyncSpawner::idle(Self::pass_on(
								lines, first, &typed,
							))
							.await
							.ok();
						}
						Err(err) => first
							.answer
							.tell(Err(err.to_string().trim().to_string())),
					}
				}
			})
		}
	}

	/// Passes `first` and all `typed` after it over `lines`, each answered as
	/// the holder answers it, none waiting for the last one's answer.
	///
	/// ## Errors
	/// Errors once the holder hangs up, what it had yet to answer told so.
	async fn pass_on(
		lines: HolderConnection,
		first: PtyWrite,
		typed: &PtyTyped,
	) -> Result {
		let HolderConnection {
			mut read,
			mut write,
		} = lines;
		let (sent, unanswered) = async_channel::unbounded();
		let sending = async move {
			let mut next = Some(first);
			while let Some(PtyWrite { bytes, answer }) = next {
				sent.try_send(answer).ok();
				write.send(&TypedLine(bytes)).await?;
				next = typed.next().await;
			}
			OK
		};
		let answering = async move {
			while let Some(answer) = read.next::<HolderAnswer<()>>().await? {
				if let Ok(write) = unanswered.recv().await {
					write.tell(answer);
				}
			}
			bevybail!("the sessions' holder hung up")
		};
		futures_lite::future::try_zip(sending, answering)
			.await
			.map(|((), ())| ())
	}

	/// A connection typing to `held`'s program.
	async fn typing(
		world: &AsyncWorld,
		dial: &HolderDial,
		held: &HeldSession,
	) -> Result<HolderConnection> {
		let mut lines = dial.dial(world).await?;
		lines
			.read
			.next::<HolderGreeting>()
			.await?
			.ok_or_else(|| bevyhow!("the sessions' holder hung up"))?
			.check()?;
		lines
			.write
			.send(&HolderAsk::Type {
				key: held.key,
				caller: held.owner.clone(),
			})
			.await?;
		lines.xok()
	}
}

/// System: the holder is told as the lease of each replica, the size its
/// holder has room for, its focus and what has been seen change here.
pub(super) fn tell_holder(
	mut replicas: Query<(
		&mut PtyReplica,
		&PtyUnseen,
		Option<&LeaseHolder>,
		Option<&OfferedSize>,
	)>,
	focused: Query<(), With<Focus>>,
) -> Result {
	for (mut replica, unseen, holder, offered) in replicas.iter_mut() {
		let is_leased = holder.is_some();
		if is_leased != replica.is_leased {
			replica.is_leased = is_leased;
			replica.offered = None;
			replica.is_focused = false;
			match is_leased {
				true => {
					replica.takes += 1;
					replica.ask(AttachedOp::TakeLease {
						take: replica.takes,
					});
				}
				false => replica.ask(AttachedOp::GiveUpLease),
			}
		}
		if is_leased {
			let offered = offered.map(OfferedSize::pty_size).transpose()?;
			if let Some(size) = offered
				&& replica.offered != Some(size)
			{
				replica.offered = Some(size);
				replica.ask(AttachedOp::Offer(size));
			}
			let is_focused =
				holder.is_some_and(|holder| focused.contains(holder.view()));
			if is_focused != replica.is_focused {
				replica.is_focused = is_focused;
				replica.ask(AttachedOp::Focused(is_focused));
			}
		}
		if **unseen > replica.seen {
			replica.seen = **unseen;
			replica.ask(AttachedOp::Seen { row: replica.seen });
		}
	}
	OK
}
