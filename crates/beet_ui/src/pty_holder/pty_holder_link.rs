//! [`PtyHolderLink`], a runtime's way to its person's holder.
use super::holder_connection::*;
use super::holder_messages::*;
use super::pty_holder::PtyHolder;
use super::pty_replica::PtyReplica;
use super::pty_replica::ReplicaFeed;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::process::ExitStatus;

/// A runtime's way to the [`PtyHolder`] of its person: every session there is
/// followed as a replica here ([`PtyReplica`]) for as long as it lasts, and
/// one is opened there with [`open`](Self::open), starting a holder where
/// there is none.
#[derive(Clone, Resource)]
pub struct PtyHolderLink {
	/// Where the holder listens.
	socket: AbsPath,
	dial: HolderDial,
	/// Closed once every session the holder had is here, or why none is.
	settled: (Sender<()>, Receiver<()>),
	/// Why the holder there is cannot be followed, `None` where it is or there
	/// is none.
	refusal: Option<HolderRefusal>,
	/// Wakes the task watching for a holder.
	look: (Sender<()>, Receiver<()>),
	/// Each session followed, its channel closed once it is here or never
	/// will be.
	followed: HashMap<PtySessionKey, Receiver<()>>,
}

/// Why a holder is not followed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum HolderRefusal {
	/// It is of another version.
	Version(HolderGreeting),
	/// It does not answer, for this reason.
	Unreachable(String),
}

impl HolderRefusal {
	/// Errors with it, as told to `caller`, or to nobody in particular.
	fn refuse(&self, caller: Option<&Caller>) -> Result {
		match self {
			Self::Version(greeting) => greeting.check(caller),
			Self::Unreachable(reason) => bevybail!("{reason}"),
		}
	}
}

impl From<BevyError> for HolderRefusal {
	fn from(err: BevyError) -> Self {
		Self::Unreachable(err.to_string().trim().to_string())
	}
}

impl PtyHolderLink {
	/// How often a holder is looked for while there is none.
	const LOOK: Duration = Duration::from_secs(2);
	/// How long one started is given to answer, another's stopping included.
	const START: Duration = Duration::from_secs(15);
	/// How long one listening is given to show what it holds.
	const READY: Duration = Duration::from_secs(10);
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
			dial: HolderDial::unix(socket.clone()),
			socket,
			settled: async_channel::bounded(1),
			refusal: None,
			look: async_channel::bounded(1),
			followed: default(),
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
		world.insert_resource(self);
		world.run_async(async move |world| Self::watch(world).await);
	}

	/// Resolves once every session its holder had as this began is here, for
	/// `caller` to ask of theirs.
	///
	/// ## Errors
	/// Errors where the holder does not answer or is of another version, naming
	/// the sessions of `caller`'s it keeps.
	pub async fn ready(world: &AsyncWorld, caller: &Caller) -> Result {
		let link =
			|world: &mut World| world.get_resource::<Self>().cloned();
		let Some(Self { settled, .. }) = world.with(link).await else {
			return OK;
		};
		if async_ext::timeout(Self::READY, settled.1.recv())
			.await
			.is_err()
		{
			bevybail!("the PTY sessions' holder has yet to show what it holds");
		}
		match world.with(link).await.and_then(|link| link.refusal) {
			Some(refusal) => refusal.refuse(Some(caller)),
			None => OK,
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
		let Self { socket, dial, .. } = Self::of(world).await?;
		let owner = held.owner.clone();
		let deadline = Instant::now() + wait;
		let mut started: Option<Receiver<Result<ExitStatus>>> = None;
		let key = loop {
			let opened = Self::ask_open(world, &dial, &held).await?;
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
					let log =
						fs_ext::read_to_string(Self::log(&socket))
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
		let held = HeldPtySession {
			key,
			owner: owner.clone(),
		};
		let shown = world
			.with(move |world: &mut World| {
				let shown = Self::follow(world, held);
				if let Some(link) = world.get_resource::<Self>() {
					link.look.0.try_send(()).ok();
				}
				shown
			})
			.await?;
		shown.recv().await.ok();
		world
			.with(move |world: &mut World| {
				// the holder may have gone as it opened
				world.with_state::<PtySessionQuery, _>(|sessions| {
					sessions.owned(&owner, key)
				})
			})
			.await?;
		key.xok()
	}

	/// Ends every session of the holder, whatever its version, and the holder
	/// with them unless a service keeps it, resolving once they are gone.
	/// Where there is none this does nothing.
	///
	/// ## Errors
	/// Errors where one does not end, or the holder cannot be asked.
	pub async fn end_all(world: &AsyncWorld) -> Result {
		let Self { dial, .. } = Self::of(world).await?;
		let Some((_, mut lines)) = dial.greet(world).await? else {
			return OK;
		};
		lines.write.send(&HolderAsk::EndAll).await?;
		let stops =
			match lines.read.next::<HolderAnswer<EndedAll>>().await? {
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

	/// Asks the holder to open `held`, `None` where none answers.
	async fn ask_open(
		world: &AsyncWorld,
		dial: &HolderDial,
		held: &HeldLaunch,
	) -> Result<Option<PtySessionKey>> {
		let ask = HolderAsk::Open(held.clone());
		let Some(mut lines) = dial.ask(world, &ask).await? else {
			return None.xok();
		};
		match lines.read.next::<HolderAnswer<PtySessionKey>>().await? {
			None => None.xok(),
			Some(Ok(key)) => Some(key).xok(),
			Some(Err(reason)) => bevybail!("{reason}"),
		}
	}

	/// Starts a holder at `socket`, in nothing of this runtime's own, answering
	/// what is told how it ended.
	async fn start(
		world: &AsyncWorld,
		socket: &AbsPath,
	) -> Result<Receiver<Result<ExitStatus>>> {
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

	/// Follows `held` where nothing here does, answering a channel closed once
	/// it is here.
	fn follow(world: &mut World, held: HeldPtySession) -> Result<Receiver<()>> {
		let link = world.get_resource::<Self>().ok_or_else(|| {
			bevyhow!("this runtime follows no holder of PTY sessions")
		})?;
		if let Some(shown) = link.followed.get(&held.key) {
			return shown.clone().xok();
		}
		let key = held.key;
		let dial = link.dial.clone();
		// one the holder tells of again was cut off, not lost
		let lost = world
			.query::<(Entity, &PtySessionKey, &PtyReplica)>()
			.iter(world)
			.filter(|(_, other, replica)| **other == key && replica.is_lost())
			.map(|(replica, ..)| replica)
			.collect::<Vec<_>>();
		for replica in lost {
			world.entity_mut(replica).despawn();
		}
		let feed = ReplicaFeed::new(
			world.resource::<AsyncWorld>().clone(),
			dial,
			held,
		)
		.with_log();
		let shown = feed.shown();
		world
			.resource_mut::<Self>()
			.followed
			.insert(key, shown.clone());
		world.run_async(async move |world| {
			let followed = feed.follow().await;
			world
				.with(move |world: &mut World| {
					if let Some(mut link) = world.get_resource_mut::<Self>() {
						link.followed.remove(&key);
					}
				})
				.await;
			if let Err(err) = followed {
				warn!("the PTY session {key} is not shown: {err}");
			}
		});
		shown.xok()
	}

	/// Follows every session of the holder, whenever there is one.
	async fn watch(world: AsyncWorld) {
		loop {
			let Ok(link) = Self::of(&world).await else {
				return;
			};
			let refusal = Self::watch_once(&world, &link).await.err();
			Self::settle(&world, refusal).await;
			AsyncSpawner::idle(futures_lite::future::or(
				async {
					link.look.1.recv().await.ok();
				},
				time_ext::sleep(Self::LOOK),
			))
			.await;
		}
	}

	/// The holder's sessions are here, or are not for `refusal`.
	async fn settle(world: &AsyncWorld, refusal: Option<HolderRefusal>) {
		world
			.with(move |world: &mut World| {
				let Some(mut link) = world.get_resource_mut::<Self>() else {
					return;
				};
				if let Some(refusal) = &refusal
					&& link.refusal.as_ref() != Some(refusal)
					&& let Err(err) = refusal.refuse(None)
				{
					// said once, not each time it is looked for again
					warn!("{err}");
				}
				link.refusal = refusal;
				link.settled.0.close();
			})
			.await
	}

	async fn watch_once(
		world: &AsyncWorld,
		link: &Self,
	) -> Result<(), HolderRefusal> {
		let Some((greeting, mut lines)) = link.dial.greet(world).await? else {
			return Ok(());
		};
		if greeting.check(None).is_err() {
			return Err(HolderRefusal::Version(greeting));
		}
		lines.write.send(&HolderAsk::Watch).await?;
		while let Some(held) =
			AsyncSpawner::idle(lines.read.next::<Vec<HeldPtySession>>())
				.await?
		{
			let shown = world
				.with(move |world: &mut World| {
					held.into_iter()
						.map(|held| Self::follow(world, held))
						.collect::<Result<Vec<_>>>()
				})
				.await?;
			if !link.settled.0.is_closed() {
				for shown in shown {
					shown.recv().await.ok();
				}
			}
			Self::settle(world, None).await;
		}
		Ok(())
	}
}
