//! [`FetchWorld`]: an entry's world built once and driven a request at a
//! time by a host that hands it each fetch, a Cloudflare Worker's isolate or
//! a browser's service worker, held in a [`FetchSlot`].
use crate::prelude::*;
use beet_core::exports::SendWrapper;
use beet_core::exports::futures_lite;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use std::collections::VecDeque;

/// An entry's world, built once per isolate and driven per request through
/// the same `entity.exchange(request) -> Response` seam every server uses.
///
/// A fetch host never runs the `App`'s update loop: it is handed one request
/// at a time and answers each, so the `App` gets a runner that returns at once
/// ([`FetchRuntimePlugin`]) and the world is driven only while it answers.
/// The entry loads held [`Inert`], so the servers it declares stay down,
/// the host being the server, and a [`RequestHost`], so what a request does
/// as it is answered (its analytics event) is live. The host keeps it in a
/// [`FetchSlot`], and [`settles`](Self::settle) it after each answer, since
/// the world runs only while driven: a task the request left in flight would
/// otherwise wait for a later request, or be lost with the isolate.
///
/// ## More than one world
/// A host may stand several, ie a Worker's and the one its Durable Objects
/// run their actions in, or a role's own where one is held long
/// ([`FetchSlot::with_worlds`]), under these rules:
/// - **A world is a disposable copy of a release.** Anything two worlds must
///   agree on lives in a store both reach, never in a world: an
///   `<InMemoryTableStore/>` declared by the entry is a different store in
///   each.
/// - **Every world is the same release and the same plugins.** The one
///   difference is [`DurableObjectWorld`], whose table stores refuse, since
///   an action calling its own object would otherwise wait on itself forever.
/// - **One [`FetchSlot`] per role**, so a request never waits on a world that
///   is waiting on it.
/// - **The process is shared**: the env vars and [`BootstrapConfig`] are the
///   same for every world, so neither can tell one from another.
///
// an entry's source loads only where there is a compiler
#[cfg_attr(feature = "compile", doc = "```")]
#[cfg_attr(not(feature = "compile"), doc = "```no_run")]
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_router::prelude::*;
/// # async_ext::block_on(async {
/// let store = BlobStore::temp();
/// store.insert(&fwd_path!("main.bsx"), r#"<Router><Route path="status" {Status}/></Router>"#).await?;
/// let mut app = App::new();
/// app.add_plugins((AsyncPlugin, RouterPlugin, FetchRuntimePlugin));
/// let resolved = ResolvedEntry::source(store, fwd_path!("main.bsx"));
/// let mut fetch_world = FetchWorld::build(app, resolved).await?;
/// fetch_world
/// 	.exchange(Request::get("/status"))
/// 	.await
/// 	.status()
/// 	.xpect_eq(StatusCode::OK);
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
pub struct FetchWorld {
	/// The built entry world.
	world: World,
	/// The router exchanges dispatch to.
	host: Entity,
	/// The entry's own url space, its commands where its root is a
	/// `CliServer`, else the host.
	commands: Entity,
}

/// Where a fetch host keeps a [`FetchWorld`] between requests, in a
/// `static` of its own: the world, built on its first request, held by the
/// request whose turn it is, so a host handed fetches concurrently answers
/// them one at a time and builds one world. A host driving two worlds (a
/// Worker's, and its objects' apart from it) keeps two slots, so a request
/// holding one never waits on the other.
///
/// A request may be answered only once another has been, ie a PDS passing one
/// on to a runtime that reads from that PDS to answer it, so a host that waits
/// on what may call it back holds several worlds
/// ([`with_worlds`](Self::with_worlds)): where every turn has lasted
/// [`LONG`](Self::LONG) the next is given one of its own.
///
/// Turns are granted in arrival order to requests that prove they are
/// alive by polling on their own timers, never by a drop: a host may
/// abandon a request's future without dropping it, as a Worker does a
/// request whose client disconnects or whose `waitUntil` runs out, so a
/// release run only on drop would hold every later request forever. A
/// waiter silent for [`STALE`](Self::STALE) loses its place, and a turn
/// whose [`Heartbeat`] is silent as long is taken over: the next turn gets
/// no world and builds one, the abandoned world dropped if its turn ever
/// ends.
///
/// `World` is `!Send` on wasm and a fetch host is single threaded, so the
/// world is held in a [`SendWrapper`]: a slot is touched from the thread
/// that built its world.
///
// an entry's source loads only where there is a compiler
#[cfg_attr(feature = "compile", doc = "```")]
#[cfg_attr(not(feature = "compile"), doc = "```no_run")]
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # use beet_router::prelude::*;
/// static SLOT: FetchSlot = FetchSlot::new();
/// # async_ext::block_on(async {
/// let mut turn = SLOT.lock().await;
/// turn.world().is_none().xpect_true();
/// turn.get_or_build(async || {
/// 	let store = BlobStore::temp();
/// 	store.insert(&fwd_path!("main.bsx"), r#"<Router><Route path="status" {Status}/></Router>"#).await?;
/// 	let mut app = App::new();
/// 	app.add_plugins((AsyncPlugin, RouterPlugin, FetchRuntimePlugin));
/// 	FetchWorld::build(app, ResolvedEntry::source(store, fwd_path!("main.bsx"))).await
/// })
/// .await?;
/// turn.world().is_some().xpect_true();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
pub struct FetchSlot {
	/// How long a waiter or a turn may go unheard before it is presumed
	/// abandoned.
	stale: Duration,
	/// The most worlds held at once.
	worlds: usize,
	/// The worlds, the turns holding them and the requests waiting.
	state: std::sync::Mutex<SlotState>,
}

impl FetchSlot {
	/// How long a waiter or a turn goes unheard before it is presumed
	/// abandoned: longer than any stretch a busy single threaded host runs
	/// one request without yielding, so a live request is never passed over.
	pub const STALE: Duration = Duration::from_secs(10);

	/// How long a turn lasts before the next is given a world of its own,
	/// where the slot holds several: longer than an answer usually takes, so a
	/// burst of requests builds none it did not need.
	pub const LONG: Duration = Duration::from_millis(250);

	/// How often [`lock`](Self::lock) polls for its turn.
	pub const INTERVAL: Duration = Duration::from_millis(1);

	/// An empty slot, its world built on its first turn.
	pub const fn new() -> Self { Self::with_stale(Self::STALE) }

	/// An empty slot presuming a request abandoned after `stale` unheard.
	pub const fn with_stale(stale: Duration) -> Self {
		Self {
			stale,
			worlds: 1,
			state: std::sync::Mutex::new(SlotState {
				idle: Vec::new(),
				held: Vec::new(),
				generation: 0,
				next_ticket: 0,
				waiting: VecDeque::new(),
			}),
		}
	}

	/// Hold up to `worlds` at once, each past the first built where every one
	/// before it has been held for [`LONG`](Self::LONG). For a host whose
	/// worlds are copies of one release, never one whose world is told what no
	/// other is ([`FetchWorld::land_account`]).
	pub const fn with_worlds(mut self, worlds: usize) -> Self {
		self.worlds = worlds;
		self
	}

	/// Wait for a turn with the slot's world, polled every
	/// [`INTERVAL`](Self::INTERVAL).
	pub async fn lock(&self) -> FetchTurn<'_> {
		self.polled(Self::INTERVAL).await
	}

	/// A turn with the slot's world polled every `interval` on the caller's
	/// own timer, so a host whose runtime cancels as hung a request waiting
	/// on nothing of its own (a Worker) never sees one, and a burst is
	/// answered first come first served, no request starving behind the ones
	/// polling luckier.
	pub async fn polled(&self, interval: Duration) -> FetchTurn<'_> {
		let ticket = Ticket {
			slot: self,
			ticket: self.state().join(),
		};
		loop {
			if let Some(turn) = self.try_turn(ticket.ticket) {
				return turn;
			}
			time_ext::sleep(interval).await;
		}
	}

	/// The turn for `ticket` if it is next and a world is free or due it, having
	/// passed over whatever ahead of it went unheard.
	fn try_turn(&self, ticket: u64) -> Option<FetchTurn<'_>> {
		let now = Instant::now();
		let mut state = self.state();
		state.forget_stale(now, self.stale);
		// passed over while unheard, ie a host starved of cpu: wait again
		if !state.waiting.iter().any(|waiter| waiter.ticket == ticket) {
			state.waiting.push_back(Waiter { ticket, heard: now });
		}
		for waiter in state.waiting.iter_mut() {
			if waiter.ticket == ticket {
				waiter.heard = now;
			}
		}
		if state.waiting.front()?.ticket != ticket
			|| !state.has_turn(now, self.worlds)
		{
			return None;
		}
		state.waiting.pop_front();
		state.generation += 1;
		let generation = state.generation;
		state.held.push(HeldTurn {
			generation,
			began: now,
			beat: now,
		});
		Some(FetchTurn {
			slot: self,
			generation,
			world: state.idle.pop(),
		})
	}

	fn state(&self) -> std::sync::MutexGuard<'_, SlotState> {
		self.state.lock().unwrap_or_else(|err| err.into_inner())
	}
}

/// What a [`FetchSlot`] holds between and during turns.
struct SlotState {
	/// The worlds no turn holds.
	idle: Vec<SendWrapper<FetchWorld>>,
	/// The turns, each holding a world or building one.
	held: Vec<HeldTurn>,
	/// The turn granted last, so a turn taken over releases nothing.
	generation: u64,
	/// The ticket handed out next.
	next_ticket: u64,
	/// The requests waiting, oldest first.
	waiting: VecDeque<Waiter>,
}

impl SlotState {
	/// Join the back of the queue.
	fn join(&mut self) -> u64 {
		let ticket = self.next_ticket;
		self.next_ticket += 1;
		self.waiting.push_back(Waiter {
			ticket,
			heard: Instant::now(),
		});
		ticket
	}

	/// Whether a turn may begin: a world is free, none stands yet, or all have
	/// been held long and fewer than `worlds` do.
	fn has_turn(&self, now: Instant, worlds: usize) -> bool {
		!self.idle.is_empty()
			|| self.held.is_empty()
			|| (self.held.len() < worlds
				&& self.held.iter().all(|turn| {
					now.saturating_duration_since(turn.began) >= FetchSlot::LONG
				}))
	}

	/// The turn of `generation`, `None` once it was taken over.
	fn turn_mut(&mut self, generation: u64) -> Option<&mut HeldTurn> {
		self.held
			.iter_mut()
			.find(|turn| turn.generation == generation)
	}

	/// Pass over every waiter and turn unheard for `stale`, a turn's world lost
	/// with it.
	fn forget_stale(&mut self, now: Instant, stale: Duration) {
		self.waiting.retain(|waiter| {
			now.saturating_duration_since(waiter.heard) < stale
		});
		self.held
			.retain(|turn| now.saturating_duration_since(turn.beat) < stale);
	}
}

/// A [`FetchTurn`] not yet over.
struct HeldTurn {
	generation: u64,
	/// When it was granted.
	began: Instant,
	/// When it last beat.
	beat: Instant,
}

/// A place in a [`FetchSlot`]'s queue, left as it drops, on its turn or
/// when its request is cancelled; a request abandoned undropped is passed
/// over once [`STALE`](FetchSlot::STALE).
struct Ticket<'a> {
	slot: &'a FetchSlot,
	ticket: u64,
}

impl Drop for Ticket<'_> {
	fn drop(&mut self) {
		self.slot
			.state()
			.waiting
			.retain(|waiter| waiter.ticket != self.ticket);
	}
}

/// A request waiting a turn.
struct Waiter {
	ticket: u64,
	/// When it last polled.
	heard: Instant,
}

/// A request's turn with a [`FetchSlot`]'s world, its world returned to the
/// slot as it drops, unless the slot took the turn over meanwhile.
pub struct FetchTurn<'a> {
	slot: &'a FetchSlot,
	generation: u64,
	world: Option<SendWrapper<FetchWorld>>,
}

impl<'a> FetchTurn<'a> {
	/// The slot's world, `None` until built.
	pub fn world(&mut self) -> Option<&mut FetchWorld> {
		self.world.as_mut().map(|world| &mut **world)
	}

	/// What keeps this turn alive while it awaits work of its own.
	pub fn heartbeat(&self) -> Heartbeat<'a> {
		Heartbeat {
			slot: self.slot,
			generation: self.generation,
		}
	}

	/// Settle the slot's world, where it is built, then release the turn,
	/// beating throughout. A request's turn spans its settle, so the work its
	/// exchange left in flight finishes before the next turn's exchange
	/// drives the world: in a Worker each request's I/O runs in its own
	/// request's context, which workerd requires of every stream and body.
	pub async fn settle(mut self) {
		let heartbeat = self.heartbeat();
		if let Some(world) = self.world() {
			heartbeat.during(world.settle()).await;
		}
	}

	/// The slot's world, built with `build` on its first turn, or the first
	/// after one was taken over. A build that fails leaves the slot empty, so
	/// the next turn builds again.
	pub async fn get_or_build(
		&mut self,
		build: impl AsyncFnOnce() -> Result<FetchWorld>,
	) -> Result<&mut FetchWorld> {
		let world = match self.world.take() {
			Some(world) => world,
			None => SendWrapper::new(self.heartbeat().during(build()).await?),
		};
		Ok(&mut **self.world.insert(world))
	}
}

impl Drop for FetchTurn<'_> {
	fn drop(&mut self) {
		let mut state = self.slot.state();
		// a turn taken over drops its world, the slot having given it up
		if state.turn_mut(self.generation).is_some() {
			state.held.retain(|turn| turn.generation != self.generation);
			state.idle.extend(self.world.take());
		}
	}
}

/// Proof a [`FetchTurn`] is alive, given while it awaits work of its own,
/// ie an exchange awaiting a bucket or an object: a turn silent for the
/// slot's [`STALE`](FetchSlot::STALE) is presumed abandoned and taken over.
#[derive(Clone, Copy)]
pub struct Heartbeat<'a> {
	slot: &'a FetchSlot,
	generation: u64,
}

impl Heartbeat<'_> {
	/// Await `work`, beating every [`INTERVAL`](FetchSlot::INTERVAL) on the
	/// caller's own timer until it completes.
	pub async fn during<F: Future>(self, work: F) -> F::Output {
		let beat = async {
			loop {
				self.beat();
				time_ext::sleep(FetchSlot::INTERVAL).await;
			}
		};
		futures_lite::future::or(work, beat).await
	}

	fn beat(&self) {
		if let Some(turn) = self.slot.state().turn_mut(self.generation) {
			turn.beat = Instant::now();
		}
	}
}

impl FetchWorld {
	/// Build `app` and load `resolved` into its world, held [`Inert`] and
	/// settled, so the documents its instances load have landed before the first
	/// request. The host is the url space that serves pages, beneath any
	/// command routes the entry declares (a `CliServer` root's `serve`).
	///
	/// ## Errors
	/// Errors when the entry does not load or declares no [`Router`].
	pub async fn build(app: App, resolved: ResolvedEntry) -> Result<Self> {
		Self::load(Self::world_of(app), resolved).await
	}

	/// [`build`](Self::build) for a host that is one person's alone, ie a browser
	/// extension's background, what the device keeps of them opened first
	/// ([`open_user`](entry_build::open_user)).
	///
	/// ## Errors
	/// Errors as [`build`](Self::build) does, and where that does not open.
	pub async fn build_for_user(
		app: App,
		resolved: ResolvedEntry,
	) -> Result<Self> {
		let mut world = Self::world_of(app);
		world
			.run_async_local_then(async |world| {
				entry_build::open_user(&world).await
			})
			.await?;
		Self::load(world, resolved).await
	}

	/// The world of `app`, taken from it: `init` runs plugin
	/// `finish`/`cleanup`, so deferred setup lands before the build, and the
	/// runner never runs.
	fn world_of(mut app: App) -> World {
		app.init();
		core::mem::take(app.world_mut())
	}

	async fn load(mut world: World, resolved: ResolvedEntry) -> Result<Self> {
		let root = entry_build::load_entry_owned(&mut world, resolved).await?;
		let host = world.run_system_cached_with::<_, Result<Entity>, _, _>(
			find_router,
			root,
		)??;
		let commands = world
			.run_system_cached_with(Self::outermost_router, root)?
			.unwrap_or(host);
		Self {
			world,
			host,
			commands,
		}
		.xok()
	}

	/// The built world.
	pub fn world_mut(&mut self) -> &mut World { &mut self.world }

	/// Whether this world answers `parts`: a read (`GET` or `HEAD`) whose
	/// route renders a page. Everything else is another's to answer, a
	/// mount of blobs or assets, a channel, a route only a server has
	/// (`/status`), any request but a read, and a path no route matches.
	pub fn serves(&self, parts: &RequestParts) -> bool {
		matches!(parts.method(), HttpMethod::Get | HttpMethod::Head)
			&& RouteTree::of(&self.world, self.host)
				.ok()
				.and_then(|tree| tree.find(parts.path()))
				.is_some_and(|node| {
					node.is_scene()
						&& node
							.method
							.is_none_or(|method| method == HttpMethod::Get)
				})
	}

	/// Follow the package: read its record again and, where it moved,
	/// relink and reload every instance of what changed, settled before the next
	/// request is answered. A record that cannot be read leaves the world as
	/// it is, so an offline host keeps answering from what it holds.
	pub async fn follow(&mut self) {
		PackageWatchPlugin::changed_above(&mut self.world, self.host);
		loop {
			TemplatePending::settle_owned(&mut self.world).await;
			if PackageWatchPlugin::is_settled(&mut self.world) {
				return;
			}
			AsyncRunner::tick(&self.world).await;
		}
	}

	/// Answer as `account`'s, or a visitor's, from the next request on, whose
	/// records the device keeps apart: call [`follow`](Self::follow) after,
	/// which settles what is read again.
	pub fn land_account(&mut self, account: UserAccount) {
		account.land(&mut self.world.global_mut());
	}

	/// Answer `request` through the host's router.
	pub async fn exchange(&mut self, request: Request) -> Response {
		self.world.entity_mut(self.host).exchange(request).await
	}

	/// Answer `request` through the entry's own url space, the commands of
	/// a `CliServer` root, which no fetch reaches: how a host runs what a
	/// timer invokes, as a function launched on a command does, ie a Worker's
	/// cron trigger running `analytics/rollup`. An entry with no commands
	/// answers through the host.
	pub async fn exchange_command(&mut self, request: Request) -> Response {
		self.world.entity_mut(self.commands).exchange(request).await
	}

	/// The host's router and what runs the world for as long as it is polled,
	/// where a host keeps a world running rather than handing it each fetch, ie
	/// a browser extension's background. Each exchange with the router is its
	/// own, so none waits behind another.
	pub fn into_running(mut self) -> (AsyncEntity, impl Future<Output = ()>) {
		let router = self.world.resource::<AsyncWorld>().entity(self.host);
		(router, async move {
			let spawner = self.world.resource::<AsyncSpawner>().clone();
			AsyncRunner::poll_and_update(
				spawner,
				|| self.world.update_local(),
				core::future::pending::<()>(),
			)
			.await
		})
	}

	/// The url space nearest `root`, at or under it, breadth first.
	fn outermost_router(
		In(root): In<Entity>,
		trees: Query<(), With<RouteTree>>,
		children: Query<&Children>,
	) -> Option<Entity> {
		let mut queue = alloc::collections::VecDeque::from([root]);
		while let Some(entity) = queue.pop_front() {
			if trees.contains(entity) {
				return Some(entity);
			}
			queue.extend(children.get(entity).into_iter().flatten());
		}
		None
	}

	/// Drive the tasks the last exchange left in flight until the world
	/// idles, ie the analytics push an observer spawned, so each lands with
	/// the request that caused it. A host calls it once it has answered, a
	/// Worker under `waitUntil`, so the visitor never waits on it.
	pub async fn settle(&mut self) {
		AsyncRunner::settle_async_tasks(&mut self.world).await;
	}
}

/// Makes an [`App`] a [`FetchWorld`]'s: a runner that returns at once, since
/// a fetch host drives the world per request and a schedule loop would block
/// its one thread. Added after the plugins that install a runner, since the
/// last runner set wins.
#[derive(Debug, Default, Clone, Copy)]
pub struct FetchRuntimePlugin;

impl Plugin for FetchRuntimePlugin {
	fn build(&self, app: &mut App) { app.set_runner(|_app| AppExit::Success); }
}

#[cfg(all(test, feature = "compile", feature = "markdown"))]
mod test {
	use super::*;

	/// A fetch world over a store holding `files`, its entry `main.bsx`.
	async fn fetch_world(files: &[(&str, &str)]) -> (FetchWorld, BlobStore) {
		let store = test_package::store(files).await;
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, RouterPlugin, FetchRuntimePlugin));
		let resolved =
			ResolvedEntry::source(store.clone(), fwd_path!("main.bsx"));
		(FetchWorld::build(app, resolved).await.unwrap(), store)
	}

	const ENTRY: &str = r#"<Router>
	<Route path="status" {Status}/>
	<ServerIslands/>
	<Route path="package" {ServePackage}/>
	<Route path="/" {FixedPage}><p>home</p></Route>
	<RoutesFolder src="pages"/>
</Router>"#;

	/// A world answers a read of a page it routes, and leaves the rest to
	/// the network: a route only a server has, a blob mount, a write, a path
	/// it routes nowhere, and every request of a server island, its content
	/// and its script, which only the origin builds.
	#[beet_core::test]
	async fn serves_its_pages_alone() {
		let (fetch_world, _) =
			fetch_world(&[("main.bsx", ENTRY), ("pages/about.md", "# About")])
				.await;
		let serves = |method: HttpMethod, path: &str| {
			fetch_world.serves(&RequestParts::new(method, Url::coerce(path)))
		};
		serves(HttpMethod::Get, "/").xpect_true();
		serves(HttpMethod::Get, "/about").xpect_true();
		serves(HttpMethod::Head, "/about").xpect_true();
		serves(HttpMethod::Get, "/status").xpect_false();
		serves(HttpMethod::Get, "/package/main.bsx").xpect_false();
		serves(HttpMethod::Post, "/about").xpect_false();
		serves(HttpMethod::Get, "/nowhere").xpect_false();
		serves(HttpMethod::Get, "/_server-islands/about/visits").xpect_false();
		serves(HttpMethod::Get, &IslandScript::library_src()).xpect_false();
		serves(HttpMethod::Post, "/_server-islands/visits").xpect_false();
	}

	/// A page waiting on a frame's work, an inspector's first aim, is
	/// answered with it done and its form filled, though a fetch host runs
	/// no update loop and renders no input.
	///
	/// REGRESSION: beet.org's service worker served the color schemes
	/// page's every picker empty, its world installing no form plugin.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn answers_a_page_waiting_on_a_frame() {
		let (mut fetch_world, _) = fetch_world(&[(
			"main.bsx",
			r##"<Router {Theme{color:"#9c1f4a"}}>
	<Route path="/" {FixedPage}><ComponentInspector component="Theme"/></Route>
</Router>"##,
		)])
		.await;
		let text = fetch_world
			.exchange(Request::get("/"))
			.await
			.text()
			.await
			.unwrap();
		text.xpect_contains("Applies to")
			.xpect_contains(r##"value="#9c1f4a""##);
	}

	/// The analytics events of `world`'s package tables.
	async fn recorded(world: &mut World) -> Vec<AnalyticsEvent> {
		let store = world
			.query_filtered::<&TableStore, With<PackageTableStore>>()
			.single(world)
			.unwrap()
			.clone();
		AnalyticsStore::new(store).day(Date::today()).await.unwrap()
	}

	/// An entry recording every request it answers to its package tables.
	const RECORDING: &str = r#"<Router {(AnalyticsMiddleware, AnalyticsConfig)}>
	<InMemoryTableStore {PackageTableStore}/>
	<Route path="/" {FixedPage}><p>home</p></Route>
</Router>"#;

	/// A request a fetch world answers records its event to the package
	/// tables once the world settles, while the same entry loaded for an
	/// export records none.
	///
	/// REGRESSION: a fetch world loaded its entry [`Inert`] alone, so its
	/// analytics config attached no store and every event was dropped.
	#[beet_core::test]
	async fn records_what_it_answers() {
		let (mut fetch_world, _) =
			fetch_world(&[("main.bsx", RECORDING)]).await;
		fetch_world
			.exchange(Request::get("/"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		fetch_world.settle().await;
		let events = recorded(fetch_world.world_mut()).await;
		events.len().xpect_eq(1);
		events[0].path.as_str().xpect_eq("/");

		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = entry_build::test_package::load_own_files_as(
			&mut world,
			&[("main.bsx", RECORDING)],
			(Inert, PackageStore),
		)
		.await;
		let router = world
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		world.entity_mut(router).exchange(Request::get("/")).await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		recorded(&mut world).await.xpect_empty();
	}

	/// A world follows its package: once a compile moves the record, the
	/// next request after a follow is answered from what it moved to, a page
	/// it did not route before among it.
	#[beet_core::test]
	async fn follows_a_moved_record() {
		let (mut fetch_world, store) =
			fetch_world(&[("main.bsx", ENTRY), ("pages/about.md", "# About")])
				.await;
		fetch_world
			.exchange(Request::get("/about"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("About");
		store
			.insert(&fwd_path!("pages/notes.md"), "# Notes")
			.await
			.unwrap();
		store
			.insert(&fwd_path!("pages/about.md"), "# About us")
			.await
			.unwrap();
		test_package::recompile(fetch_world.world_mut(), &store).await;
		fetch_world.follow().await;
		fetch_world
			.exchange(Request::get("/about"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("About us");
		fetch_world
			.serves(&RequestParts::new(HttpMethod::Get, Url::coerce("/notes")))
			.xpect_true();
	}

	/// A command is answered through the entry's own url space, which no
	/// fetch reaches, and a page through the host beneath it: a timer runs
	/// what a visitor never can.
	#[beet_core::test]
	async fn answers_a_command_no_fetch_reaches() {
		let entry = r#"<Router>
	<Redirect path="job" redirect="/done"/>
	<Route path="serve">
		<Router>
			<RoutesFolder src="pages"/>
		</Router>
	</Route>
</Router>"#;
		let (mut fetch_world, _) =
			fetch_world(&[("main.bsx", entry), ("pages/about.md", "# About")])
				.await;
		fetch_world
			.exchange_command(Request::get("/job"))
			.await
			.status()
			.xpect_eq(StatusCode::MOVED_PERMANENTLY);
		fetch_world
			.exchange(Request::get("/job"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
		fetch_world
			.exchange(Request::get("/about"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("About");
	}

	/// A polled turn goes to the request that asked first, however often a
	/// later one polls: an unlucky request on a busy Worker otherwise waits
	/// without bound.
	#[beet_core::test]
	async fn grants_polled_turns_in_arrival_order() {
		let slot = FetchSlot::new();
		let order = std::cell::RefCell::new(Vec::new());
		let held = slot.lock().await;
		let first = async {
			let _turn = slot.polled(Duration::from_millis(20)).await;
			order.borrow_mut().push("first");
		};
		let second = async {
			let _turn = slot.polled(Duration::from_millis(1)).await;
			order.borrow_mut().push("second");
		};
		let release = async {
			time_ext::sleep_millis(5).await;
			drop(held);
		};
		async_ext::join3(first, second, release).await;
		order.into_inner().xpect_eq(vec!["first", "second"]);
	}

	/// A request answered only once another has been is no deadlock where the
	/// slot holds several worlds: a turn lasting long lets the next begin, no
	/// more of them than the slot holds, and a short one lets none.
	#[beet_core::test]
	async fn a_long_turn_lets_another_begin() {
		// asked at a given instant, since a loaded machine may sleep past any
		let begins = |slot: &FetchSlot, turn: usize, after: Duration| {
			let state = slot.state();
			state.has_turn(state.held[turn].began + after, slot.worlds)
		};
		let instant = Duration::from_millis(1);
		let slot = FetchSlot::new().with_worlds(2);
		let first = slot.lock().await;
		begins(&slot, 0, FetchSlot::LONG - instant).xpect_false();
		begins(&slot, 0, FetchSlot::LONG).xpect_true();
		let second = first.heartbeat().during(slot.lock()).await;
		// both are held long, and no third is stood
		begins(&slot, 1, FetchSlot::LONG * 2).xpect_false();
		drop(first);
		begins(&slot, 0, FetchSlot::LONG).xpect_true();
		drop(second);

		let alone = FetchSlot::new();
		let _held = alone.lock().await;
		begins(&alone, 0, FetchSlot::LONG * 2).xpect_false();
	}

	/// A request cancelled while it waits leaves the queue, so the next
	/// still has its turn.
	#[beet_core::test]
	async fn a_cancelled_wait_leaves_the_queue() {
		let slot = FetchSlot::new();
		let held = slot.lock().await;
		async_ext::timeout(
			Duration::from_millis(5),
			slot.polled(Duration::from_millis(1)),
		)
		.await
		.is_err()
		.xpect_true();
		drop(held);
		async_ext::timeout(
			Duration::from_secs(1),
			slot.polled(Duration::from_millis(1)),
		)
		.await
		.is_ok()
		.xpect_true();
	}

	/// A waiter its host abandoned undropped, ie a Worker request whose
	/// client disconnected, is passed over once silent, so the queue behind
	/// it still moves.
	#[beet_core::test]
	async fn an_abandoned_wait_is_passed_over() {
		let slot = FetchSlot::with_stale(Duration::from_millis(50));
		let held = slot.lock().await;
		let mut abandoned = Box::pin(slot.polled(Duration::from_millis(1)));
		futures_lite::future::poll_once(&mut abandoned).await;
		core::mem::forget(abandoned);
		drop(held);
		async_ext::timeout(
			Duration::from_secs(1),
			slot.polled(Duration::from_millis(1)),
		)
		.await
		.is_ok()
		.xpect_true();
	}

	/// A turn its host abandoned undropped is taken over once silent, the
	/// next turn starting with no world.
	#[beet_core::test]
	async fn a_silent_turn_is_taken_over() {
		let slot = FetchSlot::with_stale(Duration::from_millis(50));
		core::mem::forget(slot.lock().await);
		async_ext::timeout(
			Duration::from_secs(1),
			slot.polled(Duration::from_millis(1)),
		)
		.await
		.unwrap()
		.world()
		.is_none()
		.xpect_true();
	}

	/// A turn beating while it works is never taken over, however long the
	/// work, judged by the times it was heard rather than by racing the clock.
	#[beet_core::test]
	async fn a_beating_turn_keeps_its_world() {
		let slot = FetchSlot::new();
		let turn = slot.lock().await;
		let heard = || slot.state().held[0].beat;
		let granted = heard();
		// work that ends only once the turn is heard again
		let work = async {
			while heard() == granted {
				time_ext::sleep(FetchSlot::INTERVAL).await;
			}
		};
		async_ext::timeout(FetchSlot::STALE, turn.heartbeat().during(work))
			.await
			.is_ok()
			.xpect_true();
		// a turn silent since it was granted would be forgotten here
		let mut state = slot.state();
		state.forget_stale(granted + FetchSlot::STALE, FetchSlot::STALE);
		state.held.is_empty().xpect_false();
	}

	/// A turn taken over returns nothing as it ends: the slot is the newer
	/// turn's.
	#[beet_core::test]
	async fn a_turn_taken_over_returns_nothing() {
		let (fetch_world, _) = fetch_world(&[("main.bsx", ENTRY)]).await;
		let slot = FetchSlot::with_stale(Duration::from_millis(20));
		let mut silent = slot.lock().await;
		silent
			.get_or_build(async move || fetch_world.xok())
			.await
			.unwrap();
		let mut newer = slot.polled(Duration::from_millis(1)).await;
		newer.world().is_none().xpect_true();
		drop(newer);
		drop(silent);
		slot.lock().await.world().is_none().xpect_true();
	}

	/// A turn spans its settle: the next polled turn comes only once the
	/// work the last exchange left in flight has landed.
	#[beet_core::test]
	async fn the_next_turn_waits_for_the_settle() {
		let (fetch_world, _) = fetch_world(&[("main.bsx", ENTRY)]).await;
		let slot = FetchSlot::new();
		let mut turn = slot.lock().await;
		let landed =
			std::sync::Arc::new(core::sync::atomic::AtomicBool::new(false));
		let task_landed = landed.clone();
		turn.get_or_build(async move || fetch_world.xok())
			.await
			.unwrap()
			.world_mut()
			.run_async(async move |_| {
				time_ext::sleep_millis(5).await;
				task_landed.store(true, core::sync::atomic::Ordering::SeqCst);
			});
		let next = async {
			let _turn = slot.polled(Duration::from_millis(1)).await;
			landed.load(core::sync::atomic::Ordering::SeqCst)
		};
		async_ext::join3(turn.settle(), next, async {})
			.await
			.1
			.xpect_true();
	}
}
