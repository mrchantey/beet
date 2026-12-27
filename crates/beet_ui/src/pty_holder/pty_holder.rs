//! [`PtyHolder`], the runtime holding a person's PTY sessions for their
//! others.
use super::holder_connection::*;
use super::holder_messages::*;
use crate::prelude::*;
use crate::pty_view::pty_terminal::PtyUnseen;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Holds PTY sessions for the other runtimes of its person, reached at a unix
/// socket whose file admits them alone.
///
/// A runtime reaching it vouches for the [`Caller`] it asks as, having proved
/// it, and each ask is checked against its session's owner all the same.
///
/// A beet binary started with `--server=holder` is one, loading no entry
/// ([`from_launch`](Self::from_launch)), and runs until it is stopped, as a
/// service of the machine's does. One a [`PtyHolderLink`] starts, where a session
/// is opened and there is none, is told `--until-unused`: it stops once it holds
/// no session, one whose program exited held a while yet ([`PtySession::KEPT`])
/// unless its owner ends it, or where none was opened within
/// [`UNUSED`](Self::UNUSED), its socket's file going with it.
///
/// ```ini
/// # a user unit keeping one, `~/.config/systemd/user/beet-holder.service`
/// [Service]
/// ExecStart=%h/.cargo/bin/beet --server=holder
/// ```
#[derive(Debug, Clone, Component)]
#[component(immutable)]
pub struct PtyHolder {
	/// Where it listens.
	pub socket: AbsPath,
	/// Whether it stops once it holds nothing.
	pub until_unused: bool,
}

/// Of the holder in a world: the runtimes being told of its sessions, and
/// what keeps it from stopping.
#[derive(Default, Resource)]
pub(super) struct HolderState {
	/// Each is sent to where the sessions held may have changed.
	watching: Vec<Sender<()>>,
	/// Whether it stops once it holds nothing.
	until_unused: bool,
	/// Whether the socket is its own.
	is_listening: bool,
	/// How many runtimes are connected, each with something it may have yet to
	/// be told.
	connections: usize,
	/// How many asks it may not stop before answering, ie a session starting.
	busy: usize,
	/// Whether it may yet be asked for its first session.
	awaits_first: bool,
	/// Since when it has held nothing and not been busy.
	idle: Option<Instant>,
}

/// On a view of a session standing for one runtime's attachment to it: the
/// lease and focus of that runtime's own view are this one's here.
#[derive(Component)]
pub(super) struct AttachedView {
	told: Sender<AttachedEvent>,
	/// What names the replica it stands for.
	replica: Tid,
	/// Whether it was told that another's view holds the lease, `None` for not
	/// told yet.
	is_lease_elsewhere: Option<bool>,
	/// The number of its last take of the lease, `None` while it has given it
	/// up or lost it.
	take: Option<u64>,
	/// Whether it is to be told the terminal as it next stands.
	wants_terminal: Option<Sender<HeldTerminal>>,
}

impl PtyHolder {
	/// The name a runtime is one by, `--server=holder`.
	pub const SERVER: &'static str = "holder";
	/// The flag of one that stops once it holds nothing.
	pub const UNTIL_UNUSED: &'static str = "until-unused";
	/// The param naming where one listens, its person's own place
	/// ([`PtyHolderLink::socket`]) unless given.
	pub const SOCKET: &'static str = "socket";
	/// How long one that has yet to be asked for a session waits to be.
	pub const UNUSED: Duration = Duration::from_secs(30);
	/// How long one with nothing left to hold waits for the runtimes connected
	/// to be told so.
	const LAST_WORDS: Duration = Duration::from_secs(1);
	/// How long one starting waits for another that is stopping.
	const HANDOVER: Duration = Duration::from_secs(5);
	/// How long after failing to let a runtime in it lets in the next.
	const REFUSED: Duration = Duration::from_secs(1);

	/// The holder this process was started as, `None` where it was started as
	/// anything else.
	///
	/// ## Errors
	/// Errors where this person has no place for its socket
	/// ([`PtyHolderLink::socket`]).
	pub fn from_launch(launch: &BootstrapConfig) -> Result<Option<Self>> {
		let is_one = launch
			.server
			.as_ref()
			.is_some_and(|server| server.is_only(Self::SERVER));
		if !is_one {
			return None.xok();
		}
		let params = CliArgs::parse_env().params;
		Self {
			socket: match params.get(Self::SOCKET) {
				Some(socket) => AbsPath::new(socket)?,
				None => PtyHolderLink::socket()?,
			},
			until_unused: params.contains(Self::UNTIL_UNUSED),
		}
		.xsome()
		.xok()
	}

	/// Observer: a holder listens as it is spawned, the runtime stopping where
	/// it cannot.
	pub(super) fn listen(
		ev: On<Insert<PtyHolder>>,
		holders: Query<&PtyHolder>,
		mut commands: Commands,
	) {
		let Ok(holder) = holders.get(ev.entity).cloned() else {
			return;
		};
		commands.insert_resource(HolderState {
			until_unused: holder.until_unused,
			awaits_first: true,
			..default()
		});
		commands.entity(ev.entity).queue_async(async move |entity| {
			if let Err(err) = holder.serve(entity.world()).await {
				error!("the PTY sessions' holder stopped: {err}");
				entity.world().write_message(AppExit::error()).await;
			}
			OK
		});
	}

	async fn serve(&self, world: &AsyncWorld) -> Result {
		if let Some(folder) = self.socket.parent() {
			fs_ext::create_dir_private(folder)?;
		}
		let Some(_lock) = self.lock().await? else {
			// whoever started this one is served by the other
			world.write_message(AppExit::Success).await;
			return OK;
		};
		let listener =
			AsyncIoListener::bind(StreamAddr::unix(self.socket.as_str()))?;
		fs_ext::set_private(&self.socket)?;
		world
			.with(|world: &mut World| {
				world.resource_mut::<HolderState>().is_listening = true;
			})
			.await;
		loop {
			let stream = match listener.accept().await {
				Ok(stream) => stream,
				Err(err) => {
					// ie no descriptor left, which ends no session
					warn!("the PTY sessions' holder let nobody in: {err}");
					time_ext::sleep(Self::REFUSED).await;
					continue;
				}
			};
			world
				.run_async(async move |world| {
					Self::with_state(&world, |state| state.connections += 1)
						.await;
					let (lines, carrier) = HolderConnection::pair();
					let (answered, ()) = futures_lite::future::zip(
						Self::answer(world.clone(), lines),
						carrier.carry(stream),
					)
					.await;
					Self::with_state(&world, |state| state.connections -= 1)
						.await;
					if let Err(err) = answered {
						// ie a runtime killed as it was being told something
						debug!(
							"a runtime left the PTY sessions' holder: {err}"
						);
					}
				})
				.await;
		}
	}

	/// The one hold there is of its socket, taken before the file is looked at
	/// so two starting at once never take it from each other. `None` where one
	/// started to be used is not needed, another answering there.
	async fn lock(&self) -> Result<Option<fs_ext::FileLock>> {
		let path = format!("{}.lock", self.socket);
		let deadline = Instant::now() + Self::HANDOVER;
		loop {
			if let Some(lock) = fs_ext::try_lock_file(&path)? {
				return Some(lock).xok();
			}
			if self.until_unused
				&& AsyncIoStream::connect(StreamAddr::unix(
					self.socket.as_str(),
				))
				.await
				.is_ok()
			{
				return None.xok();
			}
			if Instant::now() > deadline {
				bevybail!("another holds the PTY sessions at {}", self.socket);
			}
			time_ext::sleep(Duration::from_millis(50)).await;
		}
	}

	/// Does `func` to what keeps it from stopping.
	async fn with_state(
		world: &AsyncWorld,
		func: impl 'static + Send + FnOnce(&mut HolderState),
	) {
		world
			.with(move |world: &mut World| {
				func(&mut world.resource_mut::<HolderState>())
			})
			.await
	}

	/// Does what the runtime at the other end of `lines` asks.
	pub(super) async fn answer(
		world: AsyncWorld,
		mut lines: HolderConnection,
	) -> Result {
		let greeting = world.with(Self::greeting).await;
		lines.write.send(&greeting).await?;
		match lines.read.next::<HolderAsk>().await? {
			None => OK,
			Some(HolderAsk::EndAll) => {
				lines.write.send(&Self::end_all(&world).await).await
			}
			Some(HolderAsk::Watch) => Self::watch(world, lines).await,
			Some(HolderAsk::Open(launch)) => {
				Self::with_state(&world, |state| state.busy += 1).await;
				let opened = launch.open(&world).await;
				Self::with_state(&world, |state| state.busy -= 1).await;
				let answer: HolderAnswer<PtySessionKey> =
					opened.map_err(|err| err.to_string().trim().to_string());
				lines.write.send(&answer).await?;
				OK
			}
			Some(HolderAsk::Attach {
				key,
				caller,
				replica,
				cursor,
				with_log,
			}) => {
				Self::attach(
					world, lines, key, caller, replica, cursor, with_log,
				)
				.await
			}
			Some(HolderAsk::Write { key, caller }) => {
				let session = Self::owned(&world, key, caller).await?;
				let session = world.entity(session);
				while let Some(WrittenBytes(bytes)) = lines.read.next().await? {
					// the socket fills behind a program reading nothing, and
					// whoever types waits
					let typed: HolderAnswer<()> =
						PtySession::write(&session, bytes)
							.await
							.map_err(|err| err.to_string().trim().to_string());
					lines.write.send(&typed).await?;
				}
				OK
			}
		}
	}

	/// Ends every session held, and the holder with them where it was started
	/// for them alone.
	async fn end_all(world: &AsyncWorld) -> HolderAnswer<EndedAll> {
		Self::with_state(world, |state| state.busy += 1).await;
		let ended = PtySession::end_all(world).await;
		let stops = world
			.with(|world: &mut World| {
				let mut state = world.resource_mut::<HolderState>();
				state.busy -= 1;
				state.awaits_first = false;
				state.until_unused
			})
			.await;
		ended
			.map(|()| EndedAll { stops })
			.map_err(|err| err.to_string().trim().to_string())
	}

	fn greeting(world: &mut World) -> HolderGreeting {
		let mut sessions = world
			.query_filtered::<(
				&PtySessionKey,
				&PtySessionOwner,
				&PtySessionProcess,
			), With<PtySession>>()
			.iter(world)
			.map(|(key, owner, process)| {
				(**key, GreetedPtySession {
					key: key.to_string().into(),
					owner: owner.to_string().into(),
					command: process.command().clone(),
				})
			})
			.collect::<Vec<_>>();
		sessions.sort_by_key(|(key, _)| *key);
		HolderGreeting {
			version: HolderGreeting::VERSION,
			sessions: sessions
				.into_iter()
				.map(|(_, session)| session)
				.collect(),
		}
	}

	async fn owned(
		world: &AsyncWorld,
		key: PtySessionKey,
		caller: Caller,
	) -> Result<Entity> {
		world
			.with(move |world: &mut World| {
				world.with_state::<PtySessionQuery, _>(|sessions| {
					sessions.owned(&caller, key)
				})
			})
			.await
	}

	/// Tells of the sessions held now and at each change, until the other end
	/// hangs up.
	async fn watch(world: AsyncWorld, lines: HolderConnection) -> Result {
		let HolderConnection {
			mut read,
			mut write,
		} = lines;
		// one waiting tells of every change until it is taken
		let (changed, changes) = async_channel::bounded(1);
		world
			.with(move |world: &mut World| {
				world.resource_mut::<HolderState>().watching.push(changed);
			})
			.await;
		let telling = async {
			let mut last = None;
			loop {
				let held = world
					.with(|world: &mut World| {
						let mut held = world
							.query_filtered::<(&PtySessionKey, &PtySessionOwner), With<PtySession>>(
							)
							.iter(world)
							.map(|(key, owner)| HeldPtySession {
								key: *key,
								owner: (**owner).clone(),
							})
							.collect::<Vec<_>>();
						held.sort_by_key(|session| *session.key);
						held
					})
					.await;
				if last.as_ref() != Some(&held) {
					write.send(&held).await?;
					last = Some(held);
				}
				if changes.recv().await.is_err() {
					return OK;
				}
			}
		};
		let hung_up = async {
			// it says nothing more, so this is its end
			while read.next::<Value>().await?.is_some() {}
			OK
		};
		futures_lite::future::or(telling, hung_up).await
	}
}

impl PtyHolder {
	/// Tells `lines` of the session at `key` from `cursor` on, and does what
	/// it asks of it, until either is gone.
	async fn attach(
		world: AsyncWorld,
		lines: HolderConnection,
		key: PtySessionKey,
		caller: Caller,
		replica: Tid,
		cursor: Option<u64>,
		with_log: bool,
	) -> Result {
		let HolderConnection {
			mut read,
			mut write,
		} = lines;
		let Ok(session) = Self::owned(&world, key, caller.clone()).await else {
			// one of another's is one that never was
			write.send(&AttachedEvent::Gone).await?;
			return OK;
		};
		let (told, telling) = async_channel::unbounded();
		// a surface of its own, with whoever the runtime vouches for at it
		let (surface, view) = world
			.with(move |world: &mut World| {
				Self::detach(world, session, replica);
				let surface = world
					.spawn((
						SurfaceCaller(caller),
						SurfaceRef::self_referential(),
					))
					.id();
				let view = world
					.spawn((
						ChildOf(surface),
						View::new(Rkey::from(*key)),
						AttachedView {
							told,
							replica,
							is_lease_elsewhere: None,
							take: None,
							wants_terminal: None,
						},
					))
					.id();
				(surface, view)
			})
			.await;

		let asked = async {
			while let Some(op) = read.next::<AttachedOp>().await? {
				Self::act(&world, session, view, op).await?;
			}
			OK
		};
		let telling = Self::tell(
			&world, session, view, cursor, with_log, telling, &mut write,
		);
		let ended = futures_lite::future::or(telling, asked).await;
		// its lease goes with it
		world.entity(surface).despawn().await.ok();
		ended
	}

	/// Lets go of the attachment `replica` has to `session` over a connection
	/// since cut, whose end may not have been read here yet.
	fn detach(world: &mut World, session: Entity, replica: Tid) {
		let surfaces = world
			.query::<(&AttachedView, &SubjectRef, &ChildOf)>()
			.iter(world)
			.filter(|(view, subject, _)| {
				view.replica == replica && subject.subject() == session
			})
			.map(|(.., surface)| surface.parent())
			.collect::<Vec<_>>();
		for surface in surfaces {
			world.entity_mut(surface).despawn();
		}
	}

	/// Sends what follows `cursor`, a terminal first where there is none or
	/// the entries after it are no longer kept.
	async fn tell(
		world: &AsyncWorld,
		session: Entity,
		view: Entity,
		mut cursor: Option<u64>,
		mut with_log: bool,
		telling: Receiver<AttachedEvent>,
		write: &mut HolderWriter,
	) -> Result {
		let Ok(log) = world.entity(session).get_cloned::<PtyLog>().await else {
			return write.send(&AttachedEvent::Gone).await;
		};
		'terminal: loop {
			let seq = match cursor.take() {
				Some(seq) => seq,
				None => {
					let (wants, terminal) = async_channel::bounded(1);
					world
						.entity(view)
						.with(move |mut view| {
							if let Some(mut view) =
								view.get_mut::<AttachedView>()
							{
								view.wants_terminal = Some(wants);
							}
						})
						.await?;
					// closed unanswered where the session went meanwhile
					let Ok(terminal) = terminal.recv().await else {
						return write.send(&AttachedEvent::Gone).await;
					};
					let seq = terminal.seq;
					if core::mem::take(&mut with_log) {
						Self::tell_log(&log, seq, write).await?;
					}
					write.send(&AttachedEvent::Terminal(terminal)).await?;
					seq
				}
			};
			let mut reader = log.subscribe(Some(seq));
			let mut is_over = false;
			loop {
				enum Next {
					Read(Option<LogRead<PtyEntry>>),
					Told(Option<AttachedEvent>),
				}
				let told = async {
					Next::Told(telling.recv().await.ok()).xok::<BevyError>()
				};
				let next = match is_over {
					true => told.await?,
					false => {
						let read =
							async { Next::Read(reader.next().await?).xok() };
						futures_lite::future::or(told, read).await?
					}
				};
				match next {
					Next::Read(Some(LogRead::Entries(entries))) => {
						write.send(&AttachedEvent::Entries(entries)).await?
					}
					// its cursor is no longer kept, or is of no log of this
					// holder's: given where the terminal stands instead
					Next::Read(Some(_)) => continue 'terminal,
					Next::Read(None) => is_over = true,
					Next::Told(Some(told)) => write.send(&told).await?,
					// its view left with the session
					Next::Told(None) => {
						return write.send(&AttachedEvent::Gone).await;
					}
				}
			}
		}
	}

	/// Sends every entry `log` keeps up to `last`.
	async fn tell_log(
		log: &PtyLog,
		last: u64,
		write: &mut HolderWriter,
	) -> Result {
		let history = log.entries();
		write
			.send(&AttachedEvent::Log {
				bound: history.bound(),
			})
			.await?;
		let mut told = 0;
		while told < last {
			let mut entries = history.after(told).await?;
			entries.retain(|entry| entry.seq <= last);
			let Some(newest) = entries.last() else { break };
			told = newest.seq;
			write.send(&AttachedEvent::Entries(entries)).await?;
		}
		OK
	}

	async fn act(
		world: &AsyncWorld,
		session: Entity,
		view: Entity,
		op: AttachedOp,
	) -> Result {
		if let AttachedOp::Ask {
			ask,
			what: AttachedAsk::End,
		} = op
		{
			let session = world.entity(session);
			let view = world.entity(view);
			// what else it asks is not held up by a program slow to end
			world
				.run_async(async move |_| {
					let answer: HolderAnswer<()> = PtySession::end(&session)
						.await
						.map_err(|err| err.to_string().trim().to_string());
					view.get::<AttachedView, _>(move |view| {
						view.told
							.try_send(AttachedEvent::Answered { ask, answer })
							.ok()
					})
					.await
					// gone with the session, which it is told
					.ok();
				})
				.await;
			return OK;
		}
		world
			.with(move |world: &mut World| {
				Self::apply(world, session, view, op)
			})
			.await
	}

	fn apply(
		world: &mut World,
		session: Entity,
		view: Entity,
		op: AttachedOp,
	) -> Result {
		let Ok(mut entity) = world.get_entity_mut(view) else {
			// its session is gone, which it is told
			return OK;
		};
		let is_leased = entity.contains::<LeaseHolderOf>();
		match op {
			AttachedOp::TakeLease { take, resumes } => {
				if let Some(mut attached) = entity.get_mut::<AttachedView>() {
					attached.take = Some(take);
				}
				let is_anothers = world
					.get::<LeaseHolder>(session)
					.is_some_and(|holder| holder.view() != view);
				if resumes && is_anothers {
					// taken while it was cut off
					world.with_state::<Query<&mut AttachedView>, _>(
						|mut views| Self::lose_take(&mut views, view),
					);
					return OK;
				}
				world.with_state::<LeaseQuery, _>(|mut leases| {
					let caller = leases.caller(view);
					leases.take(view, &caller)
				})?;
				world.flush();
			}
			AttachedOp::GiveUpLease => {
				if let Some(mut attached) = entity.get_mut::<AttachedView>() {
					attached.take = None;
				}
				entity.remove::<(LeaseHolderOf, Focus)>();
			}
			// of a lease lost meanwhile, which it is being told
			AttachedOp::Offer(size) if is_leased => {
				let size = UVec2::new(size.cols().into(), size.rows().into());
				world.get_entity_mut(session)?.insert(OfferedSize(size));
			}
			AttachedOp::SetFocus(true) if is_leased => {
				entity.insert(Focus::default());
			}
			AttachedOp::SetFocus(false) => {
				entity.remove::<Focus>();
			}
			AttachedOp::Offer(_) | AttachedOp::SetFocus(_) => {}
			AttachedOp::Ask { ask, what } => {
				let answer = match what {
					AttachedAsk::Resize(size) => PtySession::apply_size(
						&mut world.get_entity_mut(session)?,
						size,
					),
					// ended by whoever may wait for it
					AttachedAsk::End => return OK,
				}
				.map_err(|err| err.to_string().trim().to_string());
				if let Some(attached) = world.get::<AttachedView>(view) {
					attached
						.told
						.try_send(AttachedEvent::Answered { ask, answer })
						.ok();
				}
			}
			AttachedOp::MarkSeen { row } => {
				if let Some(mut unseen) =
					world.get_entity_mut(session)?.get_mut::<PtyUnseen>()
				{
					**unseen = unseen.max(row);
				}
			}
		}
		OK
	}

	/// Observer: a runtime whose view lost the lease to another is told so.
	pub(super) fn tell_lease_lost(
		ev: On<Remove<LeaseHolderOf>>,
		mut views: Query<&mut AttachedView>,
	) {
		Self::lose_take(&mut views, ev.entity);
	}

	/// Tells the runtime `view` stands for that its last take is over.
	fn lose_take(views: &mut Query<&mut AttachedView>, view: Entity) {
		if let Ok(mut view) = views.get_mut(view)
			&& let Some(take) = view.take.take()
		{
			view.told.try_send(AttachedEvent::LeaseLost { take }).ok();
		}
	}

	/// System: each attachment is told whether another's view holds the lease of
	/// its session, as that changes.
	pub(super) fn tell_lease_elsewhere(
		mut views: Query<(Entity, &mut AttachedView, &SubjectRef)>,
		leases: Query<&LeaseHolder>,
	) {
		for (entity, mut view, subject) in views.iter_mut() {
			let is_elsewhere = leases
				.get(subject.subject())
				.is_ok_and(|lease| lease.view() != entity);
			if view.is_lease_elsewhere != Some(is_elsewhere) {
				view.is_lease_elsewhere = Some(is_elsewhere);
				view.told
					.try_send(AttachedEvent::LeaseElsewhere(is_elsewhere))
					.ok();
			}
		}
	}

	/// System: each attachment asking for its session's terminal is given it,
	/// once what the log was told so far is read into it.
	pub(super) fn give_terminals(
		mut views: Query<(&mut AttachedView, &SubjectRef)>,
		sessions: Query<(
			&TerminalEmulator,
			&TerminalFeed,
			&PtyLog,
			&PtyUnseen,
			&PtySessionProcess,
			&PtySessionState,
		)>,
	) {
		for (mut view, subject) in views.iter_mut() {
			if view.wants_terminal.is_none() {
				continue;
			}
			let Ok((emulator, feed, log, unseen, process, state)) =
				sessions.get(subject.subject())
			else {
				continue;
			};
			if !feed.is_empty() {
				continue;
			}
			if let Some(wants) = view.wants_terminal.take() {
				wants
					.try_send(HeldTerminal {
						seq: log.taken(),
						unseen: **unseen,
						command: process.command().clone(),
						pid: process.pid(),
						state: state.clone(),
						is_leased_elsewhere: view
							.is_lease_elsewhere
							.unwrap_or_default(),
						snapshot: emulator.snapshot(),
					})
					.ok();
			}
		}
	}

	/// Observer: an attachment whose session is gone goes too, which its
	/// runtime is told.
	pub(super) fn leave_with_session(
		ev: On<Remove<SubjectRef>>,
		views: Query<(), With<AttachedView>>,
		mut commands: Commands,
	) {
		if views.contains(ev.entity) {
			commands.entity(ev.entity).try_despawn();
		}
	}

	/// System: the socket's file goes as the runtime stops, since an exit runs
	/// no destructor.
	pub(super) fn remove_socket(
		state: Res<HolderState>,
		holders: Query<&PtyHolder>,
	) -> Result {
		// one that never had it leaves it to the one that does
		if state.is_listening {
			for holder in holders.iter() {
				fs_ext::remove(&holder.socket)?;
			}
		}
		OK
	}

	/// System: whoever watches is told as a session comes and goes, and a holder
	/// kept until unused stops once it holds none, each runtime told so first.
	pub(super) fn keep_watch(
		mut state: ResMut<HolderState>,
		came: Query<(), Added<PtySession>>,
		mut gone: RemovedComponents<PtySession>,
		sessions: Query<(), With<PtySession>>,
		mut exit: MessageWriter<AppExit>,
	) {
		if !came.is_empty() || gone.read().count() > 0 {
			state.awaits_first = false;
			// a full channel has a change waiting already
			state.watching.retain(|changed| {
				!matches!(
					changed.try_send(()),
					Err(async_channel::TrySendError::Closed(_))
				)
			});
		}
		if !sessions.is_empty() || state.busy > 0 {
			state.idle = None;
			return;
		}
		let idle = state.idle.get_or_insert_with(Instant::now).elapsed();
		if !state.until_unused {
			return;
		}
		let is_over = match state.awaits_first {
			true => idle > Self::UNUSED,
			false => {
				// each hung up on once told of the last change
				state.watching.clear();
				state.connections == 0 || idle > Self::LAST_WORDS
			}
		};
		if is_over {
			exit.write(AppExit::Success);
		}
	}
}
