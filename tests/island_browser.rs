//! Server islands in a tab that boots a runtime and under the origin's
//! service worker: fixi owns every island request whoever painted the
//! placeholder, the world adopting what it swapped in and painting fresh
//! placeholders fixi then binds, a page load is announced once per document
//! load or committed navigation and never for an adoption or a move through
//! history, and the worker answers no island request. The site's visit
//! counter rides the same path: each page load records once, the home page
//! showing the count its own load committed where its fallback was, however
//! late it arrives, and with scripts disabled every fallback stays and
//! nothing records.
//!
//! The entry is written here, an in-memory store beside the browser runtimes
//! `just build-wasm-ui build-wasm-sw` builds into `examples/ui`: memory tables designated the package's
//! own, two pages each holding a live island and one fetched per page load
//! (the control that records), the home page holding the visit count, under
//! a shell booting the tab at once, registering the worker and recording
//! each page load.
//!
//! ```sh
//! just test-island-browser   # builds beet-ui.wasm and beet-sw.wasm, then runs this
//! ```
beet::test_main!();

use beet::net::prelude::webdriver::NewSessionOptions;
use beet::prelude::*;

/// The entry: the package declaring its runtimes, the site, its package
/// store, the runtimes, the worker and the island route, and two pages linking
/// each other, every page booting the tab at once.
const ENTRY: &str = r#"<Package name="islands" version="0.1.0">
	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
	<Runtime name="beet-sw" platform="browser" features=["web_sw"]/>
</Package>
<CallOnReady {(HttpServer, DomServer)}>
	<InMemoryTableStore {PackageTableStore}/>
	<Collection name="org.beet.visits" owner="package" key="literal:self" read="anyone"><CounterField name="count" increment="anyone"/></Collection>
	<Router {(Layout(Document("Shell.bsx")), BootPolicy::Immediate)}>
		<Route path="package" {ServePackage}/>
		<Route path="files" {AssetsFolder{src:"files"}}/>
		<ServeRuntimes/>
		<ServiceWorker runtime="beet-sw" package="/package" entry="main.bsx"/>
		<ServerIslands/>
		<ServeRecords/>
		<Route path="/" {FixedPage}>
			<h1>Home</h1>
			<ServerIsland name="greet"><span>greet live</span><em slot="fallback">greet later</em></ServerIsland>
			<ServerIsland name="loads" trigger="beet:page-load"><span>loaded</span><em slot="fallback">not loaded</em></ServerIsland>
			<ServerIsland name="ping" method=IslandMethod::Post trigger="ping" action="/_server-islands/nowhere"><em slot="fallback">no ping</em></ServerIsland>
			<ServerIsland name="visits" ignore><p><VisitCount/> and counting</p><p slot="fallback">Every visit counts.</p></ServerIsland>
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

/// The document shell: the tab boots at once, registers the worker and
/// records each page load.
const SHELL: &str = r#"<PageShell>
	<Wasm package="/package" server="dom" slot="head"/>
	<ServiceWorkerScript slot="head"/>
	<slot/>
	<VisitRecorder/>
</PageShell>"#;

/// The runtimes the page boots, the tab's and its service worker's, as
/// `just build-wasm-ui build-wasm-sw` builds them into the example.
const RUNTIME: &[&str] = &[
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
	"runtime/beet-sw/browser/main.wasm",
	"runtime/beet-sw/browser/main.js",
];

/// The key the browser's store keeps its edited state under, as the page
/// names its package store.
const REPLICA_MARK: &str = "beet:replica:http:package";

/// [`SHELL`] holding each page-load record in the tab until the case calls
/// `releaseVisit()`, so it reads the page while the count is on its way.
const HELD_SHELL: &str = r#"<PageShell>
	<script src="/files/held.js" slot="head"></script>
	<Wasm package="/package" server="dom" slot="head"/>
	<slot/>
	<VisitRecorder/>
</PageShell>"#;

/// The file [`HELD_SHELL`] holds each record by.
const HELD: &str = r#"const send = window.fetch.bind(window);
const held = new Promise((release) => globalThis.releaseVisit = release);
window.fetch = (input, init) => String(input).includes("/xrpc/org.beet.records.changeRecord")
	? held.then(() => send(input, init))
	: send(input, init);
"#;

/// The entry served beside a tab opened on nothing yet.
async fn serve() -> BrowserHost { serve_with(SHELL, default()).await }

/// The entry under `shell`, in a browser launched with `opts`.
async fn serve_with(
	shell: &'static str,
	opts: NewSessionOptions,
) -> BrowserHost {
	let store = ExampleStore::seeded("examples/ui", RUNTIME).await;
	for (path, text) in [
		("main.bsx", ENTRY),
		("Shell.bsx", shell),
		("files/held.js", HELD),
	] {
		BlobStore::new(store.clone())
			.insert(&FwdPath::new(path).unwrap(), text)
			.await
			.unwrap();
	}
	BrowserHost::serve_with(store, "main.bsx", "", opts).await
}

/// Answer the script expression `expr` in the tab.
async fn eval(host: &BrowserHost, expr: &str) -> Value {
	host.evaluate(expr).await.unwrap()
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
	// the link back is on the other page alone
	host.wait_for("Home page").await;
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
	host.wait_for("Other page").await;
	host.wait_for("greet live").await;
	host.quiesce().await;
	reached(&mut host, "/_server-islands/loads").xpect_eq(0);
	host.evaluate("globalThis.beetUnloaded")
		.await
		.unwrap()
		.xpect_eq(Value::Bool(false));
	host.close().await;
}

/// Each page load records once and the home page shows the count its own
/// load committed: a refresh shows a strictly greater one, a link the
/// booted tab follows records once without reloading, and Back, a
/// query-only `replaceState` and the tab adopting the served page record
/// nothing.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn each_page_load_counts_once() {
	let mut host = serve().await;
	host.origin_requests();
	host.load("/").await;
	host.wait_for("1 visit").await;
	host.painted_clean("/").await;
	host.quiesce().await;
	reached(&mut host, "/xrpc/org.beet.records.changeRecord").xpect_eq(1);
	// a refresh is a new document, and a new load
	host.evaluate("location.reload()").await.unwrap();
	host.wait_for("2 visits").await;
	host.painted_clean("/").await;
	host.quiesce().await;
	reached(&mut host, "/xrpc/org.beet.records.changeRecord").xpect_eq(1);
	// a query-only url change is no navigation
	host.evaluate("history.replaceState(null, '', '/?tab=1')")
		.await
		.unwrap();
	host.quiesce().await;
	reached(&mut host, "/xrpc/org.beet.records.changeRecord").xpect_eq(0);
	host.evaluate("globalThis.beetUnloaded = false")
		.await
		.unwrap();
	// in world: one load, recorded without a fragment
	host.click_link("Other page").await;
	// the link back is on the other page alone
	host.wait_for("Home page").await;
	until_reached(&mut host, "/xrpc/org.beet.records.changeRecord", 1).await;
	host.quiesce().await;
	reached(&mut host, "/xrpc/org.beet.records.changeRecord").xpect_eq(0);
	// back through history: a page already counted, its island unfilled
	host.back().await;
	host.wait_for("Every visit counts.").await;
	host.quiesce().await;
	reached(&mut host, "/xrpc/org.beet.records.changeRecord").xpect_eq(0);
	host.evaluate("globalThis.beetUnloaded")
		.await
		.unwrap()
		.xpect_eq(Value::Bool(false));
	// a fresh load shows every load so far, its own included
	host.load("/").await;
	host.wait_for("4 visits").await;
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
		const put = db.transaction({store:?}, 'readwrite').objectStore({store:?}).put(1, {REPLICA_MARK:?}); \
		put.onsuccess = () => {{ db.close(); new BroadcastChannel({REPLICA_MARK:?}).postMessage(1); done(); }}; }}; }})",
		db = StoreReplica::MARK_DB,
		store = StoreReplica::MARK_STORE,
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
	// the page's load and its record fail to reach the origin too, and
	// nothing queues either
	host.claim_faults("/_server-islands/loads failed");
	host.claim_faults("collection=org.beet.visits&rkey=self failed");
	// as does the tab's runtime, the network gone: its files are named by
	// cid and cached for good, so it loads from the browser's cache and fails
	// reaching its package store
	host.claim_faults("JsValue(TypeError: Failed to fetch");
	host.failed_responses();
	host.close().await;
}

/// A count answered late lands where the fallback was: the home page reads
/// its fallback, marked busy, while its record is on its way, then the count
/// that record committed, nothing below it moving.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_late_count_lands_in_place() {
	let mut host = serve_with(HELD_SHELL, default()).await;
	host.origin_requests();
	host.load("/").await;
	host.wait_for("Every visit counts.").await;
	host.painted_clean("/").await;
	host.quiesce().await;
	reached(&mut host, "/xrpc/org.beet.records.changeRecord").xpect_eq(0);
	let island = "document.querySelector('beet-island[name=visits]')";
	let busy = format!("{island}.getAttribute('aria-busy')");
	let below = "document.querySelector('a[href=\"/other\"]').getBoundingClientRect().top";
	eval(&host, &busy).await.xpect_eq(Value::str("true"));
	let top = eval(&host, below).await;
	host.evaluate("globalThis.releaseVisit()").await.unwrap();
	host.wait_for("1 visit").await;
	reached(&mut host, "/xrpc/org.beet.records.changeRecord").xpect_eq(1);
	host.shows("Every visit counts.").await.xpect_false();
	eval(&host, &busy).await.xpect_eq(Value::Null);
	eval(&host, below).await.xpect_eq(top);
	host.close().await;
}

/// With scripts disabled the served page is the whole experience: every
/// island shows its fallback, and loading it again records nothing and asks
/// the origin for no island and no runtime.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn without_scripts_the_fallbacks_stay() {
	let mut host = serve_with(
		SHELL,
		NewSessionOptions::default().with_extra_args(vec![
			"--blink-settings=scriptEnabled=false".into(),
		]),
	)
	.await;
	host.origin_requests();
	for _ in 0..2 {
		host.load("/").await;
		host.wait_for("Every visit counts.").await;
		host.wait_for("greet later").await;
		host.wait_for("not loaded").await;
		host.quiesce().await;
	}
	let requests = host.origin_requests();
	requests
		.iter()
		.filter(|request| *request == "/")
		.count()
		.xpect_eq(2);
	// the browser's own icon request aside, nothing else reaches the origin
	requests
		.iter()
		.filter(|request| !["/", "/favicon.ico"].contains(&request.as_str()))
		.collect::<Vec<_>>()
		.xpect_empty();
	host.close().await;
}
