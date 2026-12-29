//! [`PtyReplica`]: a session a holder holds, as this runtime shows it.
use super::holder_connection::*;
use super::holder_messages::*;
use crate::prelude::*;
use crate::pty_view::pty_terminal::PtyUnseen;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::Mutex;

/// On a [`PtySession`] another process holds: what this runtime last asked of
/// it there, each told again only as it changes.
///
/// The session's log and terminal are fed from the holder's, so a view reads
/// the same components it does on a session held here, and finds no
/// difference between them.
#[derive(Component)]
pub struct PtyReplica {
	asks: Sender<ReplicaAsk>,
	/// The lease as the holder was last asked for it.
	is_leased: bool,
	/// Whether it had the lease when its connection was cut.
	resumes: bool,
	/// How many times this runtime took the lease.
	takes: u64,
	offered: Option<PtySize>,
	is_focused: bool,
	seen: u64,
}

/// On a [`PtyReplica`] whose connection was cut, until another is told of it:
/// what it shows is how things stood then, and what is typed waits.
///
/// Each view of it carries [`View::CUT_OFF`] meanwhile, whoever is at one being
/// told as the connection goes.
#[derive(Debug, Default, Clone, Component)]
pub struct PtyReplicaCut;

impl PtyReplicaCut {
	/// Observer: the views of a replica cut off say so.
	pub(super) fn tell_cut(
		ev: On<Insert<PtyReplicaCut>>,
		views: Query<&SubjectRefs>,
		surfaces: SurfaceQuery,
		mut commands: Commands,
	) {
		for view in views.get(ev.entity).into_iter().flat_map(SubjectRefs::iter)
		{
			ElementStateMap::queue_set(
				&mut commands.entity(view),
				View::CUT_OFF,
				true,
			);
			if let Some(surface) = surfaces.surface_of(view) {
				Toast::show(
					&mut commands,
					surface,
					"Connection lost, trying again",
				);
			}
		}
	}

	/// Observer: the views of a replica connected again say nothing of it.
	pub(super) fn tell_connected(
		ev: On<Remove<PtyReplicaCut>>,
		views: Query<&SubjectRefs>,
		mut commands: Commands,
	) {
		for view in views.get(ev.entity).into_iter().flat_map(SubjectRefs::iter)
		{
			ElementStateMap::queue_set(
				&mut commands.entity(view),
				View::CUT_OFF,
				false,
			);
		}
	}

	/// Observer: a view shown a subject says whether it is cut off.
	pub(super) fn tell_shown(
		ev: On<Insert<SubjectRef>>,
		views: Query<&SubjectRef>,
		cut: Query<(), With<PtyReplicaCut>>,
		mut commands: Commands,
	) {
		if let Ok(subject) = views.get(ev.entity) {
			ElementStateMap::queue_set(
				&mut commands.entity(ev.entity),
				View::CUT_OFF,
				cut.contains(subject.subject()),
			);
		}
	}
}

/// What a replica passes on to the holder.
enum ReplicaAsk {
	/// Said, a connection cut meanwhile told how things then stand instead.
	Say(AttachedOp),
	/// Asked again until it is answered.
	Await(AttachedAsk, PtyAnswer),
}

impl PtyReplica {
	fn new(asks: Sender<ReplicaAsk>, seen: u64) -> Self {
		Self {
			asks,
			is_leased: false,
			resumes: false,
			takes: 0,
			offered: None,
			is_focused: false,
			seen,
		}
	}

	/// Whether its session is lost: the holder went without a word, and what
	/// it last showed is all there is.
	pub fn is_lost(&self) -> bool { self.asks.is_closed() }

	/// Says `op` to the holder, in the order said.
	fn say(&self, op: AttachedOp) {
		// closed only once there is nobody to say it to
		self.asks.try_send(ReplicaAsk::Say(op)).ok();
	}

	/// A holder knows nothing of this yet, over a connection just opened.
	fn begin_again(&mut self) {
		self.resumes = self.is_leased;
		self.is_leased = false;
		self.offered = None;
		self.is_focused = false;
		self.seen = 0;
	}

	/// System: lets go of each lost replica as long after as a session whose
	/// program exited is kept ([`PtySession::KEPT`]).
	pub(super) fn forget_lost(
		replicas: Populated<(Entity, &PtyReplica, &PtySessionState)>,
		mut commands: Commands,
	) {
		let before = Timestamp::now() - PtySession::KEPT;
		for (entity, ..) in replicas.iter().filter(|(_, replica, state)| {
			replica.is_lost()
				&& matches!(state, PtySessionState::Ended { ended, .. } if *ended < before)
		}) {
			commands.entity(entity).try_despawn();
		}
	}
}

/// Passes on what a [`PtySession`] is asked of its size and its end.
struct ReplicaControl {
	asks: Sender<ReplicaAsk>,
}

impl PtyControl for ReplicaControl {
	fn resize(&self, size: PtySize, answer: PtyAnswer) -> Result {
		self.asks
			.try_send(ReplicaAsk::Await(AttachedAsk::Resize(size), answer))
			.map_err(|_| bevyhow!("the PTY session is gone"))
	}

	fn end(&self) -> SendBoxedFuture<Result> {
		let (answer, answered) = PtyAnswer::awaited();
		let asked = self
			.asks
			.try_send(ReplicaAsk::Await(AttachedAsk::End, answer));
		Box::pin(async move {
			match asked {
				Ok(()) => answered.await,
				// gone already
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
	HungUp {
		/// Whether the holder told anything of the session first.
		was_told: bool,
	},
}

/// What is asked of the holder and not answered yet, by number.
type Unanswered = Arc<Mutex<BTreeMap<u64, (AttachedAsk, PtyAnswer)>>>;

/// A replica being kept, by the task following its session.
pub struct ReplicaFeed {
	world: AsyncWorld,
	dial: HolderDial,
	held: HeldPtySession,
	/// Names it to the holder over each connection.
	id: Tid,
	/// The replica once the holder has told of its terminal.
	replica: Option<Entity>,
	/// Its log.
	log: PtyLog,
	/// Whether it is told what the holder's log keeps from before.
	with_log: bool,
	asks: (Sender<ReplicaAsk>, Receiver<ReplicaAsk>),
	unanswered: Unanswered,
	/// Closed once the replica is here.
	showing: Sender<()>,
	/// Closed with it.
	shown: Receiver<()>,
}

impl ReplicaFeed {
	/// What keeps a replica of `held` in `world`, told of it over what `dial`
	/// opens.
	pub fn new(
		world: AsyncWorld,
		dial: HolderDial,
		held: HeldPtySession,
	) -> Self {
		let (showing, shown) = async_channel::bounded(1);
		Self {
			world,
			dial,
			held,
			id: Tid::now(),
			replica: None,
			log: PtyLog::new(PtyLog::DEFAULT_BOUND),
			with_log: false,
			asks: async_channel::unbounded(),
			unanswered: default(),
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

	/// Keeps the replica until the session is gone, each connection cut
	/// followed by the next from where it was.
	///
	/// Where the holder goes without a word the replica says its session is
	/// lost, and stays a while for its owner to read what it last showed.
	///
	/// ## Errors
	/// Errors where the holder tells of no such session.
	pub async fn follow(mut self) -> Result {
		let told = loop {
			match self.attach().await {
				Ok(Detached::HungUp { was_told: true }) => {}
				Ok(Detached::HungUp { was_told: false })
					if self.dial.redials() =>
				{
					AsyncSpawner::idle(time_ext::sleep(HolderDial::REDIAL))
						.await;
				}
				told => break told,
			}
			// said for as long as nobody answers
			if let Some(replica) = self.replica {
				self.world.entity(replica).insert(PtyReplicaCut).await.ok();
			}
		};
		// typed to and asked no more, whatever was asked over with it
		self.asks.0.close();
		while let Ok(ask) = self.asks.1.try_recv() {
			if let ReplicaAsk::Await(what, answer) = ask {
				Self::settle(what, answer);
			}
		}
		let unanswered = core::mem::take(&mut *self.unanswered());
		for (what, answer) in unanswered.into_values() {
			Self::settle(what, answer);
		}
		let Some(replica) = self.replica else {
			return told.map(|_| ());
		};
		let failure = match told {
			Ok(Detached::Gone) => {
				self.world.entity(replica).despawn().await.ok();
				return OK;
			}
			Ok(Detached::HungUp { .. }) => {
				SmolStr::new_static("what held it is gone")
			}
			Err(err) => err.to_string().trim().into(),
		};
		if self.log.entries().is_over() {
			// how its program ended stands
			return OK;
		}
		let exit = PtyExit {
			code: None,
			failure: Some(failure),
		};
		self.log.mirror([PtyEntry {
			seq: self.log.entries().last_seq() + 1,
			event: PtyEvent::Ended(exit.clone()),
		}]);
		self.world
			.entity(replica)
			.with(move |mut replica| {
				replica.remove::<PtyReplicaCut>().insert(
					PtySessionState::Ended {
						exit,
						ended: Timestamp::now(),
					},
				);
			})
			.await
			.ok();
		OK
	}

	/// Tells whoever asked `what` how it stands with the session gone.
	fn settle(what: AttachedAsk, answer: PtyAnswer) {
		answer.tell(match what {
			AttachedAsk::End => Ok(()),
			AttachedAsk::Resize(_) => Err("the PTY session is gone".into()),
		});
	}

	fn unanswered(
		&self,
	) -> std::sync::MutexGuard<'_, BTreeMap<u64, (AttachedAsk, PtyAnswer)>> {
		self.unanswered
			.lock()
			.unwrap_or_else(|err| err.into_inner())
	}

	/// Follows the session over one connection.
	async fn attach(&mut self) -> Result<Detached> {
		let ask = HolderAsk::Attach {
			key: self.held.key,
			caller: self.held.owner.clone(),
			replica: self.id,
			cursor: self.replica.map(|_| self.log.entries().last_seq()),
			with_log: self.with_log && self.replica.is_none(),
		};
		let mut was_told = false;
		let Some(HolderConnection {
			mut read,
			mut write,
		}) = self.dial.ask(&self.world, &ask).await?
		else {
			return Detached::HungUp { was_told }.xok();
		};
		if let Some(replica) = self.replica {
			self.world
				.entity(replica)
				.get_mut::<PtyReplica, _>(|mut replica| replica.begin_again())
				.await?;
		}
		let asks = self.asks.1.clone();
		let unanswered = self.unanswered.clone();
		let asking = async move {
			let lock =
				|| unanswered.lock().unwrap_or_else(|err| err.into_inner());
			let again = lock()
				.iter()
				.map(|(ask, (what, _))| (*ask, what.clone()))
				.collect::<Vec<_>>();
			for (ask, what) in again {
				if write.send(&AttachedOp::Ask { ask, what }).await.is_err() {
					break;
				}
			}
			while let Ok(ask) = asks.recv().await {
				let op = match ask {
					ReplicaAsk::Say(op) => op,
					ReplicaAsk::Await(what, answer) => {
						let mut unanswered = lock();
						let ask = unanswered
							.last_key_value()
							.map(|(ask, _)| ask + 1)
							.unwrap_or_default();
						unanswered.insert(ask, (what.clone(), answer));
						AttachedOp::Ask { ask, what }
					}
				};
				if write.send(&op).await.is_err() {
					break;
				}
			}
			// what reads the holder decides how it ended
			core::future::pending::<Result<bool>>().await
		};
		let telling = async {
			while let Some(told) =
				AsyncSpawner::idle(read.next::<AttachedEvent>()).await?
			{
				if !was_told && let Some(replica) = self.replica {
					self.world
						.entity(replica)
						.with(|mut replica| {
							replica.remove::<PtyReplicaCut>();
						})
						.await
						.ok();
				}
				was_told = true;
				if self.take(told).await? {
					return true.xok();
				}
			}
			false.xok()
		};
		match futures_lite::future::or(telling, asking).await? {
			true => Detached::Gone,
			false => Detached::HungUp { was_told },
		}
		.xok()
	}
}

impl ReplicaFeed {
	/// Takes up what the holder told, whether the session is gone.
	async fn take(&mut self, told: AttachedEvent) -> Result<bool> {
		match told {
			AttachedEvent::Log { bound } => self.log = PtyLog::new(bound),
			AttachedEvent::Terminal(terminal) => {
				self.take_terminal(terminal).await?
			}
			AttachedEvent::Entries(entries) => {
				self.take_entries(entries).await?
			}
			AttachedEvent::LeaseLost { take } => {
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
			AttachedEvent::LeaseElsewhere(is_elsewhere) => {
				if let Some(replica) = self.replica {
					self.world
						.entity(replica)
						.with(move |mut replica| {
							Self::show_lease(&mut replica, is_elsewhere)
						})
						.await
						.ok();
				}
			}
			AttachedEvent::Answered { ask, answer } => {
				let asked = self.unanswered().remove(&ask);
				if let Some((_, asker)) = asked {
					asker.tell(answer);
				}
			}
			AttachedEvent::Gone => return true.xok(),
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
		let held = PtyReplicaParts {
			key: self.held.key,
			owner: self.held.owner.clone(),
			command: terminal.command.clone(),
			pid: terminal.pid,
			size: terminal.snapshot.size,
			log: log.clone(),
			control: Arc::new(ReplicaControl {
				asks: self.asks.0.clone(),
			}),
		};
		let replica = PtyReplica::new(self.asks.0.clone(), terminal.unseen);
		let typing = Self::type_to(
			self.world.clone(),
			self.dial.clone(),
			self.held.clone(),
			self.id,
		);
		let entity = self
			.world
			.with(move |world: &mut World| -> Result<Entity> {
				// where its terminal stands before it is given one
				log.take_through(terminal.seq);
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
		log.take_through(terminal.seq);
		let mut replica = world.get_entity_mut(replica)?;
		if replica
			.get::<TerminalEmulator>()
			.map(|emulator| emulator.size().x)
			!= Some(terminal.snapshot.size.cols().into())
		{
			// what was seen of it is numbered as another width had it
			if let Some(mut replica) = replica.get_mut::<PtyReplica>() {
				replica.seen = terminal.unseen;
			}
			replica.insert(PtyUnseen(terminal.unseen));
		}
		if replica.get::<PtySize>() != Some(&terminal.snapshot.size) {
			replica.insert(terminal.snapshot.size);
		}
		if replica.get::<PtySessionState>() != Some(&terminal.state) {
			replica.insert(terminal.state);
		}
		if let Some(mut feed) = replica.get_mut::<TerminalFeed>() {
			feed.clear();
		}
		Self::show_lease(&mut replica, terminal.is_leased_elsewhere);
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

	/// Whether another runtime's view holds the lease of `replica`.
	fn show_lease(replica: &mut EntityWorldMut, is_elsewhere: bool) {
		match is_elsewhere {
			true => replica.insert(LeaseElsewhere),
			false => replica.remove::<LeaseElsewhere>(),
		};
	}

	/// The lease taken `take`th is another runtime's, unless it was taken here
	/// again since.
	fn lose_lease(world: &mut World, replica: Entity, take: u64) {
		let Ok(mut entity) = world.get_entity_mut(replica) else {
			return;
		};
		let lease_view = entity.get::<LeaseHolder>().map(LeaseHolder::view);
		let Some(mut state) = entity.get_mut::<PtyReplica>() else {
			return;
		};
		if state.takes != take {
			return;
		}
		state.is_leased = false;
		state.offered = None;
		state.is_focused = false;
		if let Some(view) = lease_view {
			world.entity_mut(view).remove::<LeaseHolderOf>();
		}
	}

	/// Passes what is typed to `held`'s program, over a connection of its own
	/// so a program reading nothing holds up no other ask of it.
	fn type_to(
		world: AsyncWorld,
		dial: HolderDial,
		held: HeldPtySession,
		replica: Tid,
	) -> impl 'static + Send + FnOnce(PtyWriteReceiver) -> SendBoxedFuture<()>
	{
		let ask = HolderAsk::Write {
			key: held.key,
			caller: held.owner,
			replica: Some(replica),
		};
		move |typed: PtyWriteReceiver| {
			Box::pin(async move {
				// opened by a write, most replicas being typed nothing, and
				// again by the next one after a connection is lost
				while let Some(first) = AsyncSpawner::idle(typed.next()).await {
					match dial.ask(&world, &ask).await {
						Ok(Some(lines)) => {
							AsyncSpawner::idle(Self::pass_on(
								lines, first, &typed,
							))
							.await
						}
						Ok(None) => first.answer.tell(Err(
							"what holds the PTY session is gone".into(),
						)),
						Err(err) => first
							.answer
							.tell(Err(err.to_string().trim().to_string())),
					}
				}
			})
		}
	}

	/// Passes `first` and all `typed` after it over `lines` until either end is
	/// gone, each answered as the holder answers it, none waiting for the last
	/// one's answer.
	async fn pass_on(
		lines: HolderConnection,
		first: PtyWrite,
		typed: &PtyWriteReceiver,
	) {
		let HolderConnection {
			mut read,
			mut write,
		} = lines;
		// each line's, one typed in several answered by its last
		let (sent, unanswered) =
			async_channel::unbounded::<Option<PtyAnswer>>();
		let cut_off = unanswered.clone();
		let sending = async move {
			let mut next = Some(first);
			while let Some(PtyWrite { bytes, answer }) = next {
				let mut rest = bytes;
				while rest.len() > WrittenBytes::MOST {
					sent.try_send(None).ok();
					write
						.send(&WrittenBytes(rest.split_to(WrittenBytes::MOST)))
						.await?;
				}
				sent.try_send(Some(answer)).ok();
				write.send(&WrittenBytes(rest)).await?;
				next = typed.next().await;
			}
			OK
		};
		let answering = async move {
			// why part of the write being answered was not typed
			let mut refused = None;
			while let Some(typed) = read.next::<HolderAnswer<()>>().await? {
				refused = refused.or(typed.err());
				if let Ok(Some(write)) = unanswered.recv().await {
					write.tell(refused.take().map(Err).unwrap_or(Ok(())));
				}
			}
			bevybail!("the PTY sessions' holder hung up")
		};
		let ended = futures_lite::future::try_zip(sending, answering).await;
		let reason = match ended {
			Ok(((), ())) => String::new(),
			Err(err) => err.to_string(),
		};
		// typed over again they might be typed twice, so whoever typed them is
		// told instead
		while let Ok(answer) = cut_off.try_recv() {
			let Some(answer) = answer else { continue };
			answer.tell(Err(format!(
				"{}, so whether it was typed is not known",
				reason.trim()
			)));
		}
	}
}

/// Observer: what the holder was told was seen is told again as a new width
/// numbers it, the holder passing over what another width numbered.
pub(super) fn tell_rewrapped_rows(
	ev: On<TerminalRewrapped>,
	mut replicas: Query<&mut PtyReplica>,
) {
	if let Ok(mut replica) = replicas.get_mut(ev.entity) {
		replica.seen = 0;
	}
}

/// System: the holder is told as the lease of each replica, the size the view
/// with it has room for, that view's focus and what has been seen change here.
pub(super) fn tell_holder(
	mut replicas: Query<(
		&mut PtyReplica,
		&PtyUnseen,
		&TerminalEmulator,
		Option<&LeaseHolder>,
		Option<&OfferedSize>,
	)>,
	focused: Query<(), With<Focus>>,
) -> Result {
	for (mut replica, unseen, emulator, lease, offered) in replicas.iter_mut() {
		let is_leased = lease.is_some();
		if is_leased != replica.is_leased {
			replica.is_leased = is_leased;
			replica.offered = None;
			replica.is_focused = false;
			match is_leased {
				true => {
					replica.takes += 1;
					replica.say(AttachedOp::TakeLease {
						take: replica.takes,
						resumes: replica.resumes,
					});
				}
				false => replica.say(AttachedOp::GiveUpLease),
			}
		}
		replica.resumes = false;
		if let Some(lease) = lease {
			let offered = offered.map(OfferedSize::pty_size).transpose()?;
			if let Some(size) = offered
				&& replica.offered != Some(size)
			{
				replica.offered = Some(size);
				replica.say(AttachedOp::Offer(size));
			}
			let is_focused = focused.contains(lease.view());
			if is_focused != replica.is_focused {
				replica.is_focused = is_focused;
				replica.say(AttachedOp::SetFocus(is_focused));
			}
		}
		if **unseen > replica.seen {
			replica.seen = **unseen;
			replica.say(AttachedOp::MarkSeen {
				row: replica.seen,
				cols: emulator.size().x,
			});
		}
	}
	OK
}
