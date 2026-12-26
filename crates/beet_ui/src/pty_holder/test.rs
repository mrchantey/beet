//! A holder and the runtimes showing its sessions, each a world of its own,
//! joined in memory: a replica is fed over anything that carries lines.
use super::pty_holder::HolderState;
use super::*;
use crate::prelude::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A holder with one scripted session of [`ada`]'s, and two runtimes.
struct Bench {
	holder: App,
	runtimes: [App; 2],
	script: ScriptedPty,
	held: HeldSession,
	/// Closed once the holder's process is gone, which cuts each connection
	/// and answers no dial.
	alive: (Sender<()>, Receiver<()>),
}

fn ada() -> Caller {
	Caller::Account(Did::parse("did:web:ada.example").unwrap())
}
fn bob() -> Caller {
	Caller::Account(Did::parse("did:web:bob.example").unwrap())
}

impl Bench {
	fn new() -> Self {
		let app = || {
			let mut app = App::new();
			app.install_types::<(
				AsyncPlugin,
				PtySessionPlugin,
				PtyHolderPlugin,
			)>();
			app
		};
		let mut holder = app();
		holder.insert_resource(HolderState::default());
		let (process, script) = ScriptedPty::new();
		let (_, key) = PtySession::spawn(
			holder.world_mut(),
			ada(),
			"script",
			PtySize::new(20, 4).unwrap(),
			PtyLog::MIN_BOUND,
			process,
		);
		Self {
			holder,
			runtimes: [app(), app()],
			script,
			held: HeldSession { key, owner: ada() },
			alive: async_channel::bounded(1),
		}
	}

	/// Dials the holder with no socket between.
	fn dial(&self) -> HolderDial {
		let holder = self.holder.world().resource::<AsyncWorld>().clone();
		let alive = self.alive.1.clone();
		HolderDial::new(move |_| {
			let holder = holder.clone();
			let alive = alive.clone();
			async move {
				if alive.is_closed() {
					bevybail!("no holder answers");
				}
				let (here, there) = HolderConnection::pair();
				holder
					.run_async(async move |world| {
						futures_lite::future::or(
							async {
								PtyHolder::answer(world, there).await.ok();
							},
							async {
								alive.recv().await.ok();
							},
						)
						.await;
					})
					.await;
				here.xok()
			}
		})
	}

	/// Shows `held` in the runtime at `index`.
	async fn follow(&mut self, index: usize, held: HeldSession) {
		let dial = self.dial();
		self.runtimes[index]
			.world_mut()
			.run_async(async move |world| {
				ReplicaFeed::new(world, dial, held)
					.with_log()
					.follow()
					.await
			});
	}

	/// Steps every world until `is_met`.
	async fn until(
		&mut self,
		what: &str,
		mut is_met: impl FnMut(&mut Self) -> bool,
	) {
		let deadline = Instant::now() + Duration::from_secs(4);
		while !is_met(self) {
			if Instant::now() > deadline {
				panic!("never {what}: {:?}", self.screens());
			}
			AsyncRunner::step(&mut self.holder).await;
			for runtime in &mut self.runtimes {
				AsyncRunner::step(runtime).await;
			}
		}
	}

	/// What each world's terminal of the session shows, the holder's first.
	fn screens(&mut self) -> Vec<Option<Vec<String>>> {
		core::iter::once(&mut self.holder)
			.chain(&mut self.runtimes)
			.map(|app| {
				let session = session(app)?;
				app.world()
					.get::<CellGrid>(session)?
					.buffer()
					.render_plain()
					.lines()
					.map(|row| row.trim_end().to_string())
					.collect::<Vec<_>>()
					.xsome()
			})
			.collect()
	}

	/// Steps until every world showing the session shows what the holder's
	/// does, `needle` among it.
	async fn until_shown(&mut self, needle: &str) {
		self.until(needle, |bench| {
			let screens = bench.screens();
			screens[0]
				.as_ref()
				.is_some_and(|rows| rows.join("\n").contains(needle))
				&& screens
					.iter()
					.flatten()
					.all(|rows| Some(rows) == screens[0].as_ref())
		})
		.await
	}

	/// A view of the session in the runtime at `index`, with `caller` at its
	/// surface.
	fn view(&mut self, index: usize, caller: Caller) -> Entity {
		let key = Rkey::from(*self.held.key);
		let world = self.runtimes[index].world_mut();
		let surface = world
			.spawn((SurfaceCaller(caller), SurfaceRef::self_referential()))
			.id();
		let view = world
			.spawn((ChildOf(surface), PtyView, View::new(key)))
			.id();
		world.flush();
		view
	}

	/// What `ask` answers of the session in the runtime at `index`.
	fn ask<Fut>(
		&mut self,
		index: usize,
		ask: impl 'static + Send + FnOnce(AsyncEntity) -> Fut,
	) -> Receiver<Result>
	where
		Fut: 'static + Send + Future<Output = Result>,
	{
		let app = &mut self.runtimes[index];
		let replica = session(app).unwrap();
		let (answer, answered) = async_channel::bounded(1);
		app.world_mut().commands().entity(replica).queue_async(
			async move |session| {
				answer.try_send(ask(session).await).ok();
			},
		);
		answered
	}

	fn take(&mut self, index: usize, view: Entity) {
		let world = self.runtimes[index].world_mut();
		world
			.with_state::<LeaseQuery, _>(|mut leases| {
				let caller = leases.caller(view);
				leases.take(view, &caller)
			})
			.unwrap();
		world.flush();
	}

	fn holds(&self, index: usize, view: Entity) -> bool {
		self.runtimes[index]
			.world()
			.entity(view)
			.contains::<LeaseHolderOf>()
	}

	/// All the program was typed since this was last asked.
	async fn typed(&mut self) -> String {
		let mut typed = String::new();
		while let Some(Some(bytes)) =
			futures_lite::future::poll_once(self.script.typed()).await
		{
			typed.push_str(core::str::from_utf8(&bytes).unwrap());
		}
		typed
	}
}

fn session(app: &mut App) -> Option<Entity> {
	app.world_mut()
		.query_filtered::<Entity, With<PtySession>>()
		.iter(app.world())
		.next()
}

/// A replica over a connection in memory shows what its session does from the
/// moment it is made, a question answered once, by the holder.
#[beet_core::test]
async fn shows_what_the_holder_does() {
	let mut bench = Bench::new();
	bench.script.print("\x1b[31mone\x1b[m\r\ntwo\r\n\x1b[3");
	bench.until_shown("two").await;
	bench.follow(0, bench.held.clone()).await;
	bench
		.until("here", |bench| session(&mut bench.runtimes[0]).is_some())
		.await;
	// the sequence open as it was made ends there as well
	bench.script.print("2mthree\x1b[6n");
	bench.until_shown("three").await;
	bench.follow(1, bench.held.clone()).await;
	bench
		.until("here", |bench| session(&mut bench.runtimes[1]).is_some())
		.await;
	bench.script.print("\r\nfour\r\nfive");
	bench.until_shown("five").await;
	bench.typed().await.xpect_eq("\x1b[3;6R");

	// each log keeps all that was printed, whenever its replica was made
	let mut logs = Vec::new();
	for app in core::iter::once(&mut bench.holder).chain(&mut bench.runtimes) {
		let session = session(app).unwrap();
		let log = app.world().get::<PtyLog>(session).unwrap().clone();
		logs.push(log.entries().after(0).await.unwrap());
	}
	logs[0][0].seq.xpect_eq(1);
	logs[1].xpect_eq(logs[0].clone());
	logs[2].xpect_eq(logs[0].clone());

	// its colors and its history are the session's too
	let snapshots = core::iter::once(&mut bench.holder)
		.chain(&mut bench.runtimes)
		.map(|app| {
			let session = session(app).unwrap();
			app.world()
				.get::<TerminalEmulator>(session)
				.unwrap()
				.snapshot()
		})
		.collect::<Vec<_>>();
	snapshots[0].xpect_eq(snapshots[1].clone());
	snapshots[0].xpect_eq(snapshots[2].clone());
}

/// One view types whichever runtime it is in, and sizes the terminal: the
/// lease is one across them all.
#[beet_core::test]
async fn one_runtime_types_at_a_time() {
	let mut bench = Bench::new();
	bench.script.print("ready");
	for index in 0..2 {
		bench.follow(index, bench.held.clone()).await;
	}
	bench
		.until("here", |bench| {
			bench.runtimes.iter_mut().all(|app| session(app).is_some())
		})
		.await;
	let first = bench.view(0, ada());
	let second = bench.view(1, ada());
	bench.take(0, first);
	bench
		.until("leased", |bench| {
			let session = session(&mut bench.holder).unwrap();
			bench.holder.world().get::<LeaseHolder>(session).is_some()
		})
		.await;
	bench.holds(0, first).xpect_true();

	let replica = session(&mut bench.runtimes[0]).unwrap();
	bench.runtimes[0]
		.world_mut()
		.entity_mut(replica)
		.insert(OfferedSize(UVec2::new(30, 6)));
	bench
		.until("resized", |bench| {
			let size = PtySize::new(30, 6).unwrap();
			core::iter::once(&mut bench.holder)
				.chain(&mut bench.runtimes)
				.all(|app| {
					let session = session(app).unwrap();
					app.world().get::<PtySize>(session) == Some(&size)
				})
		})
		.await;

	// typed through the replica, in order
	for text in ["a", "b", "c"] {
		bench.runtimes[0]
			.world()
			.get::<PtySessionProcess>(replica)
			.unwrap()
			.try_write(text.into())
			.unwrap();
	}
	let mut typed = String::new();
	while typed != "abc" {
		AsyncRunner::step(&mut bench.holder).await;
		AsyncRunner::step(&mut bench.runtimes[0]).await;
		typed.push_str(&bench.typed().await);
	}

	// a write and a size are answered once the holder has them
	let size = PtySize::new(31, 7).unwrap();
	let answered = bench.ask(0, async move |session| {
		PtySession::write(&session, "d".into()).await?;
		PtySession::resize(&session, size).await
	});
	bench.until("answered", |_| !answered.is_empty()).await;
	answered.try_recv().unwrap().unwrap();
	bench.typed().await.xpect_eq("d");
	let held = session(&mut bench.holder).unwrap();
	bench
		.holder
		.world()
		.get::<PtySize>(held)
		.xpect_eq(Some(&size));

	bench.take(1, second);
	bench.until("lost", |bench| !bench.holds(0, first)).await;
	bench.holds(1, second).xpect_true();
}

/// Whoever is not its owner is told of no session, and a view of theirs in a
/// runtime showing it takes no lease of it.
#[beet_core::test]
async fn refuses_another_caller() {
	let mut bench = Bench::new();
	bench
		.follow(0, HeldSession {
			owner: bob(),
			..bench.held.clone()
		})
		.await;
	bench.follow(1, bench.held.clone()).await;
	bench
		.until("here", |bench| session(&mut bench.runtimes[1]).is_some())
		.await;
	session(&mut bench.runtimes[0]).xpect_none();
	let view = bench.view(1, bob());
	bench.runtimes[1]
		.world_mut()
		.with_state::<LeaseQuery, _>(|mut leases| {
			let caller = leases.caller(view);
			leases.take(view, &caller)
		})
		.xpect_err();
}

/// Ended through a replica the session goes from every world, and a program
/// that exits by itself says so in each.
#[beet_core::test]
async fn ends_everywhere() {
	let mut bench = Bench::new();
	bench.follow(0, bench.held.clone()).await;
	bench
		.until("here", |bench| session(&mut bench.runtimes[0]).is_some())
		.await;
	bench.script.print("bye");
	bench.script.exit(3);
	bench.until_shown("ended with 3").await;
	// and to a runtime which finds it so
	bench.follow(1, bench.held.clone()).await;

	bench
		.until("ended", |bench| {
			bench.runtimes.iter_mut().all(|app| {
				let Some(session) = session(app) else {
					return false;
				};
				matches!(
					app.world().get::<PtySessionState>(session),
					Some(PtySessionState::Ended { exit, .. })
						if exit.code == Some(3)
				)
			})
		})
		.await;
	bench.until_shown("ended with 3").await;
	// a write is refused rather than lost
	let answered = bench.ask(1, async |session| {
		PtySession::write(&session, "late".into()).await
	});
	bench.until("answered", |_| !answered.is_empty()).await;
	answered
		.try_recv()
		.unwrap()
		.unwrap_err()
		.to_string()
		.xpect_contains("has ended");

	let replica = session(&mut bench.runtimes[0]).unwrap();
	bench.runtimes[0]
		.world_mut()
		.commands()
		.entity(replica)
		.queue_async(async |session| PtySession::end(&session).await);
	bench
		.until("gone", |bench| {
			session(&mut bench.holder).is_none()
				&& bench.runtimes.iter_mut().all(|app| session(app).is_none())
		})
		.await;
}

/// A holder gone without a word leaves each replica saying so.
#[beet_core::test]
async fn says_its_holder_is_gone() {
	let mut bench = Bench::new();
	bench.script.print("still here");
	bench.follow(0, bench.held.clone()).await;
	bench
		.until("here", |bench| {
			bench.screens()[1]
				.as_ref()
				.is_some_and(|rows| rows[0] == "still here")
		})
		.await;
	bench.alive.0.close();
	bench
		.until("told", |bench| {
			bench.screens()[1]
				.as_ref()
				.is_some_and(|rows| rows.concat().contains("gone"))
		})
		.await;
	// and lets it be removed
	let replica = session(&mut bench.runtimes[0]).unwrap();
	bench.runtimes[0]
		.world_mut()
		.commands()
		.entity(replica)
		.queue_async(async |session| PtySession::end(&session).await);
	bench
		.until("removed", |bench| session(&mut bench.runtimes[0]).is_none())
		.await;
}
