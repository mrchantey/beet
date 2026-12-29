//! [`PtyHolder`], the runtime holding a person's PTY sessions for their
//! others.
use super::pty_attachment::*;
use super::session_connection::*;
use super::session_messages::*;
use crate::prelude::*;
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

/// Of the holder in a world: what keeps it from stopping.
#[derive(Default, Resource)]
pub(super) struct HolderState {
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
					let (lines, carrier) = PtySessionConnection::pair();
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
							"a runtime went as it was told something: {err}"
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
		mut lines: PtySessionConnection,
	) -> Result {
		let greeting = world
			.with(|world: &mut World| PtyAttachment::greeting(world, None))
			.await;
		lines.write.send(&greeting).await?;
		match lines.read.next::<PtySessionAsk>().await? {
			None => OK,
			Some(PtySessionAsk::EndAll) => {
				lines.write.send(&Self::end_all(&world).await).await
			}
			Some(PtySessionAsk::Watch) => {
				PtyAttachment::watch(world, lines, None).await
			}
			Some(PtySessionAsk::Open(launch)) => {
				Self::with_state(&world, |state| state.busy += 1).await;
				let opened = launch.open(&world).await;
				Self::with_state(&world, |state| state.busy -= 1).await;
				let answer: PtySessionAnswer<PtySessionKey> =
					opened.map_err(|err| err.to_string().trim().to_string());
				lines.write.send(&answer).await?;
				OK
			}
			Some(PtySessionAsk::Attach {
				key,
				caller,
				replica,
				cursor,
				with_log,
			}) => {
				PtyAttachment::attach(
					world, lines, key, caller, replica, cursor, with_log,
				)
				.await
			}
			Some(PtySessionAsk::Write {
				key,
				caller,
				replica,
				take,
			}) => {
				let session = PtyAttachment::owned(&world, key, caller).await?;
				// what no view types is as a runtime's route says, which asks
				// for the owner alone
				PtyAttachment::write(
					&world, lines, session, replica, take, false,
				)
				.await
			}
			Some(PtySessionAsk::Start { .. }) => {
				let refused: PtySessionAnswer<PtySessionKey> = Err(
					"a holder declares no shell, and starts what it is told"
						.into(),
				);
				lines.write.send(&refused).await
			}
		}
	}

	/// Ends every session held, and the holder with them where it was started
	/// for them alone.
	async fn end_all(world: &AsyncWorld) -> PtySessionAnswer<EndedAll> {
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

	/// System: a holder kept until unused stops once it holds none, each
	/// runtime watching told so first.
	pub(super) fn stop_unused(
		mut state: ResMut<HolderState>,
		mut watchers: ResMut<PtyWatchers>,
		came: Query<(), Added<PtySession>>,
		mut gone: RemovedComponents<PtySession>,
		sessions: Query<(), With<PtySession>>,
		mut exit: MessageWriter<AppExit>,
	) {
		if !came.is_empty() || gone.read().count() > 0 {
			state.awaits_first = false;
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
				watchers.hang_up();
				state.connections == 0 || idle > Self::LAST_WORDS
			}
		};
		if is_over {
			exit.write(AppExit::Success);
		}
	}
}
