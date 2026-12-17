//! [`FetchWorld`]: an entry's world built once and driven a request at a
//! time by a host that hands it each fetch, a Cloudflare Worker's isolate or
//! a browser's service worker, held in a [`FetchSlot`].
use crate::prelude::*;
use beet_core::exports::SendWrapper;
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
/// run their actions in, under these rules:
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
/// store.insert(&fwd_path!("main.bsx"), "<Router><Status/></Router>").await?;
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
/// `static` of its own: the world, built on its first request, behind the
/// lock a request holds while it has it, so a host handed fetches
/// concurrently answers them one at a time and builds one world. A host
/// driving two worlds (a Worker's, and its objects' apart from it) keeps
/// two slots, so a request holding one never waits on the other.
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
/// 	store.insert(&fwd_path!("main.bsx"), "<Router><Status/></Router>").await?;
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
	/// The world, held by the request whose turn it is.
	world: async_lock::Mutex<Option<SendWrapper<FetchWorld>>>,
	/// The requests waiting a [`polled`](Self::polled) turn, in arrival
	/// order.
	queue: std::sync::Mutex<TurnQueue>,
}

impl FetchSlot {
	/// An empty slot, its world built on its first turn.
	pub const fn new() -> Self {
		Self {
			world: async_lock::Mutex::new(None),
			queue: std::sync::Mutex::new(TurnQueue {
				next: 0,
				waiting: VecDeque::new(),
			}),
		}
	}

	/// Wait for a turn with the slot's world.
	pub async fn lock(&self) -> FetchTurn<'_> {
		FetchTurn(self.world.lock().await)
	}

	/// A turn with the slot's world polled every `interval` on the caller's
	/// own timer, for a host that must wait on its own events rather than
	/// on another request's release, ie a Worker, whose runtime cancels as
	/// hung a request waiting on nothing of its own. Turns are granted in
	/// the order they were asked for, so a burst is answered first come
	/// first served and no request starves behind the ones polling luckier,
	/// each waiting no longer than the turns ahead of it (a runtime key's
	/// hold bounds that wait, [`RuntimeKeySignature::HOLD_SECS`]).
	pub async fn polled(&self, interval: Duration) -> FetchTurn<'_> {
		let ticket = TurnTicket::take(&self.queue);
		loop {
			if ticket.is_next()
				&& let Some(world) = self.world.try_lock()
			{
				return FetchTurn(world);
			}
			time_ext::sleep(interval).await;
		}
	}
}

/// The tickets of a [`FetchSlot`]'s polled turns.
struct TurnQueue {
	/// The ticket handed out next.
	next: u64,
	/// The tickets still waiting, oldest first.
	waiting: VecDeque<u64>,
}

/// A place in a [`TurnQueue`], left as it drops: on its turn, or when the
/// request waiting is cancelled.
struct TurnTicket<'a> {
	queue: &'a std::sync::Mutex<TurnQueue>,
	ticket: u64,
}

impl<'a> TurnTicket<'a> {
	/// Join the back of `queue`.
	fn take(queue: &'a std::sync::Mutex<TurnQueue>) -> Self {
		let mut tickets = queue.lock().unwrap_or_else(|err| err.into_inner());
		let ticket = tickets.next;
		tickets.next += 1;
		tickets.waiting.push_back(ticket);
		Self { queue, ticket }
	}

	/// Whether every ticket ahead of this one has had its turn.
	fn is_next(&self) -> bool {
		self.queue
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.waiting
			.front() == Some(&self.ticket)
	}
}

impl Drop for TurnTicket<'_> {
	fn drop(&mut self) {
		self.queue
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.waiting
			.retain(|ticket| *ticket != self.ticket);
	}
}

/// A request's turn with a [`FetchSlot`]'s world, released on drop.
pub struct FetchTurn<'a>(
	async_lock::MutexGuard<'a, Option<SendWrapper<FetchWorld>>>,
);

impl FetchTurn<'_> {
	/// The slot's world, `None` until built.
	pub fn world(&mut self) -> Option<&mut FetchWorld> {
		self.0.as_mut().map(|world| &mut **world)
	}

	/// Settle the slot's world, where it is built, then release the turn. A
	/// request's turn spans its settle, so the work its exchange left in
	/// flight finishes before the next turn's exchange drives the world: in a
	/// Worker each request's I/O runs in its own request's context, which
	/// workerd requires of every stream and body.
	pub async fn settle(mut self) {
		if let Some(world) = self.world() {
			world.settle().await;
		}
	}

	/// The slot's world, built with `build` on its first turn. A build that
	/// fails leaves the slot empty, so the next turn builds again.
	pub async fn get_or_build(
		&mut self,
		build: impl AsyncFnOnce() -> Result<FetchWorld>,
	) -> Result<&mut FetchWorld> {
		let world = match self.0.take() {
			Some(world) => world,
			None => SendWrapper::new(build().await?),
		};
		Ok(&mut **self.0.insert(world))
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
	pub async fn build(mut app: App, resolved: ResolvedEntry) -> Result<Self> {
		// `init` runs plugin `finish`/`cleanup`, so deferred setup lands
		// before the build; the runner never runs.
		app.init();
		let mut world = core::mem::take(app.world_mut());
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
	<Status/>
	<ServerIslands/>
	<ServePackage/>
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
		serves(HttpMethod::Get, &IslandScript::src()).xpect_false();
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
