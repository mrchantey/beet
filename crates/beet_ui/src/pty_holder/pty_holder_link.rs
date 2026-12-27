//! [`PtyHolderLink`], a runtime's way to its person's holder.
use super::holder_connection::*;
use super::holder_messages::*;
use super::pty_holder::PtyHolder;
use super::pty_replica::ReplicaFeed;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A runtime's way to the [`PtyHolder`] of its person: every session there is
/// followed as a replica here ([`PtyReplica`]) for as long as it lasts, and
/// one is opened there with [`open`](Self::open), starting a holder where
/// there is none.
#[derive(Clone, Resource)]
pub struct PtyHolderLink {
	/// Where the holder listens.
	socket: AbsPath,
	dial: HolderDial,
	/// Closed once every session the holder had is here, or it is known to
	/// have none.
	settled: (Sender<()>, Receiver<()>),
	/// Wakes the task watching for a holder.
	look: (Sender<()>, Receiver<()>),
	/// Each session followed, its channel closed once it is here or never
	/// will be.
	followed: HashMap<PtySessionKey, Receiver<()>>,
}

impl PtyHolderLink {
	/// How often a holder is looked for while there is none.
	const LOOK: Duration = Duration::from_secs(2);
	/// How long one started is given to answer, another's stopping included.
	const START: Duration = Duration::from_secs(15);
	/// How long one listening is given to show what it holds.
	const ANSWER: Duration = Duration::from_secs(5);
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

	/// Resolves once every session its holder had as this began is here, or
	/// after a few seconds of a holder that does not answer.
	pub async fn ready(world: &AsyncWorld) {
		let settled = world
			.with(|world: &mut World| {
				world
					.get_resource::<Self>()
					.map(|link| link.settled.1.clone())
			})
			.await;
		if let Some(settled) = settled {
			futures_lite::future::or(
				async {
					settled.recv().await.ok();
				},
				time_ext::sleep(Self::ANSWER),
			)
			.await;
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
		let mut started: Option<Instant> = None;
		let key = loop {
			let opened = Self::ask_open(world, &dial, &held).await?;
			if let Some(key) = opened {
				break key;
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
			// one that found another stopping may have given up
			if starts
				&& started
					.is_none_or(|started| started.elapsed() > Self::START / 2)
			{
				Self::start(world, &socket).await?;
				started = Some(Instant::now());
			}
			time_ext::sleep(Self::RETRY).await;
		};
		let shown = world
			.with(move |world: &mut World| {
				let shown = Self::follow(world, HeldSession { key, owner });
				if let Some(link) = world.get_resource::<Self>() {
					link.look.0.try_send(()).ok();
				}
				shown
			})
			.await?;
		shown.recv().await.ok();
		key.xok()
	}

	/// Ends every session of the holder, whatever its version, and the holder
	/// with them unless a service keeps it, resolving once they are gone.
	/// Where there is none this does nothing.
	pub async fn stop(world: &AsyncWorld) -> Result {
		let Ok(mut lines) = Self::of(world).await?.dial.dial(world).await
		else {
			return OK;
		};
		lines.write.send(&HolderAsk::Stop).await?;
		while lines.read.next::<Value>().await?.is_some() {}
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
		let Ok(mut lines) = dial.dial(world).await else {
			return None.xok();
		};
		let Some(greeting) = lines.read.next::<HolderGreeting>().await? else {
			return None.xok();
		};
		greeting.check()?;
		// one stopping as it was asked ended what it had opened with it
		if lines
			.write
			.send(&HolderAsk::Open(held.clone()))
			.await
			.is_err()
		{
			return None.xok();
		}
		match lines.read.next::<HolderAnswer<PtySessionKey>>().await? {
			None => None.xok(),
			Some(Ok(key)) => Some(key).xok(),
			Some(Err(reason)) => bevybail!("{reason}"),
		}
	}

	/// Starts a holder at `socket`, in nothing of this runtime's own.
	async fn start(world: &AsyncWorld, socket: &AbsPath) -> Result {
		if let Some(folder) = socket.parent() {
			fs_ext::create_dir_private(folder)?;
		}
		// the last one's, which nobody reads once another starts
		fs_ext::write(Self::log(socket), "")?;
		let exited = ChildProcess::this_binary([
			format!("--{}={}", ServerFilter::PARAM, PtyHolder::SERVER),
			format!("--{}", PtyHolder::UNTIL_UNUSED),
		])?
		.with_cwd(AbsPath::new("/")?)
		.spawn_apart(Self::log(socket))?;
		world
			.run_async(async move |_| {
				// reaped where this runtime is still here
				exited.await.ok();
			})
			.await;
		OK
	}

	/// Follows `held` where nothing here does, answering a channel closed once
	/// it is here.
	fn follow(world: &mut World, held: HeldSession) -> Result<Receiver<()>> {
		let link = world.get_resource::<Self>().ok_or_else(|| {
			bevyhow!("this runtime follows no holder of PTY sessions")
		})?;
		if let Some(shown) = link.followed.get(&held.key) {
			return shown.clone().xok();
		}
		let key = held.key;
		let dial = link.dial.clone();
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
		let mut refused = None;
		loop {
			let Ok(link) = Self::of(&world).await else {
				return;
			};
			if let Err(err) = Self::watch_once(&world, &link).await {
				// said once, not each time it is looked for again
				let err = err.to_string();
				if refused.as_ref() != Some(&err) {
					warn!("{err}");
					refused = Some(err);
				}
			}
			link.settled.0.close();
			AsyncSpawner::idle(futures_lite::future::or(
				async {
					link.look.1.recv().await.ok();
				},
				time_ext::sleep(Self::LOOK),
			))
			.await;
		}
	}

	async fn watch_once(world: &AsyncWorld, link: &Self) -> Result {
		let Ok(mut lines) = link.dial.dial(world).await else {
			return OK;
		};
		let Some(greeting) = lines.read.next::<HolderGreeting>().await? else {
			return OK;
		};
		greeting.check()?;
		lines.write.send(&HolderAsk::Watch).await?;
		while let Some(held) =
			AsyncSpawner::idle(lines.read.next::<Vec<HeldSession>>()).await?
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
				link.settled.0.close();
			}
		}
		OK
	}
}
