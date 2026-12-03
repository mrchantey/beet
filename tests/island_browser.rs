//! Server islands in a tab that boots a runtime and under the origin's
//! service worker: fixi owns every island request whoever painted the
//! placeholder, the world adopting what it swapped in and painting fresh
//! placeholders fixi then binds, a page load is announced once per document
//! load or committed navigation and never for an adoption or a move through
//! history, and the worker answers no island request.
//!
//! The entry is written here, an in-memory store beside the wasm runtimes
//! the `examples/ui/wasm` links name: two pages each holding a live island
//! and one fetched per page load (the control that records), under a shell
//! booting the tab at once and registering the worker.
//!
//! ```sh
//! just test-island-browser   # builds beet-ui.wasm and beet-sw.wasm, then runs this
//! ```
beet::test_main!();

use beet::prelude::*;

/// The entry: the site, its package store, the runtimes, the worker and the
/// island route, and two pages linking each other.
const ENTRY: &str = r#"<CallOnReady {(HttpServer, DomServer)}>
	<Router {Layout(Document("Shell.bsx"))}>
		<ServeBlobs prefix="package"/>
		<AssetsDir src="wasm" prefix="wasm"/>
		<ServiceWorkerRoute src="wasm/beet-sw.wasm" package="/package" entry="main.bsx"/>
		<ServerIslands/>
		<Route path="/" {FixedPage}>
			<h1>Home</h1>
			<ServerIsland name="greet"><span>greet live</span><em slot="fallback">greet later</em></ServerIsland>
			<ServerIsland name="loads" trigger="beet:page-load"><span>loaded</span><em slot="fallback">not loaded</em></ServerIsland>
			<ServerIsland name="ping" method=IslandMethod::Post trigger="ping" action="/_server-islands/nowhere"><em slot="fallback">no ping</em></ServerIsland>
			<a href="/other">Other page</a>
		</Route>
		<Route path="other" {FixedPage}>
			<h1>Other</h1>
			<ServerIsland name="greet"><span>greet live</span><em slot="fallback">greet later</em></ServerIsland>
			<ServerIsland name="loads" trigger="beet:page-load"><span>loaded</span><em slot="fallback">not loaded</em></ServerIsland>
			<a href="/">Home page</a>
		</Route>
	</Router>
</CallOnReady>"#;

/// The document shell: the tab boots at once, and registers the worker.
const SHELL: &str = r#"<AppShell>
	<Wasm src="/wasm/beet-ui.wasm" package="/package" entry="main.bsx" server="dom" slot="head"/>
	<ServiceWorkerScript slot="head"/>
	<slot/>
</AppShell>"#;

/// The runtimes the page boots, through the `wasm/` links to the build
/// output.
const RUNTIME: &[&str] = &[
	"wasm/beet-ui.wasm",
	"wasm/beet-ui.js",
	"wasm/beet-sw.wasm",
	"wasm/beet-sw.js",
];

/// The key the browser's store keeps its edited state under, as the page
/// names its package store.
const FORK_MARK: &str = "beet:fork:http:package";

/// The entry served beside a tab opened on nothing yet.
async fn serve() -> BrowserHost {
	let store = ExampleStore::seeded("examples/ui", RUNTIME).await;
	for (path, text) in [("main.bsx", ENTRY), ("Shell.bsx", SHELL)] {
		store
			.insert(&FwdPath::new(path).unwrap(), text)
			.await
			.unwrap();
	}
	BrowserHost::serve(store, "main.bsx", "").await
}

/// How many requests for `path` reached the origin since the last take.
fn reached(host: &mut BrowserHost, path: &str) -> usize {
	host.origin_requests()
		.iter()
		.filter(|request| *request == path)
		.count()
}

/// Poll until `path` reached the origin `count` times since the last take,
/// answering how many did.
async fn until_reached(host: &mut BrowserHost, path: &str, count: usize) {
	let mut seen = 0;
	for _ in 0..200 {
		seen += reached(host, path);
		if seen >= count {
			break;
		}
		time_ext::sleep(Duration::from_millis(50)).await;
	}
	seen.xpect_eq(count);
}

/// A booted tab adopts the served page with what fixi swapped in, the
/// document's load having announced itself once; a link followed in world
/// paints fresh placeholders fixi binds and announces one page load; Back
/// paints the page again and announces none.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_booted_tab_loads_islands_through_fixi() {
	let mut host = serve().await;
	host.origin_requests();
	host.load("/").await;
	host.wait_for("greet live").await;
	host.wait_for("loaded").await;
	host.painted_clean("/").await;
	host.quiesce().await;
	let first = host.origin_requests();
	for island in ["/_server-islands/greet", "/_server-islands/loads"] {
		first
			.iter()
			.filter(|request| *request == island)
			.count()
			.xpect_eq(1);
	}
	host.evaluate("globalThis.beetUnloaded = false")
		.await
		.unwrap();
	// in world: the page painted fresh, its islands bound by fixi
	host.click_link("Other page").await;
	host.wait_for("Other").await;
	host.wait_for("greet live").await;
	host.wait_for("loaded").await;
	host.location().await.xpect_eq("/other");
	host.quiesce().await;
	let other = host.origin_requests();
	other
		.iter()
		.any(|request| request == "/other")
		.xpect_false();
	for island in [
		"/_server-islands/other/greet",
		"/_server-islands/other/loads",
	] {
		other
			.iter()
			.filter(|request| *request == island)
			.count()
			.xpect_eq(1);
	}
	// back through history: painted again, no page load
	host.back().await;
	host.wait_for("Home").await;
	host.wait_for("greet live").await;
	host.quiesce().await;
	reached(&mut host, "/_server-islands/loads").xpect_eq(0);
	host.evaluate_value("globalThis.beetUnloaded")
		.await
		.unwrap()
		.xpect_eq(Value::Bool(false));
	host.close().await;
}

/// Under the origin's service worker every island request reaches the
/// origin, a read and a write alike, including on a page the worker served
/// itself; with the network gone the page the worker serves keeps its
/// fallback.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn the_worker_answers_no_island() {
	let mut host = serve().await;
	host.load("/").await;
	host.painted_clean("/").await;
	host.worker_ready().await;
	// a returning editor's browser: the worker answers its navigations itself
	host.evaluate(&format!(
		"new Promise((done) => {{ const open = indexedDB.open({db:?}); \
		open.onupgradeneeded = () => open.result.createObjectStore({store:?}); \
		open.onsuccess = () => {{ const db = open.result; \
		const put = db.transaction({store:?}, 'readwrite').objectStore({store:?}).put(1, {FORK_MARK:?}); \
		put.onsuccess = () => {{ db.close(); new BroadcastChannel({FORK_MARK:?}).postMessage(1); done(); }}; }}; }})",
		db = StoreFork::MARK_DB,
		store = StoreFork::MARK_STORE,
	))
	.await
	.unwrap();
	host.quiesce().await;
	host.origin_requests();
	host.load("/").await;
	host.wait_for("greet live").await;
	host.painted_clean("/").await;
	host.quiesce().await;
	let served = host.origin_requests();
	served.iter().any(|request| request == "/").xpect_false();
	served
		.iter()
		.any(|request| request == "/_server-islands/greet")
		.xpect_true();
	// a write reaches the origin too, which refuses it
	host.evaluate(
		"document.querySelector('beet-island[name=ping]').dispatchEvent(new Event('ping'))",
	)
	.await
	.unwrap();
	until_reached(&mut host, "/_server-islands/nowhere", 1).await;
	host.console_until("kept the island's content").await;
	host.claim_faults("kept the island's content");
	host.failed_responses();
	// offline: the worker serves the page, whose island keeps its fallback
	host.quiesce().await;
	host.stop_server();
	host.load("/").await;
	host.wait_for("greet later").await;
	host.console_until("/_server-islands/greet failed").await;
	host.quiesce().await;
	host.shows("greet live").await.xpect_false();
	host.claim_faults("/_server-islands/greet failed");
	// the page's load fails to reach the origin too, and nothing queues it
	host.claim_faults("/_server-islands/loads failed");
	// as does the tab's runtime, the network gone
	host.claim_faults("Failed to fetch dynamically imported module");
	host.failed_responses();
	host.close().await;
}
