//! [`PtyHolderLink`], a runtime's way to its person's holder.
use super::pty_holder::PtyHolder;
use super::session_connection::*;
use super::session_link::*;
use super::session_messages::*;
use async_channel::Receiver;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::process::ExitStatus;

/// A runtime's way to the [`PtyHolder`] of its person: every session there is
/// followed as a replica here for as long as it lasts ([`PtySessionLink`]), and
/// one is opened there with [`open`](Self::open), starting a holder where
/// there is none.
#[derive(Clone, Resource)]
pub struct PtyHolderLink {
	/// Where the holder listens.
	socket: AbsPath,
	link: PtySessionLink,
}

impl PtyHolderLink {
	/// How long one started is given to answer, another's stopping included.
	const START: Duration = Duration::from_secs(15);
	/// How long one told to end is waited for.
	const STOP: Duration = Duration::from_secs(5);
	/// How long one of a service's is waited for, ie at boot.
	const SERVICE: Duration = Duration::from_secs(5);
	/// How often one starting is asked again.
	const RETRY: Duration = Duration::from_millis(20);

	/// A link to the holder listening at `socket`, which looks for it once it
	/// is in a world.
	pub fn new(socket: AbsPath) -> Self {
		Self {
			link: PtySessionLink::new(PtySessionDial::unix(socket.clone())),
			socket,
		}
	}

	/// Where a person's holder listens, `beet/holder.sock` in their
	/// [`state_dir`](fs_ext::state_dir): theirs whether or not they are logged
	/// in, where a login's own directory goes with it and would leave what
	/// they left running out of reach.
	///
	/// ## Errors
	/// Errors where this person has no home directory.
	pub fn socket() -> Result<AbsPath> {
		fs_ext::state_dir()
			.map_err(|err| {
				bevyhow!(
					"{}, so nothing can hold a PTY session beyond this runtime. \
					 A shell declared `held=\"runtime\"` needs none",
					err.to_string().trim()
				)
			})?
			.join("beet/holder.sock")
			.xmap(AbsPath::new)?
			.xok()
	}

	/// Looks for the holder at [`socket`](Self::socket) from now on, where
	/// this world does not yet.
	pub fn connect(world: &mut World) -> Result {
		if !world.contains_resource::<Self>() {
			Self::new(Self::socket()?).insert_into(world);
		}
		OK
	}

	/// Puts it in `world` and follows its holder's sessions there.
	pub fn insert_into(self, world: &mut World) {
		let link = self.link.clone();
		world.insert_resource(self);
		world.run_async(async move |world| link.watch(world).await);
	}

	/// Resolves once every session its holder had as this began is here, for
	/// `caller` to ask of theirs.
	///
	/// ## Errors
	/// Errors where the holder does not answer or is of another version, naming
	/// the sessions of `caller`'s it keeps.
	pub async fn ready(world: &AsyncWorld, caller: &Caller) -> Result {
		match Self::of(world).await {
			Ok(Self { link, .. }) => link.ready(world, caller).await,
			Err(_) => OK,
		}
	}

	/// Opens a session in the holder, started where there is none, answering
	/// what names it once it is here.
	///
	/// ## Errors
	/// Errors where the program does not start, and where the holder is of
	/// another version, naming its sessions.
	pub async fn open(
		world: &AsyncWorld,
		held: HeldLaunch,
	) -> Result<PtySessionKey> {
		Self::open_within(world, held, Self::START, true).await
	}

	/// [`open`](Self::open) in a holder this machine keeps as a service, never
	/// started here.
	///
	/// ## Errors
	/// Errors as [`open`](Self::open) does, and where there is still none
	/// after a few seconds.
	pub async fn open_in_service(
		world: &AsyncWorld,
		held: HeldLaunch,
	) -> Result<PtySessionKey> {
		Self::open_within(world, held, Self::SERVICE, false).await
	}

	async fn open_within(
		world: &AsyncWorld,
		held: HeldLaunch,
		wait: Duration,
		starts: bool,
	) -> Result<PtySessionKey> {
		let Self { socket, link } = Self::of(world).await?;
		let owner = held.owner.clone();
		let ask = PtySessionAsk::Open(held);
		let deadline = Instant::now() + wait;
		let mut started: Option<Receiver<Result<ExitStatus>>> = None;
		let key = loop {
			let opened =
				PtySessionLink::ask_key(link.dial(), world, &ask).await?;
			if let Some(key) = opened {
				break key;
			}
			match started.as_ref().map(Receiver::try_recv) {
				// it found another there, which has stopped since
				Some(Ok(Ok(status))) if status.success() => started = None,
				Some(Ok(status)) => {
					let status = match status {
						Ok(status) => status.to_string(),
						Err(err) => err.to_string(),
					};
					let log = fs_ext::read_to_string(Self::log(&socket))
						.unwrap_or_default();
					bevybail!(
						"the PTY sessions' holder stopped as it started, {}: \
						 {}",
						status.trim(),
						log.trim()
					)
				}
				_ => {}
			}
			if Instant::now() > deadline {
				match starts {
					true => bevybail!(
						"the PTY sessions' holder did not start, see {}",
						Self::log(&socket)
					),
					false => bevybail!(
						"no holder of PTY sessions listens at {socket}, which \
						 this machine keeps as a service: start its unit, \
						 `--server={}`",
						PtyHolder::SERVER
					),
				}
			}
			if starts && started.is_none() {
				started = Self::start(world, &socket).await?.xsome();
			}
			time_ext::sleep(Self::RETRY).await;
		};
		link.opened(world, HeldPtySession { key, owner }).await?;
		key.xok()
	}

	/// Ends every session of the holder, whatever its version, and the holder
	/// with them unless a service keeps it, resolving once they are gone.
	/// Where there is none this does nothing.
	///
	/// ## Errors
	/// Errors where one does not end, or the holder cannot be asked.
	pub async fn end_all(world: &AsyncWorld) -> Result {
		let Self { link, .. } = Self::of(world).await?;
		let dial = link.dial();
		let Some((_, mut lines)) = dial.greet(world).await? else {
			return OK;
		};
		lines.write.send(&PtySessionAsk::EndAll).await?;
		let stops =
			match lines.read.next::<PtySessionAnswer<EndedAll>>().await? {
				Some(Ok(EndedAll { stops })) => stops,
				Some(Err(reason)) => bevybail!("{reason}"),
				None => bevybail!(
					"the PTY sessions' holder went without saying whether \
					 they ended"
				),
			};
		drop(lines);
		if stops {
			// nothing is left to end, so one slow to go is no failure
			async_ext::timeout(Self::STOP, async {
				while matches!(dial.dial(world).await, Ok(Some(_))) {
					time_ext::sleep(Self::RETRY).await;
				}
			})
			.await
			.ok();
		}
		OK
	}

	async fn of(world: &AsyncWorld) -> Result<Self> {
		world
			.with(|world: &mut World| world.get_resource::<Self>().cloned())
			.await
			.ok_or_else(|| {
				bevyhow!("this runtime follows no holder of PTY sessions")
			})
	}

	/// Where what a holder at `socket` logs goes.
	fn log(socket: &AbsPath) -> String { format!("{socket}.log") }

	/// Starts a holder at `socket`, in nothing of this runtime's own, answering
	/// what is told how it ended.
	async fn start(
		world: &AsyncWorld,
		socket: &AbsPath,
	) -> Result<Receiver<Result<ExitStatus>>> {
		#[cfg(target_os = "linux")]
		if let Some(cgroup) = process_ext::cgroup()
			&& let Some(service) = process_ext::service_of(&cgroup)
		{
			warn!(
				"the PTY sessions' holder starts within {service}, which this \
				 runtime is of, so every shell ends as that stops. A shell \
				 declared `held=\"service\"` leaves them to a service of \
				 their own"
			);
		}
		if let Some(folder) = socket.parent() {
			fs_ext::create_dir_private(folder)?;
		}
		// the last one's, which nobody reads once another starts
		fs_ext::write(Self::log(socket), "")?;
		let exited = ChildProcess::this_binary([
			format!("--{}={}", ServerFilter::PARAM, PtyHolder::SERVER),
			format!("--{}", PtyHolder::UNTIL_UNUSED),
			format!("--{}={socket}", PtyHolder::SOCKET),
		])?
		.with_cwd(AbsPath::new("/")?)
		.spawn_apart(Self::log(socket))?;
		let (stopping, stopped) = async_channel::bounded(1);
		world
			.run_async(async move |_| {
				// reaped where this runtime is still here
				stopping.try_send(exited.await).ok();
			})
			.await;
		stopped.xok()
	}
}
