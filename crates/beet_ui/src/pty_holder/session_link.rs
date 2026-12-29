//! [`PtySessionLink`], a runtime's way to the sessions another holds.
use super::pty_replica::PtyReplica;
use super::pty_replica::ReplicaFeed;
use super::session_connection::*;
use super::session_messages::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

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
	/// Closed once every session there was is here, or why none is.
	settled: (Sender<()>, Receiver<()>),
	/// Wakes the task watching.
	wake: (Sender<()>, Receiver<()>),
	/// Closed once it is to watch no more.
	left: (Sender<()>, Receiver<()>),
	/// Why what holds them cannot be followed, `None` where it is or there is
	/// none.
	refusal: Arc<Mutex<Option<LinkRefusal>>>,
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
			settled: async_channel::bounded(1),
			wake: async_channel::bounded(1),
			left: async_channel::bounded(1),
			refusal: default(),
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

	fn refusal(&self) -> std::sync::MutexGuard<'_, Option<LinkRefusal>> {
		self.refusal.lock().unwrap_or_else(|err| err.into_inner())
	}

	/// Resolves once every session there was as this began is here, for
	/// `caller` to ask of theirs.
	///
	/// ## Errors
	/// Errors where what holds them does not answer or is of another version,
	/// naming the sessions of `caller`'s it keeps.
	pub async fn ready(&self, caller: &Caller) -> Result {
		if async_ext::timeout(Self::READY, self.settled.1.recv())
			.await
			.is_err()
		{
			match self.dial.delay() {
				Some(reason) => bevybail!(
					"what holds the PTY sessions has yet to show them: {}",
					reason.trim()
				),
				None => {
					bevybail!(
						"what holds the PTY sessions has yet to show them"
					)
				}
			}
		}
		let refusal = self.refusal().clone();
		refusal.map_or(OK, |refusal| refusal.refuse(Some(caller)))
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
			loop {
				let refusal = self.watch_once(&world).await.err();
				let wait = match (&refusal, self.dial.redials()) {
					// hung up on, and dialed again as soon as may be
					(None, true) => PtySessionDial::REDIAL,
					_ => self.look,
				};
				// one cut before it told of any has not told that there are none
				if refusal.is_some() || !self.dial.redials() {
					self.settle(refusal);
				}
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

	/// The sessions there are here, or are not for `refusal`.
	fn settle(&self, refusal: Option<LinkRefusal>) {
		let mut last = self.refusal();
		if let Some(refusal) = &refusal
			&& last.as_ref() != Some(refusal)
			&& let Err(err) = refusal.refuse(None)
		{
			// said once, not each time it is looked for again
			warn!("{err}");
		}
		*last = refusal;
		self.settled.0.close();
	}

	async fn watch_once(&self, world: &AsyncWorld) -> Result<(), LinkRefusal> {
		let Some((greeting, mut lines)) = self.dial.greet(world).await? else {
			return Ok(());
		};
		if greeting.check(None).is_err() {
			return Err(LinkRefusal::Version(greeting));
		}
		if lines.write.send(&PtySessionAsk::Watch).await.is_err() {
			// hung up on
			return Ok(());
		}
		while let Some(held) =
			AsyncSpawner::idle(lines.read.next::<Vec<HeldPtySession>>()).await?
		{
			let link = self.clone();
			let shown = world
				.with(move |world: &mut World| {
					held.into_iter()
						.map(|held| link.follow(world, held))
						.collect::<Vec<_>>()
				})
				.await;
			if !self.settled.0.is_closed() {
				for shown in shown {
					shown.recv().await.ok();
				}
			}
			self.settle(None);
		}
		Ok(())
	}
}
