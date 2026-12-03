//! [`FetchWorld`]: an entry's world built once and driven a request at a
//! time by a host that hands it each fetch, a Cloudflare Worker's isolate or
//! a browser's service worker.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use core::cell::RefCell;

/// An entry's world, built once per isolate and driven per request through
/// the same `entity.exchange(request) -> Response` seam every server uses.
///
/// A fetch host never runs the app's schedule loop: it is handed one request
/// at a time and answers each, so the app gets a runner that returns at once
/// ([`FetchRuntimePlugin`]) and the world is driven only while it answers.
/// The entry loads held [`Inert`], so the servers it declares stay down,
/// the host being the server.
///
/// The built world lives in a per-isolate cell ([`take`](Self::take),
/// [`put`](Self::put)), taken out for an exchange so it can be borrowed
/// across the await. `World` is `!Send` on wasm and a fetch host is single
/// threaded, so the cell is a thread local.
///
/// ```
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
	/// The version of the entry blob the world was built from, which a host
	/// rebuilding on a moved entry compares, `None` where it keeps none.
	version: Option<BlobVersion>,
}

thread_local! {
	/// The per-isolate built world, reused across requests.
	static FETCH_WORLD: RefCell<Option<FetchWorld>> = const { RefCell::new(None) };
}

/// Held while a request has the world out of its cell, so a host handed
/// fetches concurrently answers them one at a time and builds one world.
static FETCH_LOCK: async_lock::Mutex<()> = async_lock::Mutex::new(());

impl FetchWorld {
	/// Build `app` and load `resolved` into its world, held [`Inert`] and
	/// settled, so the documents its uses load have landed before the first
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
		Self {
			world,
			host,
			version: None,
		}
		.xok()
	}

	/// Record the version of the entry blob the world was built from.
	pub fn with_version(mut self, version: Option<BlobVersion>) -> Self {
		self.version = version;
		self
	}

	/// The version of the entry blob the world was built from.
	pub fn version(&self) -> Option<&BlobVersion> { self.version.as_ref() }

	/// The built world.
	pub fn world_mut(&mut self) -> &mut World { &mut self.world }

	/// Wait for this isolate's turn with the world: a host holds the guard
	/// from before it [takes](Self::take) the world until after it
	/// [puts](Self::put) it back.
	pub async fn lock() -> async_lock::MutexGuard<'static, ()> {
		FETCH_LOCK.lock().await
	}

	/// Take the per-isolate world out of its cell, if built. The caller puts
	/// it back ([`put`](Self::put)) once it has answered, holding the
	/// [`lock`](Self::lock) throughout.
	pub fn take() -> Option<Self> {
		FETCH_WORLD.with(|slot| slot.borrow_mut().take())
	}

	/// Put a built world back in the per-isolate cell for the next request.
	pub fn put(self) {
		FETCH_WORLD.with(|slot| *slot.borrow_mut() = Some(self));
	}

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
	/// relink and reload every use of what changed, settled before the next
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
	<ServeBlobs prefix="package"/>
	<Route path="/" {FixedPage}><p>home</p></Route>
	<RoutesDir src="pages"/>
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
}
