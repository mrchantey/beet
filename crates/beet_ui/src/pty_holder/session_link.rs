//! [`PtySessionLink`], a runtime's way to the sessions another holds.
use super::pty_replica::PtyReplica;
use super::pty_replica::ReplicaFeed;
use super::session_connection::*;
use super::session_messages::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A runtime's way to whatever holds PTY sessions for it, over what its
/// [`PtySessionDial`] opens: every session it is told of is followed as a replica
/// here ([`PtyReplica`]) for as long as it lasts.
///
/// A [`PtyHolderLink`] has one to its person's holder. As a component it is a
/// browser tab's to the runtime that served it, a [`PtySessionServer`]
/// answering, followed for as long as its entity is here.
#[derive(Clone, Component)]
#[component(on_add = follow_link, on_remove = leave_link)]
pub struct PtySessionLink {
	dial: PtySessionDial,
	/// Whose each replica is here, `None` for whoever the other end says.
	owner: Option<Caller>,
	/// Whether a replica is told all the other end's log keeps.
	with_log: bool,
	/// How long after it is refused, or finds nobody, it looks again.
	look: Duration,
	/// Wakes the task watching.
	wake: (Sender<()>, Receiver<()>),
	/// Closed once it is to watch no more.
	left: (Sender<()>, Receiver<()>),
}

/// Each session followed in a world, its channel closed once it is here or
/// never will be.
#[derive(Default, Resource)]
pub(super) struct FollowedSessions(HashMap<PtySessionKey, Receiver<()>>);

/// Why what holds the sessions is not followed.
#[derive(Debug, Clone, PartialEq, Eq)]
enum LinkRefusal {
	/// It is of another version.
	Version(PtySessionGreeting),
	/// It does not answer, for this reason.
	Unreachable(String),
}

impl LinkRefusal {
	/// Errors with it, as told to `caller`, or to nobody in particular.
	fn refuse(&self, caller: Option<&Caller>) -> Result {
		match self {
			Self::Version(greeting) => greeting.check(caller),
			Self::Unreachable(reason) => bevybail!("{reason}"),
		}
	}
}

impl From<BevyError> for LinkRefusal {
	fn from(err: BevyError) -> Self {
		Self::Unreachable(err.to_string().trim().to_string())
	}
}

/// Follows it until its entity is gone.
fn follow_link(mut world: DeferredWorld, cx: HookContext) {
	let Some(link) = world.get::<PtySessionLink>(cx.entity).cloned() else {
		return;
	};
	world.commands().queue(move |world: &mut World| {
		world.run_async(async move |world| link.watch(world).await);
	});
}

fn leave_link(world: DeferredWorld, cx: HookContext) {
	if let Some(link) = world.get::<PtySessionLink>(cx.entity) {
		link.left.0.close();
	}
}

impl PtySessionLink {
	/// How often a holder is looked for while there is none.
	const LOOK: Duration = Duration::from_secs(2);
	/// How long after being refused one that dials for itself asks again.
	const REFUSED: Duration = Duration::from_secs(30);
	/// How long one there is given to show what it holds.
	const READY: Duration = Duration::from_secs(10);

	/// A link over what `dial` opens, each replica told all that is kept of
	/// what its program printed.
	pub fn new(dial: PtySessionDial) -> Self {
		Self {
			look: match dial.redials() {
				true => Self::REFUSED,
				false => Self::LOOK,
			},
			dial,
			owner: None,
			with_log: true,
			wake: async_channel::bounded(1),
			left: async_channel::bounded(1),
		}
	}

	/// Each session `owner`'s here, whoever the other end proved this runtime
	/// to be: a browser tab's one user is its own runtime's person.
	pub fn with_owner(mut self, owner: Caller) -> Self {
		self.owner = Some(owner);
		self
	}

	/// Each replica told no more than its terminal as it stands and what
	/// follows, a reader here then answered from there on alone.
	pub fn without_log(mut self) -> Self {
		self.with_log = false;
		self
	}

	/// What opens a connection.
	pub fn dial(&self) -> &PtySessionDial { &self.dial }

	/// Looks again now, one refused or finding nobody.
	pub fn wake(&self) { self.wake.0.try_send(()).ok(); }

	/// Resolves once every session there is as this begins is here, for
	/// `caller` to ask of theirs: asked of whatever holds them each time, which
	/// another runtime may have opened one in a moment ago.
	///
	/// ## Errors
	/// Errors where what holds them does not answer or is of another version,
	/// naming the sessions of `caller`'s it keeps.
	pub async fn ready(&self, world: &AsyncWorld, caller: &Caller) -> Result {
		let shown = async {
			let held = loop {
				match self.list(world).await? {
					Some((_, held)) => break held,
					// a network's doing, which has not told that there are none
					None if self.dial.redials() => {
						AsyncSpawner::idle(time_ext::sleep(
							PtySessionDial::REDIAL,
						))
						.await;
					}
					None => return Ok(()),
				}
			};
			for shown in self.follow_all(world, held).await {
				shown.recv().await.ok();
			}
			Ok::<_, LinkRefusal>(())
		};
		match async_ext::timeout(Self::READY, shown).await {
			Ok(shown) => shown.or_else(|refusal| refusal.refuse(Some(caller))),
			Err(_) => match self.dial.delay() {
				Some(reason) => bevybail!(
					"what holds the PTY sessions has yet to show them: {}",
					reason.trim()
				),
				None => {
					bevybail!(
						"what holds the PTY sessions has yet to show them"
					)
				}
			},
		}
	}

	/// Asks the other end to start the program it declares on a terminal of
	/// `size`, answering what names it once it is here.
	///
	/// ## Errors
	/// Errors where the program does not start, and where the caller may start
	/// none.
	pub async fn start(
		&self,
		world: &AsyncWorld,
		size: PtySize,
	) -> Result<PtySessionKey> {
		let Some(key) =
			Self::ask_key(&self.dial, world, &PtySessionAsk::Start { size })
				.await?
		else {
			bevybail!("what holds the PTY sessions is not there");
		};
		// whose it is there is the other end's to say
		let owner = self.owner.clone().unwrap_or(Caller::Package);
		self.opened(world, HeldPtySession { key, owner }).await?;
		key.xok()
	}

	/// Asks for a session, `None` where nobody answers.
	pub(super) async fn ask_key(
		dial: &PtySessionDial,
		world: &AsyncWorld,
		ask: &PtySessionAsk,
	) -> Result<Option<PtySessionKey>> {
		let Some(mut lines) = dial.ask(world, ask).await? else {
			return None.xok();
		};
		match lines.read.next::<PtySessionAnswer<PtySessionKey>>().await? {
			None => None.xok(),
			Some(Ok(key)) => Some(key).xok(),
			Some(Err(reason)) => bevybail!("{reason}"),
		}
	}

	/// Resolves once `held`, just opened there, is here.
	///
	/// ## Errors
	/// Errors where it went as it opened.
	pub(super) async fn opened(
		&self,
		world: &AsyncWorld,
		held: HeldPtySession,
	) -> Result {
		let link = self.clone();
		let HeldPtySession { key, owner } = held.clone();
		let shown = world
			.with(move |world: &mut World| link.follow(world, held))
			.await;
		self.wake();
		shown.recv().await.ok();
		world
			.with(move |world: &mut World| {
				world.with_state::<PtySessionQuery, _>(|sessions| {
					sessions.owned(&owner, key)
				})
			})
			.await
			.map(|_| ())
	}

	/// Follows `held` where nothing here does, answering a channel closed once
	/// it is here.
	fn follow(
		&self,
		world: &mut World,
		mut held: HeldPtySession,
	) -> Receiver<()> {
		let key = held.key;
		let followed = world.get_resource_or_init::<FollowedSessions>();
		if let Some(shown) = followed.0.get(&key) {
			return shown.clone();
		}
		if let Some(owner) = &self.owner {
			held.owner = owner.clone();
		}
		// one the other end tells of again was cut off, not lost
		let lost = world
			.query::<(Entity, &PtySessionKey, &PtyReplica)>()
			.iter(world)
			.filter(|(_, other, replica)| **other == key && replica.is_lost())
			.map(|(replica, ..)| replica)
			.collect::<Vec<_>>();
		for replica in lost {
			world.entity_mut(replica).despawn();
		}
		let mut feed = ReplicaFeed::new(
			world.resource::<AsyncWorld>().clone(),
			self.dial.clone(),
			held,
		);
		if self.with_log {
			feed = feed.with_log();
		}
		let shown = feed.shown();
		world
			.resource_mut::<FollowedSessions>()
			.0
			.insert(key, shown.clone());
		let left = self.left.1.clone();
		world.run_async(async move |world| {
			let followed = futures_lite::future::or(
				async { Some(feed.follow().await) },
				async {
					left.recv().await.ok();
					None
				},
			)
			.await;
			let is_left = followed.is_none();
			world
				.with(move |world: &mut World| {
					world.resource_mut::<FollowedSessions>().0.remove(&key);
					if is_left {
						Self::forget(world, key);
					}
				})
				.await;
			if let Some(Err(err)) = followed {
				warn!("the PTY session {key} is not shown: {err}");
			}
		});
		shown
	}

	/// Despawns the replica of `key`, which nobody here may read any more.
	fn forget(world: &mut World, key: PtySessionKey) {
		let replicas = world
			.query_filtered::<(Entity, &PtySessionKey), With<PtyReplica>>()
			.iter(world)
			.filter(|(_, other)| **other == key)
			.map(|(replica, _)| replica)
			.collect::<Vec<_>>();
		for replica in replicas {
			world.entity_mut(replica).despawn();
		}
	}

	/// Follows every session of whatever holds them, whenever anything does,
	/// until it is left.
	pub(super) async fn watch(self, world: AsyncWorld) {
		let watching = async {
			// why there was none to follow, said once and not each time it is
			// looked for again
			let mut said: Option<LinkRefusal> = None;
			loop {
				let refusal = self.watch_once(&world, &mut said).await.err();
				if let Some(refusal) = &refusal
					&& said.as_ref() != Some(refusal)
					&& let Err(err) = refusal.refuse(None)
				{
					warn!("{err}");
				}
				let wait = match (&refusal, self.dial.redials()) {
					// hung up on, and dialed again as soon as may be
					(None, true) => PtySessionDial::REDIAL,
					_ => self.look,
				};
				said = refusal;
				AsyncSpawner::idle(futures_lite::future::or(
					async {
						self.wake.1.recv().await.ok();
					},
					time_ext::sleep(wait),
				))
				.await;
			}
		};
		futures_lite::future::or(watching, async {
			self.left.1.recv().await.ok();
		})
		.await
	}

	/// Follows what whatever holds them lists, for as long as it does, what
	/// was `said` of it before no longer so.
	async fn watch_once(
		&self,
		world: &AsyncWorld,
		said: &mut Option<LinkRefusal>,
	) -> Result<(), LinkRefusal> {
		let listed = self.list(world).await?;
		*said = None;
		let Some((mut lines, held)) = listed else {
			return Ok(());
		};
		self.follow_all(world, held).await;
		while let Some(held) =
			AsyncSpawner::idle(lines.read.next::<Vec<HeldPtySession>>()).await?
		{
			self.follow_all(world, held).await;
		}
		Ok(())
	}

	/// What whatever holds them lists now, and the connection it goes on to
	/// list each change over. `None` where nobody answers, or it is cut off
	/// before it does.
	async fn list(
		&self,
		world: &AsyncWorld,
	) -> Result<Option<(PtySessionConnection, Vec<HeldPtySession>)>, LinkRefusal>
	{
		let Some((greeting, mut lines)) = self.dial.greet(world).await? else {
			return Ok(None);
		};
		if greeting.check(None).is_err() {
			return Err(LinkRefusal::Version(greeting));
		}
		if lines.write.send(&PtySessionAsk::Watch).await.is_err() {
			// it stops, having let go of the last it held, or is cut off
			return Ok(None);
		}
		let held = lines.read.next().await?;
		Ok(held.map(|held| (lines, held)))
	}

	/// Follows each of `held`, answering for each a channel closed once it is
	/// here.
	async fn follow_all(
		&self,
		world: &AsyncWorld,
		held: Vec<HeldPtySession>,
	) -> Vec<Receiver<()>> {
		let link = self.clone();
		world
			.with(move |world: &mut World| {
				held.into_iter()
					.map(|held| link.follow(world, held))
					.collect()
			})
			.await
	}
}
