//! [`BrowserHost`]: an entry served as the binary serves it, driven in a real
//! tab with trusted input.
use super::*;
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::webdriver::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use beet_ui::prelude::PreBoot;
use bevy::input::keyboard::Key;
use core::ops::ControlFlow;
use core::ops::Deref;
use core::ops::DerefMut;

/// A served example in a driven tab: the entry built and served as the
/// binary serves it, its declared `<HttpServer>` on an OS port, the tab's
/// console and responses collected. Derefs to the [`PageHarness`], so the
/// whole webdriver surface (auto-waiting finds, trusted input, async
/// matchers) is reachable for a case inspecting what only a browser can.
///
/// Its page loads boot the same entry in the tab, so a case also reads the
/// runtime's console: what the DOM host adopted, replaced and patched when
/// it painted ([`painted`](Self::painted)). An entry serving a service worker
/// registers it from its pages, so a case also reads what reached the origin
/// at all ([`origin_requests`](Self::origin_requests)), and takes the origin
/// away to see the page offline ([`stop_server`](Self::stop_server)).
pub struct BrowserHost {
	/// The driven tab.
	pub page: PageHarness,
	console: Collector<ConsoleEntry>,
	responses: Collector<ResponseEvent>,
	/// Everything the console has said since the last page load, streamed as
	/// it arrives for the person watching.
	pub log: String,
	/// Every error or warning the console has reported since the tab opened,
	/// whatever the load, which [`close`](SurfaceHost::close) refuses on.
	faults: Vec<String>,
	/// The store the entry was built from, so a case reads back what the
	/// server persisted.
	pub store: BlobStore,
	/// The path of every request the origin answered, in order.
	origin: Store<Vec<String>>,
}

impl Deref for BrowserHost {
	type Target = PageHarness;
	fn deref(&self) -> &Self::Target { &self.page }
}

impl DerefMut for BrowserHost {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.page }
}

impl BrowserHost {
	/// How long a case waits for the tab to paint: the runtime fetched,
	/// instantiated and booted through the served package store, generous
	/// for a loaded host.
	const PAINT_DEADLINE: Duration = Duration::from_secs(120);
	/// How long a wait for text polls before it fails.
	const TEXT_DEADLINE: Duration = Duration::from_secs(30);
	/// How long a case waits on the tab's runtime or worker doing what it
	/// was asked, a write, a recolor, a worker's warm read: seconds of a
	/// debug runtime's computing, generous for a loaded host.
	pub const WORK_DEADLINE: Duration = Duration::from_secs(60);
	/// Says on the console what a page's policy refuses it, which a browser tells
	/// the page alone, so [`close`](SurfaceHost::close) refuses a page breaking
	/// its own.
	const REPORT_REFUSALS: &'static str = "() => document.addEventListener(\
		'securitypolicyviolation', (ev) => console.warn(\
		`the page's policy refused ${ev.effectiveDirective} ${ev.blockedURI} ${ev.sample}`))";
	/// The attribute a gesture marks the element it found with, so the
	/// trusted click aims at exactly that one.
	const TARGET: &'static str = "data-surface-target";

	/// Serve the entry at `entry` within `store` and open a tab on nothing
	/// yet, its collectors attached, so the first page load is watched from
	/// its first byte. `command` is the route serving the pages of an entry
	/// that is its own CLI (`serve`), empty for an entry whose root is its
	/// server. Fails unless every runtime the entry's package declares is
	/// built into `store`, naming the verb building it.
	pub async fn serve(
		store: impl BlobProvider + Component + Clone,
		entry: &str,
		command: &str,
	) -> Self {
		Self::serve_with(store, entry, command, default()).await
	}

	/// [`serve`](Self::serve) in a browser launched with `opts`, ie scripts
	/// disabled.
	pub async fn serve_with(
		store: impl BlobProvider + Component + Clone,
		entry: &str,
		command: &str,
		opts: NewSessionOptions,
	) -> Self {
		Self::serve_app(store, entry, command, default(), opts, |_| {}).await
	}

	/// [`serve`](Self::serve) in the browser `driver` drives.
	pub async fn serve_in(
		driver: Driver,
		store: impl BlobProvider + Component + Clone,
		entry: &str,
		command: &str,
	) -> Self {
		Self::serve_app(store, entry, command, driver, default(), |_| {}).await
	}

	/// [`serve`](Self::serve) with `plugins` beside the router, the ones the
	/// binary serving the entry adds, so a declaration only they register
	/// (a deploy block designating the package's tables) means there what it
	/// means under `beet`.
	pub async fn serve_with_plugins<M>(
		store: impl BlobProvider + Component + Clone,
		entry: &str,
		command: &str,
		plugins: impl 'static + Send + bevy::app::Plugins<M>,
	) -> Self {
		Self::serve_in_with_plugins(default(), store, entry, command, plugins)
			.await
	}

	/// [`serve_with_plugins`](Self::serve_with_plugins) in the browser
	/// `driver` drives.
	pub async fn serve_in_with_plugins<M>(
		driver: Driver,
		store: impl BlobProvider + Component + Clone,
		entry: &str,
		command: &str,
		plugins: impl 'static + Send + bevy::app::Plugins<M>,
	) -> Self {
		Self::serve_app(store, entry, command, driver, default(), move |app| {
			app.add_plugins(plugins);
		})
		.await
	}

	/// Serve as [`serve`](Self::serve) does, `setup` building on the `App`
	/// after the router.
	async fn serve_app(
		store: impl BlobProvider + Component + Clone,
		entry: &str,
		command: &str,
		driver: Driver,
		opts: NewSessionOptions,
		setup: impl 'static + Send + FnOnce(&mut App),
	) -> Self {
		Self::require_runtimes(BlobStore::new(store.clone()), entry).await;
		let origin = Store::new_vec();
		let page = Self::serve_entry(
			store.clone(),
			entry,
			command,
			origin,
			driver,
			opts,
			setup,
		)
		.await;
		Self::watching(page, BlobStore::new(store), origin).await
	}

	/// Another browser with nothing of this one's, on nothing yet, whose pages
	/// are the same server's: what a second person, or the same one on another
	/// machine, sees of it. The server goes with the host that started it, so
	/// close the other first.
	pub async fn another_browser(&self) -> Self {
		let page = self.page.another_browser(default()).await.unwrap();
		Self::watching(page, self.store.clone(), self.origin).await
	}

	/// The tab of `page`, all it says and is answered kept from now on.
	async fn watching(
		page: PageHarness,
		store: BlobStore,
		origin: Store<Vec<String>>,
	) -> Self {
		page.add_preload_script(Self::REPORT_REFUSALS)
			.await
			.unwrap();
		let console = page.console().await.unwrap();
		let responses = page.responses().await.unwrap();
		Self {
			page,
			console,
			responses,
			log: String::new(),
			faults: Vec::new(),
			store,
			origin,
		}
	}

	/// Panic unless every file of every browser runtime the package of
	/// `entry` declares is in `store`, naming the verb building the missing
	/// one, so a case fails on a missing build rather than on a page that
	/// never boots. A native runtime (the server a deploy ships) is no tab's
	/// to boot, so its build is not required.
	async fn require_runtimes(store: BlobStore, entry: &str) {
		let parsers = DocParsers::of(&RouterPlugin.into_world());
		let entry = FwdPath::new(entry).unwrap();
		let (entry, runtimes) =
			PackageCompiler::declared_runtimes(&parsers, &store, &entry)
				.await
				.unwrap();
		let package = entry.parent().unwrap_or_default();
		for runtime in runtimes
			.0
			.into_iter()
			.filter(|runtime| !runtime.platform.is_native())
		{
			for file in runtime.files() {
				let file = package.join(&file);
				if !store.exists(&file).await.unwrap_or_default() {
					panic!(
						"missing runtime build `{file}` in `{}`, run `beet build-runtimes <package> --name={}`",
						store.describe(),
						runtime.name
					);
				}
			}
		}
	}

	/// The registration of the binary serving an entry, the primary the binary
	/// spawns: no browser's, so what a tab alone declares is not built here.
	/// Its graph is that of the binary the served runtimes are built from, read
	/// off the manifest, so an entry is checked against the runtime its page
	/// boots and not one written out here.
	pub fn registration() -> CrateRegistration {
		let manifest = WsPath::new("crates/beet-cli/Cargo.toml")
			.unwrap()
			.into_abs();
		let manifest =
			MediaBytes::new(MediaType::Toml, fs_ext::read(&manifest).unwrap())
				.deserialize::<Value>()
				.unwrap();
		let graph = manifest
			.get("features")
			.unwrap()
			.as_map()
			.unwrap()
			.iter()
			.map(|(feature, enables)| {
				let enables = enables
					.as_list()
					.unwrap()
					.iter()
					.filter_map(|entry| entry.as_str().ok())
					// another crate's, or a dependency
					.filter(|entry| {
						!entry.contains('/') && !entry.starts_with("dep:")
					})
					.collect::<Vec<_>>();
				(feature.as_str(), enables)
			})
			.collect::<Vec<_>>();
		crate_registration!()
			.with_graph(
				&graph
					.iter()
					.map(|(feature, enables)| (*feature, enables.as_slice()))
					.collect::<Vec<_>>(),
			)
			.with_feature("tui")
			.with_skip_prefix()
	}

	/// Serve the entry at `entry` within `store`, rooted at the entry's
	/// directory as a launch roots it, as `beet --entry --watch` would: the
	/// package compiled and its entry loaded through the launch path, its
	/// directory watched where it has one, so a write to `store` (a new
	/// runtime build among them) compiles the package again and the served
	/// package follows it, its declared `<HttpServer>` booting on an OS port
	/// rather than the default, so a suite never fights a running dev server.
	/// The load's own call is held [`Inert`], since the process argv is the
	/// test runner's, and the harness, the load once released, dispatches
	/// `<command> --server=http --port=0` itself: request params rather than
	/// the process environment, which every case in the process shares.
	async fn serve_entry(
		provider: impl BlobProvider + Component + Clone,
		entry: &str,
		command: &str,
		origin: Store<Vec<String>>,
		driver: Driver,
		opts: NewSessionOptions,
		setup: impl 'static + Send + FnOnce(&mut App),
	) -> PageHarness {
		let entry = entry.to_string();
		let request = Request::from_cli_str(
			format!("{command} --server=http --port=0").trim(),
		);
		PageHarness::serve_app_in(
			driver,
			move |app| {
				app.add_plugins(RouterPlugin).add_observer(
					move |ev: On<EndExchange>| {
						origin.push(ev.path.clone());
					},
				);
				setup(app);
				// the store spawned in the world, so a write to it from anywhere
				// is the world's store change, as a watched launch hears its
				// directory, and the package follows it
				let store = BlobStore::new(provider.clone());
				app.world_mut().spawn(provider);
				app.world_mut().spawn(Self::registration());
				app.world_mut().run_async_local(async move |world| {
					let watch = WatchDir::for_entry(&store, entry.as_str());
					let resolved = ResolvedEntry::source(
						store,
						FwdPath::new(entry.as_str())?,
					);
					let root = entry_build::load_entry(
						&world,
						&resolved,
						BlobCache::new(BlobStore::temp()),
						(PackageStore, Inert, OnSpawn::insert_option(watch)),
					)
					.await?;
					// only the load is held: released once its `Ready` sweep has
					// passed, so what the run starts starts as in a launch
					poll_ext::poll_result_async(async || {
						world
							.with(move |world: &mut World| -> Result {
								if world
									.get::<TemplatePending>(root)
									.is_some_and(|pending| !pending.is_empty())
								{
									bevybail!("the entry is still loading");
								}
								world.entity_mut(root).remove::<Inert>();
								Ok(())
							})
							.await
					})
					.await?;
					// the dispatcher, the root or, beside a package declaration,
					// the first entity beneath it carrying the call
					let caller = world
						.with_state::<(Query<&Children>, Query<(), With<CallOnReady>>), _>(
							move |(children, carriers)| {
								core::iter::once(root)
									.chain(children.iter_descendants(root))
									.find(|entity| carriers.contains(*entity))
									.unwrap_or(root)
							},
						)
						.await;
					CallOnReady::call(world.entity(caller), request).await
				});
			},
			opts,
		)
		.await
		.unwrap()
	}

	/// Load `path` in the tab, the log starting over so
	/// [`painted`](Self::painted) reads this load's line and not a previous
	/// one's.
	pub async fn load(&mut self, path: &str) {
		self.drain();
		self.log.clear();
		self.page.goto(path).await.unwrap();
	}

	/// All the page has said on its console.
	pub fn log(&mut self) -> &str {
		self.drain();
		&self.log
	}

	/// Drain the console into the log, streaming each entry for the person
	/// watching and keeping every error and warning aside, at the console's
	/// level or the beet log line's.
	pub fn drain(&mut self) {
		for entry in self.console.drain() {
			cross_log!("{}", entry.text);
			if entry.is_error()
				|| entry.is_warning()
				|| entry.text.contains("ERROR")
				|| entry.text.contains(" WARN ")
			{
				self.faults.push(entry.text.clone());
			}
			self.log.push_str(&entry.text);
			self.log.push('\n');
		}
	}

	/// Drain the console until `needle` appears in the log, failing on a
	/// panic or the deadline; `each` runs between drains, for a case
	/// sampling the page while it boots.
	pub async fn console_until_with(
		&mut self,
		needle: &str,
		mut each: impl AsyncFnMut(&PageHarness),
	) {
		let clock = OwnClock::start();
		while !self.log.contains(needle) {
			self.drain();
			if self.log.contains("panicked") {
				panic!("the browser process panicked. console:\n{}", self.log);
			}
			if clock.elapsed() > Self::PAINT_DEADLINE {
				panic!(
					"the console never said `{needle}`. console:\n{}",
					self.log
				);
			}
			each(&self.page).await;
			time_ext::sleep(Duration::from_millis(100)).await;
		}
	}

	/// Drain the console until `needle` appears in the log.
	pub async fn console_until(&mut self, needle: &str) {
		self.console_until_with(needle, async |_| {}).await
	}

	/// Poll `func` until it breaks, within [`Self::WORK_DEADLINE`], for a
	/// case waiting on what the tab's runtime or worker does.
	pub async fn poll_work<T>(
		func: impl AsyncFnMut() -> Result<ControlFlow<T>>,
	) -> Result<T> {
		poll_ext::poll_async_with(
			func,
			Self::WORK_DEADLINE,
			poll_ext::DEFAULT_INTERVAL,
		)
		.await
	}

	/// Wait until the script `expr` answers true, one asked between two
	/// documents asked again.
	pub async fn wait_until(&self, expr: &str) {
		let held = Self::poll_work(async || {
			match self.holds(expr).await {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			}
			.xok()
		})
		.await;
		if let Err(err) = held {
			panic!("`{expr}` never held: {err}\n{}", self.text().await);
		}
	}

	/// Click the page's link to `path`, as its own script would.
	pub async fn follow(&self, path: &str) {
		self.evaluate(&format!(
			"(() => {{ const link = document.querySelector('a[href=\"{path}\"]'); \
			 link?.click(); return !!link; }})()"
		))
		.await
		.unwrap()
		.xpect_eq(Value::Bool(true));
	}

	/// The `Content-Security-Policy` the tab's page is answered with, empty
	/// where it carries none.
	pub async fn page_policy(&self) -> String {
		self.evaluate(
			"fetch(location.pathname, { headers: { accept: 'text/html' } })\
			 .then((page) => page.headers.get('content-security-policy') ?? '')",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}

	/// Wait for the DOM host to paint `path`, returning the line it logged
	/// with what it adopted (see `DomHost`); `each` samples the page while it
	/// boots.
	pub async fn painted_with(
		&mut self,
		path: &str,
		each: impl AsyncFnMut(&PageHarness),
	) -> String {
		let needle = format!("dom host painted {path} (");
		self.console_until_with(&needle, each).await;
		self.log
			.lines()
			.find(|line| line.contains(&needle))
			.unwrap()
			.to_string()
	}

	/// Wait for the DOM host to paint `path`, returning the line it logged.
	pub async fn painted(&mut self, path: &str) -> String {
		self.painted_with(path, async |_| {}).await
	}

	/// Wait for the DOM host to paint `path` by adopting the served page
	/// whole: nothing replaced, nothing patched, the conformance measure of
	/// an invisible boot.
	pub async fn painted_clean(&mut self, path: &str) {
		self.painted(path)
			.await
			.as_str()
			.xpect_contains("0 replaced, 0 patched");
	}

	/// Take every console fault saying `needle` since the tab opened, failing
	/// unless there is one, so a case expecting an error claims it before
	/// [`close`](SurfaceHost::close) refuses the rest.
	pub fn claim_faults(&mut self, needle: &str) -> Vec<String> {
		self.drain();
		let (claimed, rest) = core::mem::take(&mut self.faults)
			.into_iter()
			.partition::<Vec<_>, _>(|fault| fault.contains(needle));
		self.faults = rest;
		if claimed.is_empty() {
			panic!("the console never reported `{needle}`:\n{}", self.log);
		}
		claimed
	}

	/// Take every response the page had fail since the last take, as
	/// `{status} {url}`, so a case expecting one claims it before
	/// [`close`](SurfaceHost::close) refuses the rest.
	pub fn failed_responses(&mut self) -> Vec<String> {
		self.responses
			.drain()
			.into_iter()
			.filter(|response| response.is_error())
			.map(|response| format!("{} {}", response.status, response.url))
			.collect()
	}

	/// Take the path of every request the origin answered since the last
	/// take, whoever asked, the tab, its service worker or a preload: what a
	/// case says reached the origin, and what never did.
	pub fn origin_requests(&mut self) -> Vec<String> {
		let requests = self.origin.get();
		self.origin.clear();
		requests
	}

	/// Take the origin away, the tab left open, as a visitor losing the
	/// network: every later request fails at the network.
	pub fn stop_server(&mut self) { self.page.stop_server().unwrap(); }

	/// Swap the origin for a host that runs nothing: each of `paths`, and
	/// everything asked of the origin so far, query included, is kept as it
	/// answers a read of it now, then its server is stopped and the answers
	/// served in its place, at another address, the same bytes whoever asks
	/// and nothing but a read answered. So a case shows its pages need
	/// nothing of their site's server but its files, a listing of them
	/// ([`HttpStore::LIST_PARAM`]) among the answers kept.
	pub async fn serve_recorded(&mut self, paths: &[&str]) {
		let mut files: HashMap<_, _> = default();
		let origin = self.route_url("");
		let asked = self
			.requested()
			.into_iter()
			.filter(|url| url.starts_with(&origin))
			.map(|url| Url::from(url.as_str()).path_and_query())
			.chain(self.origin_requests())
			.collect::<Vec<_>>();
		for path in paths
			.iter()
			.map(ToString::to_string)
			.chain(asked)
			.collect::<HashSet<_>>()
		{
			let response = Request::get(self.route_url(&path))
				.with_header_raw("accept", "text/html, */*")
				.send()
				.await
				.unwrap();
			if !response.status().is_ok() {
				continue;
			}
			let media = response.headers.get::<header::ContentType>();
			let media = media.and_then(Result::ok).unwrap_or(MediaType::Bytes);
			let bytes = response.body.into_bytes().await.unwrap();
			files.insert(
				Url::from(path.as_str()).path_and_query(),
				(media, bytes),
			);
		}
		self.stop_server();
		let url = HttpServer::spawn_test(exchange_ext::handler(
			move |cx: ActionContext<Request>| {
				let request = cx.input;
				let is_read = matches!(
					request.method(),
					HttpMethod::Get | HttpMethod::Head
				);
				match files.get(&request.url().path_and_query()) {
					Some((media, bytes)) if is_read => {
						Response::ok_body(bytes.clone(), media.clone())
					}
					_ => Response::from_status(StatusCode::NOT_FOUND),
				}
			},
		))
		.await;
		self.page.set_url(url);
	}

	/// Whether the browser holds `mark` where the service worker looks for
	/// one, ie a [`RecordsMark`], what this browser's user wrote being the
	/// worker's to serve.
	pub async fn is_marked(&self, mark: &str) -> bool {
		self.evaluate(&format!(
			"new Promise((done) => {{ const open = indexedDB.open({db:?}); \
			open.onupgradeneeded = () => open.transaction.abort(); open.onerror = () => done(false); \
			open.onsuccess = () => {{ const db = open.result; try {{ \
			const get = db.transaction({store:?}).objectStore({store:?}).get({mark:?}); \
			get.onsuccess = () => {{ db.close(); done(get.result != null); }}; \
			get.onerror = () => {{ db.close(); done(false); }}; \
			}} catch {{ db.close(); done(false); }} }}; }})",
			db = StoreReplica::MARK_DB,
			store = StoreReplica::MARK_STORE,
		))
		.await
		.unwrap()
		.as_bool()
		.unwrap_or_default()
	}

	/// Wait until the origin's service worker controls the tab, so the next
	/// navigation is the worker's.
	pub async fn worker_ready(&mut self) {
		poll_ext::poll_async_with(
			async || {
				let controlled =
					self.holds("!!navigator.serviceWorker?.controller").await;
				Ok(match controlled {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Self::PAINT_DEADLINE,
			Duration::from_millis(100),
		)
		.await
		.unwrap_or_else(|err| panic!("no service worker took the tab: {err}"));
	}

	/// Whether the page boots its runtime on load: its loader a module script
	/// of the page's own, rather than held by the pre-boot script for an
	/// intent ([`PreBoot::INTENT`]) or absent.
	pub async fn boots_on_load(&self) -> bool {
		self.evaluate(
			"[...document.scripts].some(script => script.type === 'module' && script.textContent.includes('module_or_path'))",
		)
		.await
		.unwrap()
		.as_bool()
		.unwrap()
	}

	/// Boot the runtime whose loader the page holds, as its first intent
	/// would, answering whether it holds one.
	pub async fn boot(&self) -> bool {
		self.evaluate(&format!(
			"(() => {{ const held = globalThis.{}; held?.boot?.(); \
			 return !!held?.boot; }})()",
			PreBoot::GLOBAL
		))
		.await
		.unwrap()
		.as_bool()
		.unwrap()
	}

	/// Take every request the page made since the last take, by url, so a
	/// case can say a page was served with no request reaching the origin.
	pub fn requested(&mut self) -> Vec<String> {
		self.responses
			.drain()
			.into_iter()
			.map(|response| response.url.to_string())
			.collect()
	}

	/// The tab's rendered text, then that of each element painting its own, ie
	/// a terminal's rows less the blanks ending them, no-break spaces as
	/// spaces. Empty while a page between documents has none to read
	/// ([`BrowserError::Stale`]).
	pub async fn text(&self) -> String {
		match self
			.evaluate(
				"(() => { if (!document.body) return ''; \
				const painted = [...document.body.querySelectorAll('*')].filter((el) => el.shadowRoot).flatMap((el) => [...el.shadowRoot.children]).filter((el) => el.getClientRects().length); \
				return [document.body.innerText, ...painted.map((el) => el.innerText.replace(/[^\\S\\n]+$/gm, ''))].join('\\n'); })()",
			)
			.await
		{
			Ok(text) => {
				text.as_str().unwrap_or_default().replace('\u{a0}', " ")
			}
			Err(err) if BrowserError::is_stale(&err) => String::new(),
			Err(err) => panic!("the tab's text did not read: {err}"),
		}
	}

	/// Poll `done` over the tab's text until it passes, else fail naming
	/// `waiting` and the text.
	async fn text_until(
		&mut self,
		waiting: &str,
		mut done: impl FnMut(&str) -> bool,
	) {
		let clock = OwnClock::start();
		loop {
			self.drain();
			let text = self.text().await;
			if done(&text) {
				return;
			}
			if clock.elapsed() > Self::TEXT_DEADLINE {
				panic!("{waiting}, the page reads:\n{text}");
			}
			time_ext::sleep(Duration::from_millis(100)).await;
		}
	}

	/// A script expression answering the innermost element whose rendered
	/// text holds `text`, as a terminal finds the cell its text starts at.
	/// An element rendering no box is passed over, its `innerText` being its
	/// source text, ie a row's control a rule hides.
	fn showing(text: &str) -> String {
		format!(
			"(() => {{ const shows = (el) => el.getClientRects().length > 0 && (el.innerText || '').replaceAll('\\u00a0', ' ').includes({text:?}); \
			return [...document.body.querySelectorAll('*')].find((el) => shows(el) && ![...el.children].some(shows)); }})()"
		)
	}

	/// Act on the element `find` (a script expression answering an element
	/// or nothing) answers, marked so a trusted gesture aims at exactly it,
	/// finding it afresh until `act` lands: a repaint may replace it between
	/// the find and the gesture.
	async fn on_marked(
		&self,
		find: &str,
		mut act: impl AsyncFnMut(WebElement) -> Result,
	) {
		let target = Self::TARGET;
		let mark = format!(
			"(() => {{ document.querySelectorAll('[{target}]').forEach((el) => el.removeAttribute('{target}')); \
			const el = ({find}); if (!el) return false; el.setAttribute('{target}', ''); return true; }})()"
		);
		let clock = OwnClock::start();
		let mut last = None;
		while clock.elapsed() < Self::TEXT_DEADLINE {
			if self.holds(&mark).await {
				match self.page.try_find(&format!("[{target}]")).await {
					Ok(element) => match act(element).await {
						Ok(()) => return,
						Err(err) => last = Some(err),
					},
					Err(err) => last = Some(err),
				}
			}
			time_ext::sleep(Duration::from_millis(100)).await;
		}
		match last {
			Some(err) => panic!("acting on `{find}` failed: {err}"),
			None => panic!("nothing answered `{find}`"),
		}
	}

	/// Choose `option` in the select `find` answers through the browser's
	/// type-ahead, until the select `chosen` answers once it lands reads it:
	/// a form regenerating its controls may replace the one typed into
	/// before its choice lands, or because it did.
	async fn choose_in(&self, find: &str, chosen: &str, option: &str) {
		let target = Self::TARGET;
		self.on_marked(find, async |element| {
			element.type_ahead(option).await?;
			time_ext::sleep(Duration::from_millis(300)).await;
			let chosen = self
				.evaluate(&format!(
					"(() => {{ const marked = document.querySelector('[{target}]'); \
					const select = marked && marked.isConnected ? marked : ({chosen}); \
					return !!select && !!select.selectedOptions[0]?.textContent.startsWith({option:?}); }})()"
				))
				.await?
				.as_bool()
				.unwrap_or_default();
			if !chosen {
				// past the type-ahead's window, so the next try starts afresh
				time_ext::sleep(Duration::from_millis(1100)).await;
				bevybail!("the select did not keep {option:?}");
			}
			Ok(())
		})
		.await;
	}

	/// Click the element `find` answers with a trusted pointer.
	async fn click_marked(&self, find: &str) {
		self.on_marked(find, async |element| element.click().await)
			.await;
	}

	/// Wait until the page says nothing in it is busy, ie an editor's edits
	/// are written, and the tab's console has been quiet a while, so what its
	/// world had in flight has landed before a session ends.
	pub async fn quiesce(&mut self) {
		let deadline = Instant::now() + Self::TEXT_DEADLINE;
		let mut heard = self.log.len();
		let mut quiet_since = Instant::now();
		while Instant::now() < deadline
			&& quiet_since.elapsed() < Duration::from_millis(1500)
		{
			time_ext::sleep(Duration::from_millis(100)).await;
			self.drain();
			if self.log.len() != heard || self.is_busy().await {
				heard = self.log.len();
				quiet_since = Instant::now();
			}
		}
	}

	/// Whether anything in the page is marked busy, nothing where the page is
	/// being replaced.
	async fn is_busy(&self) -> bool {
		self.holds(&format!(
			"!!document.querySelector('[{}=true]')",
			html_ext::BUSY_ATTRIBUTE
		))
		.await
	}

	/// Whether `script` answers true, which it does not where the page is being
	/// replaced under it, see [`Self::ask`].
	async fn holds(&self, script: &str) -> bool {
		self.ask(script)
			.await
			.map(|answer| answer.as_bool().unwrap())
			.unwrap_or_default()
	}

	/// What `script` answers, `None` where the page was replaced under it and
	/// so has none to give. A script that fails is the page's own fault or the
	/// case's, and fails the case.
	async fn ask(&self, script: &str) -> Option<Value> {
		match self.evaluate(script).await {
			Ok(answer) => Some(answer),
			Err(err) if BrowserError::is_stale(&err) => None,
			Err(err) => panic!("the page failed {script:?}: {err}"),
		}
	}

	/// Wait until a page that boots a runtime has painted, its loader in the
	/// page or injected at once for a returning editor; a page booting on
	/// intent, or not at all, is ready as it loads.
	async fn settled(&mut self) {
		if self.boots_on_load().await {
			self.console_until("dom host painted ").await;
		}
	}

	/// Let the page run a frame, as it does between any two keys a hand
	/// presses, so the next is heard where this one moved the focus. A key that
	/// left the page has no frame to wait for.
	async fn frame(&mut self) {
		self.ask(
			"new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(() => done(true))))",
		)
		.await;
	}

	/// The page's path and query, an error where the read raced a
	/// navigation replacing its context.
	async fn try_location(&self) -> Result<String> {
		self.evaluate("location.pathname + location.search")
			.await?
			.as_str()?
			.to_string()
			.xok()
	}
}

impl SurfaceHost for BrowserHost {
	type Focus = String;
	const KIND: SurfaceKind = SurfaceKind::Browser;

	async fn goto(&mut self, path: &str) {
		self.load(path).await;
		self.settled().await;
	}

	async fn reload(&mut self) {
		self.quiesce().await;
		self.drain();
		self.log.clear();
		// a mark the old page carries and the reloaded one does not
		self.ask("globalThis.beetReloading = true; location.reload()")
			.await;
		poll_ext::poll_async_with(
			async || {
				let loaded = self
					.holds(
						"!globalThis.beetReloading && document.readyState === 'complete'",
					)
					.await;
				Ok(match loaded {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Self::PAINT_DEADLINE,
			Duration::from_millis(100),
		)
		.await
		.unwrap_or_else(|err| panic!("the page never reloaded: {err}"));
		self.settled().await;
	}

	async fn back(&mut self) {
		let before = self.location().await;
		self.evaluate("history.back()").await.unwrap();
		poll_ext::poll_async(async || {
			// a read racing the navigation finds its context gone, which is
			// the page still leaving
			Ok(match self.try_location().await {
				Ok(location) if location != before => ControlFlow::Break(()),
				Err(err) if !BrowserError::is_stale(&err) => return Err(err),
				_ => ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap_or_else(|err| panic!("Back never left `{before}`: {err}"));
	}

	async fn location(&mut self) -> String {
		self.try_location().await.unwrap()
	}

	async fn click_text(&mut self, text: &str) {
		self.click_marked(&Self::showing(text)).await;
	}

	async fn activate(&mut self, text: &str) {
		self.evaluate(&format!(
			"[...document.querySelectorAll('button, a, summary, [tabindex]')].find((el) => el.textContent.includes({text:?})).click()"
		))
		.await
		.unwrap();
	}

	async fn click_link(&mut self, text: &str) {
		// the one a person sees, never its twin in a closed sidebar group
		self.click_marked(&format!(
			"[...document.querySelectorAll('a')].find((link) => link.textContent.trim() === {text:?} && link.getClientRects().length)"
		))
		.await;
	}

	async fn click_control(&mut self, value: &str) {
		self.click_marked(&format!(
			"[...document.querySelectorAll('input, textarea')].find((el) => el.value === {value:?} || (!el.value && el.placeholder === {value:?}))"
		))
		.await;
		self.page.press(Key::End).await.unwrap();
	}

	async fn set_color(&mut self, current: &str, next: &str) {
		// a picker's choice reaches the page as its `input` and `change`,
		// once a picker shows `current`: a served page's does before its
		// runtime boots, which reads the choice as it adopts the page
		poll_ext::poll_async_with(
			async || {
				let set = self
					.evaluate(&format!(
						"(() => {{ const el = [...document.querySelectorAll('input[type=color]')].find((el) => el.value === {current:?}); if (!el) return false; el.value = {next:?}; el.dispatchEvent(new Event('input', {{ bubbles: true }})); el.dispatchEvent(new Event('change', {{ bubbles: true }})); return true; }})()"
					))
					.await?
					.as_bool()?;
				Ok(match set {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				})
			},
			Self::PAINT_DEADLINE,
			Duration::from_millis(100),
		)
		.await
		.unwrap_or_else(|err| panic!("no color picker showed {current}: {err}"));
	}

	async fn click_control_of(&mut self, label: &str, nth: usize) {
		// a range's number box rather than its track, which a click would set
		let control = format!(
			"[...document.querySelectorAll('label')].filter((label) => label.firstChild && label.firstChild.textContent.trim() === {label:?})[{nth}]?.querySelector('input:not([type=range]), select, textarea')"
		);
		self.click_marked(&control).await;
		// the caret at the end of text, as `click_control` leaves it
		let typed = self
			.evaluate(&format!(
				"(() => {{ const el = {control}; return !!el && el.tagName !== 'SELECT'; }})()"
			))
			.await
			.unwrap()
			.as_bool()
			.unwrap();
		if typed {
			self.page.press(Key::End).await.unwrap();
		}
	}

	async fn choose(&mut self, current: &str, option: &str) {
		let showing = |text: &str| {
			format!(
				"[...document.querySelectorAll('select')].filter((select) => select.selectedOptions[0]?.textContent.startsWith({text:?})).at(-1)"
			)
		};
		self.choose_in(&showing(current), &showing(option), option)
			.await;
	}

	async fn choose_of(&mut self, label: &str, option: &str) {
		let labelled = format!(
			"[...document.querySelectorAll('label')].find((label) => label.firstChild && label.firstChild.textContent.trim() === {label:?})?.querySelector('select')"
		);
		self.choose_in(&labelled, &labelled, option).await;
	}

	async fn type_text(&mut self, text: &str) {
		for glyph in text.chars() {
			self.page
				.press(Key::Character(glyph.to_string().into()))
				.await
				.unwrap();
		}
	}

	async fn press(&mut self, key: Key) {
		self.page.press(key).await.unwrap();
		self.frame().await;
	}

	async fn chord(&mut self, held: &[Key], key: Key) {
		let presses = held.iter().cloned().map(InputAction::PressKey);
		let releases = held.iter().rev().cloned().map(InputAction::ReleaseKey);
		let steps = presses
			.chain(InputAction::tap(key))
			.chain(releases)
			.collect();
		self.page.provider().input(steps).await.unwrap();
		self.frame().await;
	}

	async fn wait_for_count(&mut self, text: &str, count: usize) {
		self.text_until(
			&format!("the page never showed {text:?} {count} times"),
			|page| page.matches(text).count() >= count,
		)
		.await;
	}

	async fn wait_for_in_order(&mut self, texts: &[&str]) {
		self.text_until(
			&format!("the page never showed {texts:?} in order"),
			|page| shows_in_order(page, texts),
		)
		.await;
	}

	async fn wait_for_absence(&mut self, text: &str) {
		self.text_until(&format!("the page kept showing {text:?}"), |page| {
			!page.contains(text)
		})
		.await;
	}

	async fn count_text(&mut self, text: &str) -> usize {
		self.text().await.matches(text).count()
	}

	async fn color_of(&mut self, text: &str) -> Option<Color> {
		// a computed color always reads in the legacy `rgb()` form
		let color = self
			.evaluate(&format!(
				"(() => {{ const el = {}; return el ? getComputedStyle(el).color : ''; }})()",
				Self::showing(text)
			))
			.await
			.unwrap()
			.as_str()
			.unwrap()
			.to_string();
		let channels = color
			.trim_start_matches("rgba(")
			.trim_start_matches("rgb(")
			.trim_end_matches(')')
			.split(',')
			.map(|channel| channel.trim().parse::<f32>())
			.collect::<Result<Vec<_>, _>>()
			.unwrap_or_else(|_| {
				panic!(
					"no element showing {text:?} has an rgb color, but {color:?}"
				)
			});
		match channels[..] {
			[red, green, blue] => {
				Color::srgb_u8(red as u8, green as u8, blue as u8)
			}
			[red, green, blue, alpha] => {
				Color::srgba(red / 255., green / 255., blue / 255., alpha)
			}
			_ => panic!(
				"no element showing {text:?} has an rgb color, but {color:?}"
			),
		}
		.xsome()
	}

	async fn count_tag(&mut self, tag: &str) -> usize {
		self.evaluate(&format!("document.querySelectorAll({tag:?}).length"))
			.await
			.unwrap()
			.as_u64()
			.unwrap() as usize
	}

	async fn picture(&mut self, alt: &str) -> String {
		let selector = format!("img[alt={alt:?}]");
		self.evaluate(&format!(
			"document.querySelector({selector:?})?.getAttribute('src') ?? ''"
		))
		.await
		.unwrap()
		.as_str()
		.ok()
		.filter(|src| !src.is_empty())
		.unwrap_or_else(|| panic!("the page holds no image {alt:?}"))
		.to_string()
	}

	async fn wait_for_tags(&mut self, tag: &str, count: usize) {
		let clock = OwnClock::start();
		while self.count_tag(tag).await != count {
			if clock.elapsed() > Self::TEXT_DEADLINE {
				panic!(
					"the page never held {count} `{tag}`, but {}",
					self.count_tag(tag).await
				);
			}
			time_ext::sleep(Duration::from_millis(100)).await;
		}
	}

	async fn focused(&mut self) -> String {
		self.evaluate(
			"document.activeElement.name || document.activeElement.textContent",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}

	async fn focused_name(&mut self) -> Option<String> {
		self.evaluate(
			"(() => { const el = document.activeElement; return !el || el === document.body ? null : (el.name || el.textContent.trim()); })()",
		)
		.await
		.unwrap()
		.as_str()
		.ok()
		.map(str::to_string)
	}

	async fn stored(&self, path: &str) -> SeedDocument {
		ExampleStore::document(&self.store, path).await
	}

	fn allow_faults(&mut self, needle: &str) {
		self.drain();
		self.faults.retain(|fault| !fault.contains(needle));
	}

	async fn close(mut self) {
		self.drain();
		self.faults.xpect_empty();
		self.failed_responses().xpect_empty();
		self.page.kill().await.unwrap();
	}
}
