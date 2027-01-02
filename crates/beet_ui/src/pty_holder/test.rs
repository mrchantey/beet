//! A holder and the runtimes showing its sessions, each a world of its own,
//! joined in memory: a replica is fed over anything that carries lines.
use super::pty_holder::HolderState;
use super::*;
use crate::prelude::*;
use crate::pty_view::pty_terminal::PtyUnseen;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// A holder with one scripted session of [`ada`]'s, and two runtimes.
struct Bench {
	holder: App,
	runtimes: [App; 2],
	script: ScriptedPty,
	held: HeldPtySession,
	/// Closed once the holder's process is gone, which cuts each connection
	/// and answers no dial.
	alive: (Sender<()>, Receiver<()>),
	/// Each connection there is, cut as it is dropped.
	connections: Arc<Mutex<Vec<Sender<()>>>>,
	/// Whether a dial finds a network to dial over.
	is_reached: Arc<AtomicBool>,
}

fn ada() -> Caller {
	Caller::Account(Did::parse("did:web:ada.example").unwrap())
}
fn bob() -> Caller {
	Caller::Account(Did::parse("did:web:bob.example").unwrap())
}

impl Bench {
	/// How long a machine kept busy is given to do what a free one does in
	/// milliseconds, short of a case's own limit so what it shows is told.
	const DEADLINE: Duration = Duration::from_secs(25);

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
			held: HeldPtySession { key, owner: ada() },
			alive: async_channel::bounded(1),
			connections: default(),
			is_reached: Arc::new(AtomicBool::new(true)),
		}
	}

	/// Dials the holder with no socket between.
	fn dial(&self) -> PtySessionDial {
		let holder = self.holder.world().resource::<AsyncWorld>().clone();
		let alive = self.alive.1.clone();
		let connections = self.connections.clone();
		let is_reached = self.is_reached.clone();
		PtySessionDial::new(move |_| {
			let holder = holder.clone();
			let alive = alive.clone();
			let connections = connections.clone();
			let is_reached = is_reached.clone();
			async move {
				while !is_reached.load(Ordering::Relaxed) {
					time_ext::sleep_millis(1).await;
				}
				if alive.is_closed() {
					return None.xok();
				}
				let (connection, cut) = async_channel::bounded::<()>(1);
				connections.lock().unwrap().push(connection);
				let (here, there) = PtySessionConnection::pair();
				holder
					.run_async(async move |world| {
						futures_lite::future::or(
							async {
								PtyHolder::answer(world, there).await.ok();
							},
							futures_lite::future::or(
								async {
									alive.recv().await.ok();
								},
								async {
									cut.recv().await.ok();
								},
							),
						)
						.await;
					})
					.await;
				Some(here).xok()
			}
		})
	}

	/// Shows `held` in the runtime at `index`.
	async fn follow(&mut self, index: usize, held: HeldPtySession) {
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

	/// Cuts every connection there is, the holder still there to dial.
	fn cut(&self) { self.connections.lock().unwrap().clear(); }

	/// Steps the holder alone, as if every runtime were cut off for a while.
	async fn step_holder(&mut self, times: usize) {
		for _ in 0..times {
			AsyncRunner::step(&mut self.holder).await;
		}
	}

	/// The runtime at `index` has the replica, and knows whether another's
	/// view holds its lease.
	fn is_leased_elsewhere(&mut self, index: usize) -> bool {
		let app = &mut self.runtimes[index];
		let replica = session(app).unwrap();
		app.world().entity(replica).contains::<LeaseElsewhere>()
	}

	/// Whether the holder knows of a view with the session's lease.
	fn is_leased(&mut self) -> bool {
		let held = session(&mut self.holder).unwrap();
		self.holder.world().entity(held).contains::<LeaseHolder>()
	}

	/// Steps every world until `is_met`.
	async fn until(
		&mut self,
		what: &str,
		is_met: impl FnMut(&mut Self) -> bool,
	) {
		let every = 0..self.runtimes.len();
		self.until_within(every, what, is_met).await
	}

	/// Steps the holder and the runtimes in `stepped` until `is_met`, the
	/// others as if they were cut off.
	async fn until_within(
		&mut self,
		stepped: core::ops::Range<usize>,
		what: &str,
		mut is_met: impl FnMut(&mut Self) -> bool,
	) {
		let deadline = Instant::now() + Self::DEADLINE;
		while !is_met(self) {
			if Instant::now() > deadline {
				panic!("never {what}: {:?}", self.screens());
			}
			AsyncRunner::step(&mut self.holder).await;
			for runtime in &mut self.runtimes[stepped.clone()] {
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

	/// Steps every world until the program is typed `text`, and nothing else.
	async fn until_typed(&mut self, text: &str) {
		let mut typed = self.typed().await;
		let deadline = Instant::now() + Self::DEADLINE;
		while typed.len() < text.len() && Instant::now() < deadline {
			self.step().await;
			typed.push_str(&self.typed().await);
		}
		typed.xpect_eq(text);
	}

	/// Steps every world once.
	async fn step(&mut self) {
		AsyncRunner::step(&mut self.holder).await;
		for runtime in &mut self.runtimes {
			AsyncRunner::step(runtime).await;
		}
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
#[beet_core::test(timeout_ms = 30_000)]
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
#[beet_core::test(timeout_ms = 30_000)]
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
	// so nobody else takes it for finding it free
	bench
		.until("told", |bench| bench.is_leased_elsewhere(1))
		.await;
	bench.is_leased_elsewhere(0).xpect_false();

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
	bench.until_typed("abc").await;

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
	bench
		.until("told", |bench| {
			bench.is_leased_elsewhere(0) && !bench.is_leased_elsewhere(1)
		})
		.await;
}

/// The only view of a session sizes it with no lease taken, whichever runtime
/// it is in, ie one started again after a crash. Where two show it the one typed
/// into does, and until then it stays as it was.
#[beet_core::test(timeout_ms = 30_000)]
async fn an_only_view_sizes_the_session() {
	let mut bench = Bench::new();
	for index in 0..2 {
		bench.follow(index, bench.held.clone()).await;
	}
	bench
		.until("here", |bench| {
			bench.runtimes.iter_mut().all(|app| session(app).is_some())
		})
		.await;
	// what each runtime's layout would offer
	let has_room = |bench: &mut Bench, index: usize, cols: u32, rows: u32| {
		let replica = session(&mut bench.runtimes[index]).unwrap();
		bench.runtimes[index]
			.world_mut()
			.entity_mut(replica)
			.insert(OfferedSize(UVec2::new(cols, rows)));
	};
	let size = |bench: &mut Bench| {
		let held = session(&mut bench.holder).unwrap();
		let size = *bench.holder.world().get::<PtySize>(held).unwrap();
		(size.cols(), size.rows())
	};
	// what the holder was told each has room for, in no order
	let rooms = |bench: &mut Bench| {
		let world = bench.holder.world_mut();
		let mut rooms = world
			.query::<&RemoteViewRoom>()
			.iter(world)
			.filter_map(|room| room.0)
			.map(|room| room.x)
			.collect::<Vec<_>>();
		rooms.sort();
		rooms
	};

	let first = bench.view(0, ada());
	has_room(&mut bench, 0, 30, 6);
	bench.until("sized", |bench| size(bench) == (30, 6)).await;
	bench.is_leased().xpect_false();
	// one cut off says so again
	bench.cut();
	bench
		.until("let go of", |bench| rooms(bench).is_empty())
		.await;
	bench
		.until("told again", |bench| rooms(bench) == [30])
		.await;

	// open in a second place
	let second = bench.view(1, ada());
	has_room(&mut bench, 1, 40, 8);
	bench.until("told", |bench| rooms(bench) == [30, 40]).await;
	bench.step().await;
	size(&mut bench).xpect_eq((30, 6));
	// which is then the only one
	let close = |bench: &mut Bench, index: usize, view: Entity| {
		bench.runtimes[index].world_mut().entity_mut(view).despawn();
	};
	close(&mut bench, 0, first);
	bench.until("sized", |bench| size(bench) == (40, 8)).await;

	// typed into, it decides, and leaves it so as it stops
	let first = bench.view(0, ada());
	bench.take(0, first);
	bench.until("sized", |bench| size(bench) == (30, 6)).await;
	bench.runtimes[0]
		.world_mut()
		.entity_mut(first)
		.remove::<LeaseHolderOf>();
	bench.until("free", |bench| !bench.is_leased()).await;
	for _ in 0..8 {
		bench.step().await;
	}
	rooms(&mut bench).xpect_eq(vec![30, 40]);
	size(&mut bench).xpect_eq((30, 6));

	// one closed as it is typed into takes its room with it
	bench.take(0, first);
	bench.until("leased", |bench| bench.is_leased()).await;
	close(&mut bench, 0, first);
	bench.until("sized", |bench| size(bench) == (40, 8)).await;
	rooms(&mut bench).xpect_eq(vec![40]);
	close(&mut bench, 1, second);
	bench
		.until("let go of", |bench| rooms(bench).is_empty())
		.await;
	size(&mut bench).xpect_eq((40, 8));
}

/// REGRESSION: what a runtime has room for was taken an update after the one
/// that heard of it, and a holder rests until it is next told something, so each
/// size came as the one after it was offered.
#[beet_core::test]
fn takes_a_room_as_it_is_told() {
	let mut bench = Bench::new();
	let held = session(&mut bench.holder).unwrap();
	let key = Rkey::from(*bench.held.key);
	bench.holder.update();
	let world = bench.holder.world_mut();
	let surface = world
		.spawn((SurfaceCaller(ada()), SurfaceRef::self_referential()))
		.id();
	let view = world.spawn((ChildOf(surface), View::new(key))).id();
	for (cols, rows) in [(30, 6), (40, 8)] {
		bench
			.holder
			.world_mut()
			.entity_mut(view)
			.insert(RemoteViewRoom(Some(UVec2::new(cols, rows))));
		bench.holder.update();
		let size = bench.holder.world().get::<PtySize>(held).unwrap();
		UVec2::new(size.cols().into(), size.rows().into())
			.xpect_eq(UVec2::new(cols, rows));
	}
}

/// What a view typed says the lease it was typed by: passed on only once
/// another runtime's view has it, it is refused, and what its view types as it
/// takes the lease back is not.
#[beet_core::test(timeout_ms = 30_000)]
async fn types_by_the_lease_it_was_typed_by() {
	let mut bench = Bench::new();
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
	let type_at = |bench: &Bench, session: Entity, text: &str| {
		bench.runtimes[0]
			.world()
			.get::<PtySessionProcess>(session)
			.unwrap()
			.try_write(text.to_string().into())
			.unwrap();
	};
	let replica = session(&mut bench.runtimes[0]).unwrap();
	// typed the moment it is taken, the holder yet to be told of that
	bench.take(0, first);
	type_at(&bench, replica, "a");
	bench.until_typed("a").await;
	bench
		.until("told", |bench| bench.is_leased_elsewhere(1))
		.await;

	// typed as another takes it, which its runtime has yet to be told
	let lease = |bench: &mut Bench| {
		let held = session(&mut bench.holder).unwrap();
		let world = bench.holder.world();
		world.get::<LeaseHolder>(held).map(LeaseHolder::view)
	};
	let before = lease(&mut bench);
	bench.take(1, second);
	bench
		.until_within(1..2, "taken", |bench| {
			lease(bench).is_some_and(|view| Some(view) != before)
		})
		.await;
	bench.holds(0, first).xpect_true();
	type_at(&bench, replica, "late");
	bench.until("lost", |bench| !bench.holds(0, first)).await;

	bench.take(0, first);
	let again = bench.ask(0, async |session| {
		PtySession::write(&session, "b".into()).await
	});
	bench.until("answered", |_| !again.is_empty()).await;
	again.try_recv().unwrap().unwrap();
	// and not what was typed late, which went before it
	bench.typed().await.xpect_eq("b");
}

/// Connections cut, however often, are each taken up where they were: what was
/// printed, the lease with its size and focus, and an ask not answered yet.
#[beet_core::test(timeout_ms = 30_000)]
async fn takes_up_a_cut_connection() {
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
	let view = bench.view(0, ada());
	bench.take(0, view);
	bench
		.until("leased", |bench| bench.is_leased_elsewhere(1))
		.await;

	for round in 1..=3u16 {
		bench.cut();
		// asked of a connection that is no more
		let size = PtySize::new(20 + round, 4 + round).unwrap();
		let answered = bench.ask(0, async move |session| {
			PtySession::resize(&session, size).await
		});
		bench.script.print(format!("\r\nround {round}"));
		bench.until_shown(&format!("round {round}")).await;
		bench.until("answered", |_| !answered.is_empty()).await;
		answered.try_recv().unwrap().unwrap();
		bench.holds(0, view).xpect_true();

		// a size its view then has room for is still its to give
		let replica = session(&mut bench.runtimes[0]).unwrap();
		let offered = PtySize::new(40 + round, 6).unwrap();
		bench.runtimes[0]
			.world_mut()
			.entity_mut(replica)
			.insert(OfferedSize(UVec2::new(40 + u32::from(round), 6)));
		bench
			.until("resized", |bench| {
				let session = session(&mut bench.holder).unwrap();
				bench.holder.world().get::<PtySize>(session) == Some(&offered)
			})
			.await;
		bench
			.until("told", |bench| bench.is_leased_elsewhere(1))
			.await;
	}
	// an end asked as it is cut off is an end all the same
	bench.cut();
	let replica = session(&mut bench.runtimes[0]).unwrap();
	let (told, ended) = async_channel::bounded(1);
	// asked by no task of the session's own, which goes with it
	bench.runtimes[0].world_mut().run_async(async move |world| {
		told.try_send(PtySession::end(&world.entity(replica)).await)
			.ok();
	});
	bench.until("ended", |_| !ended.is_empty()).await;
	ended.try_recv().unwrap().unwrap();
	session(&mut bench.holder).xpect_none();
}

/// The lease taken while the runtime that had it was cut off stays where it
/// was taken.
#[beet_core::test(timeout_ms = 30_000)]
async fn leaves_a_lease_taken_meanwhile() {
	let mut bench = Bench::new();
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
		.until("leased", |bench| bench.is_leased_elsewhere(1))
		.await;
	bench.cut();
	bench
		.until_within(0..0, "let go of", |bench| !bench.is_leased())
		.await;
	// asked for by another, who is back before the first is
	let replica = session(&mut bench.runtimes[1]).unwrap();
	bench.take(1, second);
	bench
		.until_within(1..2, "leased again", |bench| bench.is_leased())
		.await;
	bench.runtimes[1]
		.world()
		.entity(replica)
		.contains::<LeaseHolder>()
		.xpect_true();
	bench.until("lost", |bench| !bench.holds(0, first)).await;
	bench.holds(1, second).xpect_true();
}

/// So does one taken after the runtime cut off had its own view take it, which
/// the holder was never told of: how things then stood is not said late.
#[beet_core::test(timeout_ms = 30_000)]
async fn takes_no_lease_back_from_whoever_took_it_later() {
	let mut bench = Bench::new();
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
	// taken while nobody is there to be told
	bench.is_reached.store(false, Ordering::Relaxed);
	bench.cut();
	let replica = session(&mut bench.runtimes[0]).unwrap();
	bench
		.until("cut off", |bench| {
			let replica = bench.runtimes[0].world().entity(replica);
			replica.contains::<PtyReplicaCut>()
		})
		.await;
	bench.take(0, first);
	let late = bench.ask(0, async |session| {
		PtySession::write(&session, "late".into()).await
	});
	for _ in 0..8 {
		bench.step().await;
	}
	bench.is_reached.store(true, Ordering::Relaxed);
	bench.take(1, second);
	bench
		.until_within(1..2, "leased", |bench| bench.is_leased())
		.await;
	bench.until("lost", |bench| !bench.holds(0, first)).await;
	bench.holds(1, second).xpect_true();
	bench.until("answered", |_| !late.is_empty()).await;
	late.try_recv()
		.unwrap()
		.unwrap_err()
		.to_string()
		.xpect_contains("another view holds the lease");
	bench.typed().await.xpect_eq("");
}

/// What is typed by a take the holder has yet to hear of waits for it.
#[beet_core::test(timeout_ms = 30_000)]
async fn waits_for_the_take_it_was_typed_by() {
	let mut bench = Bench::new();
	let dial = bench.dial();
	let key = bench.held.key;
	let replica = Tid::now();
	let (answered, answer) = async_channel::bounded(1);
	let (take, taking) = async_channel::bounded::<()>(1);
	bench.runtimes[0].world_mut().run_async(async move |world| {
		let mut attached = dial
			.ask(&world, &PtySessionAsk::Attach {
				key,
				caller: ada(),
				replica,
				cursor: None,
				with_log: false,
			})
			.await
			.unwrap()
			.unwrap();
		attached.read.next::<AttachedEvent>().await.unwrap();
		let mut typing = dial
			.ask(&world, &PtySessionAsk::Write {
				key,
				caller: ada(),
				replica: Some(replica),
				take: Some(1),
			})
			.await
			.unwrap()
			.unwrap();
		typing.write.send(&WrittenBytes("a".into())).await.unwrap();
		taking.recv().await.ok();
		attached
			.write
			.send(&AttachedOp::TakeLease {
				take: 1,
				resumes: false,
			})
			.await
			.unwrap();
		answered
			.try_send(typing.read.next::<PtySessionAnswer<()>>().await.unwrap())
			.ok();
		// both stay open until the case is over
		core::future::pending::<()>().await;
	});
	bench
		.until("waited for", |bench| {
			let held = session(&mut bench.holder).unwrap();
			bench
				.holder
				.world()
				.entity(held)
				.contains::<pty_attachment::AwaitedTakes>()
		})
		.await;
	for _ in 0..8 {
		bench.step().await;
	}
	bench.typed().await.xpect_eq("");
	take.close();
	bench.until("answered", |_| !answer.is_empty()).await;
	answer.try_recv().unwrap().xpect_eq(Some(Ok(())));
	bench.typed().await.xpect_eq("a");
}

/// A replica cut off for longer than the holder's log keeps goes on from its
/// terminal as it stands, its log telling a reader of the gap.
#[beet_core::test(timeout_ms = 30_000)]
async fn goes_on_past_what_is_kept() {
	let mut bench = Bench::new();
	bench.script.print("before\r\n");
	bench.follow(0, bench.held.clone()).await;
	bench
		.until("here", |bench| session(&mut bench.runtimes[0]).is_some())
		.await;
	bench.until_shown("before").await;
	let replica = session(&mut bench.runtimes[0]).unwrap();
	let log = bench.runtimes[0]
		.world()
		.get::<PtyLog>(replica)
		.unwrap()
		.clone();
	bench.cut();
	let line = format!("{}\r\n", "x".repeat(18));
	let mut printed = 0;
	while printed < PtyLog::MIN_BOUND * 3 {
		let chunk = line.repeat(100);
		printed += chunk.len();
		bench.script.print(chunk);
		bench.step_holder(2).await;
	}
	bench.script.print("after");
	bench.step_holder(8).await;
	bench.until_shown("after").await;
	// far more than waits for a terminal nobody reads
	for _ in 0..PtyLog::MIN_BOUND / 1000 {
		bench.script.print(line.repeat(50));
	}
	bench.script.print("later");
	bench.until_shown("later").await;
	let held = session(&mut bench.holder).unwrap();
	let last = bench
		.holder
		.world()
		.get::<PtyLog>(held)
		.unwrap()
		.entries()
		.last_seq();
	log.entries().last_seq().xpect_eq(last);
}

/// REGRESSION: a runtime asked for a session another had opened a moment ago
/// answered that there was none, having looked once before.
#[beet_core::test(timeout_ms = 30_000)]
async fn finds_what_was_just_opened() {
	let mut bench = Bench::new();
	let link = PtySessionLink::new(bench.dial());
	for count in 1..3 {
		let (told, ready) = async_channel::bounded(1);
		let link = link.clone();
		bench.runtimes[0].world_mut().run_async(async move |world| {
			told.try_send(link.ready(&world, &ada()).await).ok();
		});
		bench.until("ready", |_| !ready.is_empty()).await;
		ready.try_recv().unwrap().unwrap();
		bench.runtimes[0]
			.world_mut()
			.with_state::<PtySessionQuery, _>(|sessions| {
				sessions.list(&ada()).len()
			})
			.xpect_eq(count);
		let (process, _) = ScriptedPty::new();
		PtySession::spawn(
			bench.holder.world_mut(),
			ada(),
			"another",
			PtySize::new(20, 4).unwrap(),
			PtyLog::MIN_BOUND,
			process,
		);
	}
}

/// A network cutting the first connection off before it lists any has not told
/// that there are none.
#[beet_core::test(timeout_ms = 30_000)]
async fn a_list_cut_off_is_asked_for_again() {
	let mut bench = Bench::new();
	let dial = bench.dial();
	let dialed = Arc::new(AtomicBool::new(false));
	let link = PtySessionLink::new(
		PtySessionDial::new(move |world| {
			let dial = dial.clone();
			let is_first = !dialed.swap(true, Ordering::Relaxed);
			async move {
				match is_first {
					true => Some(PtySessionConnection::pair().0).xok(),
					false => dial.dial(&world).await,
				}
			}
		})
		.with_redials(default()),
	);
	let (told, ready) = async_channel::bounded(1);
	let asked = link.clone();
	bench.runtimes[0].world_mut().run_async(async move |world| {
		told.try_send(asked.ready(&world, &ada()).await).ok();
	});
	bench.until("ready", |_| !ready.is_empty()).await;
	ready.try_recv().unwrap().unwrap();
	session(&mut bench.runtimes[0]).is_some().xpect_true();
	// what it follows is forgotten with it
	drop(link);
}

/// A holder of another version is refused naming whoever asks their own
/// sessions there, and how many are others'.
#[beet_core::test]
fn greets_whoever_asks_with_their_own() {
	let session = |owner: &Caller, command: &str| GreetedPtySession {
		key: "3mw72aaeuj22n".into(),
		owner: GreetedPtySession::owner_of(owner).unwrap(),
		command: command.into(),
	};
	let greeting = PtySessionGreeting {
		version: PtySessionGreeting::VERSION + 1,
		sessions: vec![
			session(&ada(), "vim"),
			session(&bob(), "top"),
			session(&Caller::Package, "make"),
		],
	};
	let refused = |caller: Option<&Caller>| {
		greeting.check(caller).unwrap_err().to_string()
	};
	refused(Some(&ada()))
		.xpect_contains("(`vim`), 2 of others'")
		.xnot()
		.xpect_contains("top");
	refused(None)
		.xpect_contains("(`top`)")
		.xpect_contains("(`make`)");
}

/// REGRESSION: a row marked as seen by a runtime yet to hear of a new width
/// counted rows nobody had seen, each mark after it being lower.
#[beet_core::test(timeout_ms = 30_000)]
async fn a_mark_of_another_width_is_passed_over() {
	let mut bench = Bench::new();
	let ask = PtySessionAsk::Attach {
		key: bench.held.key,
		caller: ada(),
		replica: Tid::parse("3mw72aaeuj22n").unwrap(),
		cursor: None,
		with_log: false,
	};
	let dial = bench.dial();
	let (hang_up, hung_up) = async_channel::bounded::<()>(1);
	bench.runtimes[0].world_mut().run_async(async move |world| {
		let mut lines = dial.ask(&world, &ask).await.unwrap().unwrap();
		for (row, cols) in [(9000, 40), (3, 20)] {
			let mark = AttachedOp::MarkSeen { row, cols };
			lines.write.send(&mark).await.unwrap();
		}
		hung_up.recv().await.ok();
	});
	let unseen = |bench: &mut Bench| {
		let held = session(&mut bench.holder).unwrap();
		**bench.holder.world().get::<PtyUnseen>(held).unwrap()
	};
	bench.until("marked", |bench| unseen(bench) > 0).await;
	unseen(&mut bench).xpect_eq(3);
	hang_up.close();
}

/// What was seen of a session is as much of it at every width, in its holder
/// and in the runtime showing it.
#[beet_core::test(timeout_ms = 30_000)]
async fn a_new_width_leaves_what_was_seen() {
	let mut bench = Bench::new();
	let rows = (0..60)
		.map(|number| format!("{number:02} is wider than ten\r\n"))
		.collect::<String>();
	bench.script.print(rows);
	bench.until_shown("59 is").await;
	bench.follow(0, bench.held.clone()).await;
	bench
		.until("here", |bench| session(&mut bench.runtimes[0]).is_some())
		.await;
	bench.view(0, ada());
	let unseen = |app: &mut App| {
		let session = session(app).unwrap();
		**app.world().get::<PtyUnseen>(session).unwrap()
	};
	bench
		.until("seen", |bench| unseen(&mut bench.holder) > 60)
		.await;
	// narrower, wider and narrower again, each told late to the other end
	for cols in [10, 40, 20, 40] {
		let held = session(&mut bench.holder).unwrap();
		PtySession::apply_size(
			&mut bench.holder.world_mut().entity_mut(held),
			PtySize::new(cols, 4).unwrap(),
		)
		.unwrap();
		bench.step_holder(3).await;
		bench
			.until("seen as wide", |bench| {
				let seen = unseen(&mut bench.holder);
				let held = session(&mut bench.holder).unwrap();
				let emulator =
					bench.holder.world().get::<TerminalEmulator>(held).unwrap();
				emulator.size().x == u32::from(cols)
					&& seen == emulator.cursor_row() + 1
					&& unseen(&mut bench.runtimes[0]) == seen
			})
			.await;
	}
}

/// What two runtimes say to each other, one of each message as it is written:
/// where one here is no longer written so, [`PtySessionGreeting::VERSION`] is
/// raised with it.
#[beet_core::test]
fn a_changed_message_is_another_version() {
	let key = PtySessionKey::parse("3mw72aaeuj22n").unwrap();
	let replica = Tid::parse("3mw72aaeuj22n").unwrap();
	let size = PtySize::new(20, 4).unwrap();
	let held = HeldPtySession { key, owner: ada() };
	let mut messages =
		vec![format!("version {}\n", PtySessionGreeting::VERSION)];
	let mut say = |message: Result<String>| messages.push(message.unwrap());
	say(json_lines_ext::to_line(&PtySessionGreeting {
		version: PtySessionGreeting::VERSION,
		sessions: vec![GreetedPtySession {
			key: key.to_string().into(),
			owner: GreetedPtySession::owner_of(&ada()).unwrap(),
			command: "bash".into(),
		}],
	}));
	for ask in [
		PtySessionAsk::EndAll,
		PtySessionAsk::Watch,
		PtySessionAsk::Open(HeldLaunch {
			owner: Caller::Package,
			command: "bash".into(),
			log_bytes: PtyLog::MIN_BOUND,
			launch: PtyLaunch {
				command: "bash".into(),
				args: vec!["-i".into()],
				cwd: None,
				envs: vec![("TERM".into(), TerminalEmulator::TERM.into())],
				size,
				place: Some(DescribedComponent {
					name: ReflectName::of::<PtySize>(),
					value: Value::from_serde(size).unwrap(),
				}),
			},
		}),
		PtySessionAsk::Start { size },
		PtySessionAsk::Attach {
			key,
			caller: bob(),
			replica,
			cursor: Some(7),
			with_log: true,
		},
		PtySessionAsk::Write {
			key,
			caller: Caller::Anonymous,
			replica: Some(replica),
			take: None,
		},
	] {
		say(json_lines_ext::to_line(&ask));
	}
	say(json_lines_ext::to_line(&vec![held]));
	say(json_lines_ext::to_line(&PtySessionAnswer::Ok(EndedAll {
		stops: true,
	})));
	say(json_lines_ext::to_line(&PtySessionAnswer::<()>::Err(
		"no".into(),
	)));
	say(json_lines_ext::to_line(&WrittenBytes("ls".into())));
	let entries = [
		PtyEvent::Output("beets".into()),
		PtyEvent::Resized(size),
		PtyEvent::Ended(PtyExit {
			code: Some(1),
			failure: Some("out of memory".into()),
		}),
	]
	.into_iter()
	.zip(1..)
	.map(|(event, seq)| PtyEntry { seq, event })
	.collect();
	for event in [
		AttachedEvent::Log { bound: 1 },
		AttachedEvent::Terminal(HeldTerminal {
			seq: 1,
			unseen: 2,
			command: "bash".into(),
			pid: Some(3),
			state: PtySessionState::Running,
			is_leased_elsewhere: false,
			snapshot: TerminalSnapshot {
				size,
				first_row: 5,
				output: "beets".into(),
				last_drawn: Some('s'),
			},
		}),
		AttachedEvent::Entries(entries),
		AttachedEvent::LeaseLost { take: 1 },
		AttachedEvent::LeaseElsewhere(true),
		AttachedEvent::Answered {
			ask: 1,
			answer: Ok(()),
		},
		AttachedEvent::Gone,
	] {
		say(json_lines_ext::to_line(&event));
	}
	for op in [
		AttachedOp::TakeLease {
			take: 1,
			resumes: false,
		},
		AttachedOp::GiveUpLease,
		AttachedOp::Offer(size),
		AttachedOp::SetFocus(true),
		AttachedOp::MarkSeen { row: 9, cols: 20 },
		AttachedOp::Ask {
			ask: 1,
			what: AttachedAsk::Resize(size),
		},
		AttachedOp::Ask {
			ask: 2,
			what: AttachedAsk::End,
		},
	] {
		say(json_lines_ext::to_line(&op));
	}
	messages.concat().trim().xpect_snapshot();
}

/// Whoever is not its owner is told of no session, types nothing to it, finds
/// none in a runtime showing it and takes no lease of it there.
#[beet_core::test(timeout_ms = 30_000)]
async fn refuses_another_caller() {
	let mut bench = Bench::new();
	bench
		.follow(0, HeldPtySession {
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
	// what every route asks before it does anything
	let key = bench.held.key;
	bench.runtimes[1]
		.world_mut()
		.with_state::<PtySessionQuery, _>(|sessions| {
			sessions.owned(&bob(), key).xpect_err();
			sessions.list(&bob()).xpect_empty();
			sessions.list(&ada()).len().xpect_eq(1);
		});
	// and past a runtime's own checks
	let dial = bench.dial();
	let (told, answer) = async_channel::bounded(1);
	bench.runtimes[1].world_mut().run_async(async move |world| {
		let ask = PtySessionAsk::Write {
			key,
			caller: bob(),
			replica: None,
			take: None,
		};
		let mut lines = dial.ask(&world, &ask).await.unwrap().unwrap();
		lines.write.send(&WrittenBytes("rm".into())).await.ok();
		told.try_send(lines.read.next::<PtySessionAnswer<()>>().await.unwrap())
			.ok();
	});
	bench.until("answered", |_| !answer.is_empty()).await;
	answer.try_recv().unwrap().xpect_none();
	bench.typed().await.xpect_eq("");
}

/// Ended through a replica the session goes from every world, and a program
/// that exits by itself says so in each.
#[beet_core::test(timeout_ms = 30_000)]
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
#[beet_core::test(timeout_ms = 30_000)]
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
