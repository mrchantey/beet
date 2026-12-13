//! The committed page-driving checks for the browser bootstrap: a page whose
//! `<Wasm package entry [server]>` names an entry boots the built binary in
//! headless chromium through the in-house webdriver, and the console says the
//! entry resolved through the http package store and ran. The whole launch path the
//! terminal and the server share, run in a tab:
//!
//! - the headless boot: `beet-min` on `examples/wasm/hello.bsx`, the
//!   `just serve-wasm` page's launch, logs the greeting and exits;
//! - the DOM boot: `beet-ui` on `examples/ui/scene_editor.bsx` with
//!   `--server=dom` boots its `DomServer`, lands its navigator on `/`, the
//!   page's own url, paints the scene into the body once it settles (a
//!   loader page holds no served scene to adopt, so this one paint replaces
//!   it), and takes input: its edit button opens the editor, and a click on
//!   a tree row selects it and the inspector appears. The served entry's own
//!   page adopts instead, which `tests/scene_editor.rs` proves in a tab;
//! - the worker boot: `beet-sw`, registered by the page's
//!   `<ServiceWorkerScript/>`, takes the tab, and once the browser's replica is
//!   marked edited answers a navigation itself, rendering the scene editor
//!   example's page from the package's compiled form with no compiler.
//!
//! Ignored by default since they need the wasm runtimes and a browser on PATH:
//!
//! ```sh
//! just check-wasm-boot   # builds the runtimes, then runs these (needs chromedriver + a chromium)
//! ```

use super::browser_check::*;
use beet::prelude::webdriver::*;
use beet::prelude::*;

/// Serve `page`, open it, and drain the console until `needle` appears,
/// failing on a panic or the deadline; the log so far and the still-open
/// browser are returned for further assertions.
async fn boot_until(
	page: String,
	linked: LinkedPackage,
	needle: &str,
) -> (String, Browser) {
	let port = serve_wasm_page(page, linked).await.unwrap();
	let url = format!("http://127.0.0.1:{port}/");
	let mut browser =
		Browser::new_with_opts(Client::unique().unwrap(), default())
			.await
			.unwrap();
	let console = browser.console().await.unwrap();
	browser.navigate(&url).await.unwrap();
	// the module fetch, the entry's reads over http, the boot
	let mut log = String::new();
	let deadline = Instant::now() + Duration::from_secs(120);
	while !log.contains(needle) {
		drain(&console, &mut log);
		if log.contains("panicked") {
			panic!("the browser process panicked. console:\n{log}");
		}
		if Instant::now() > deadline {
			panic!("the console never said `{needle}`. console:\n{log}");
		}
		time_ext::sleep(Duration::from_millis(500)).await;
	}
	// whatever follows the landing lands too
	time_ext::sleep(Duration::from_secs(2)).await;
	drain(&console, &mut log);
	(log, browser)
}

#[beet::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-min` + chromedriver"]
async fn browser_headless_boot() {
	CheckRuntime::MIN.require();
	let linked = CheckRuntime::MIN.linked().await.unwrap();
	let launch = BootstrapConfig {
		package: Some(StoreUri::http(&Url::coerce("/examples/wasm")).unwrap()),
		entry: Some("hello.bsx".into()),
		..default()
	};
	let page =
		wasm_page(CheckRuntime::MIN.loader(&linked, launch).unwrap()).unwrap();
	let (log, browser) = boot_until(
		page,
		linked,
		"Edit examples/wasm/hello.bsx and the page live-reloads.",
	)
	.await;
	browser.kill().await.unwrap();
	log.as_str()
		.xpect_contains("Hello from beet, running headless in your browser.")
		.xnot()
		.xpect_contains("ERROR");
}

#[beet::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn browser_dom_boot() {
	CheckRuntime::UI.require();
	let linked = CheckRuntime::UI.linked().await.unwrap();
	let launch = BootstrapConfig {
		package: Some(StoreUri::http(&Url::coerce("/examples/ui")).unwrap()),
		entry: Some("scene_editor.bsx".into()),
		server: Some(ServerFilter::new("dom")),
		..default()
	};
	let page =
		wasm_page(CheckRuntime::UI.loader(&linked, launch).unwrap()).unwrap();
	// what the DOM host logs once its navigator binds the page at the request
	// path and, the scene having landed, paints it (see `DomHost`); the run
	// then parks on the server, still up and quiet
	let (log, browser) = boot_until(page, linked, "dom host painted /").await;
	// the world's paint replaced the loader page's body (nothing served to
	// adopt): the scene's heading is in the document, bound to its entity
	let heading = browser
		.evaluate_value(
			"[document.querySelector('h1')?.textContent, \
			 typeof document.querySelector('h1')?.beetEntity].join(':')",
		)
		.await
		.unwrap()
		.to_string();
	// the input path: the page's edit button (the first marked with the boot
	// intent) opens the editor on its route, then a trusted click on a tree
	// row reaches its entity, selects it, and the inspector generates for it
	browser
		.click(&format!("nav [{}]", PreBoot::INTENT))
		.await
		.unwrap();
	browser.click(".scene-tree-row").await.unwrap();
	browser.find(".scene-inspector-title").await;
	browser
		.find(".scene-tree-row")
		.await
		.xpect_attr("aria-selected", "true")
		.await;
	browser.kill().await.unwrap();
	log.as_str()
		.xpect_contains("dom host landed /")
		.xnot()
		.xpect_contains("ERROR");
	heading.xpect_contains("Garden:bigint");
}

#[beet::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-sw` + chromedriver"]
async fn browser_worker_boot() {
	CheckRuntime::SW.require();
	// the compiled form a worker reads, as the example's publisher writes it
	let linked = CheckRuntime::SW.linked().await.unwrap();
	let page = wasm_page(rsx! { <ServiceWorkerScript/> }).unwrap();
	let port = serve_wasm_page(page, linked).await.unwrap();
	let mut browser =
		Browser::new_with_opts(Client::unique().unwrap(), default())
			.await
			.unwrap();
	let console = browser.console().await.unwrap();
	browser
		.navigate(&format!("http://127.0.0.1:{port}/"))
		.await
		.unwrap();
	browser
		.evaluate_value(
			"navigator.serviceWorker.ready.then(() => new Promise((done) => { \
			const check = () => navigator.serviceWorker.controller ? done(true) : setTimeout(check, 100); check(); }))",
		)
		.await
		.unwrap();
	// the replica marked edited, as a tab's first edit marks it, and announced
	let mark = StoreUri::http(&Url::coerce("/examples/ui"))
		.unwrap()
		.replica_mark();
	browser
		.evaluate_value(&format!(
			"new Promise((done) => {{ const open = indexedDB.open({db:?}); \
			open.onupgradeneeded = () => open.result.createObjectStore({store:?}); \
			open.onsuccess = () => {{ const db = open.result; const tx = db.transaction({store:?}, 'readwrite'); \
			tx.objectStore({store:?}).put(new Uint8Array([49]), {mark:?}); \
			tx.oncomplete = () => {{ db.close(); new BroadcastChannel({mark:?}).postMessage('written'); done(true); }}; }}; }})",
			db = StoreReplica::MARK_DB,
			store = StoreReplica::MARK_STORE,
		))
		.await
		.unwrap();
	browser
		.navigate(&format!("http://127.0.0.1:{port}/about"))
		.await
		.unwrap();
	browser.find("h1").await.xpect_text("About").await;
	let mut log = String::new();
	drain(&console, &mut log);
	browser.kill().await.unwrap();
	log.as_str().xnot().xpect_contains("ERROR");
}
