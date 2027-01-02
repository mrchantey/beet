//! A thread posted to from real tabs: the on-disk
//! `examples/thread/group_chat.bsx` served over http, each page booting the
//! example's tab entry in a runtime of its own, whose window takes the thread
//! from the server and sends back what is posted. And a factory's session in
//! one, `examples/thread/factory_sessions.bsx`, its list and its review's
//! decisions the server's.
//!
//! Run: chromedriver + chromium on PATH, then
//! ```sh
//! just test-thread-browser   # builds beet-thread.wasm, then runs this
//! ```
beet::test_main!();

use beet::net::prelude::webdriver::*;
use beet::prelude::*;

/// A page beside the example's own whose agent echoes each post, held by the
/// server while a tab shows it.
const ECHO_ROUTE: &str = r#"<Route path="echo" {(PrefabPage, MountThreadStore{path:"threads/echo"}, ThreadTabs{admits:Local}, HoldThread{source:Document("templates/Echo.bsx")})}>
	<template>
		<Thread bx:ref="echo" {PageWindow}/>
		<ThreadView {ThreadRef($entity:echo)}/>
		<CreatePostForm {ThreadRef($entity:echo)}/>
	</template>
</Route>"#;

/// The tab's half of [`ECHO_ROUTE`].
const ECHO_TAB: &str = r#"<Route path="echo" {PrefabPage}>
	<template>
		<Thread bx:ref="echo" {TabWindow}/>
		<ThreadView {ThreadRef($entity:echo)}/>
		<CreatePostForm {ThreadRef($entity:echo)}/>
	</template>
</Route>
</Router>"#;

const ECHO: &str = r#"<Thread {Sequence}>
	<Repeat><Sequence>
		<Actor kind="Person" {DocMeta{title:"Person"}} {UserInput}/>
		<Actor kind="Agent" {MockPostStreamer}/>
	</Sequence></Repeat>
</Thread>"#;

/// The example in a temp dir, its threads kept there and its server on a port
/// of its own, which a restart keeps.
struct Chat {
	dir: TempDir,
	port: u16,
}

impl Chat {
	fn new() -> Self {
		let chat = Self {
			dir: TempDir::new().unwrap(),
			port: HttpServer::free_port().unwrap(),
		};
		let example = fs_ext::workspace_root().join("examples/thread");
		let read =
			|path: &str| fs_ext::read_to_string(example.join(path)).unwrap();
		// each edit is asserted, so the example moving on fails here
		let edit = |source: String, from: &str, to: &str| {
			source.contains(from).xpect_true();
			source.replace(from, to)
		};
		let entry = read("group_chat.bsx");
		let entry = edit(
			entry,
			"(TuiServer, HttpServer{default_boot:false}, SshTuiServer{default_boot:false}, SweepDescendants)",
			&format!("HttpServer{{port:{}, canonical:false}}", chat.port),
		);
		let entry = edit(
			entry,
			"\"target/group_chat\"",
			&format!("\"{}\"", chat.dir.join("threads")),
		);
		let entry = edit(
			entry,
			"\"examples/thread/group_chat\"",
			&format!("\"{}\"", chat.dir.join("group_chat")),
		);
		let entry = edit(entry, "</Router>", &format!("{ECHO_ROUTE}</Router>"));
		chat.write("main.bsx", entry);
		chat.write("templates/TabShell.bsx", read("templates/TabShell.bsx"));
		chat.write("templates/Echo.bsx", ECHO.into());
		chat.write(
			"group_chat/main.bsx",
			edit(read("group_chat/main.bsx"), "</Router>", ECHO_TAB),
		);
		let runtime = "runtime/beet-thread/browser";
		for file in ["main.wasm", "main.js"] {
			fs_ext::copy(
				example.join(runtime).join(file),
				chat.dir.join(runtime).join(file),
			)
			.unwrap_or_else(|err| {
				panic!("no `{file}`, run `just build-wasm-thread`: {err}")
			});
		}
		chat
	}

	fn write(&self, path: &str, content: String) {
		fs_ext::write(self.dir.join(path), content).unwrap();
	}

	/// Serve the entry as `beet --entry=<dir>` does, a browser beside it.
	async fn serve(&self) -> PageHarness {
		let dir = self.dir.to_string();
		PageHarness::serve_app(move |app| {
			app.add_plugins(RouterPlugin)
				.install_types::<(ThreadPlugin, ThreadUiPlugin)>();
			// the features the beet cli serves the example with, whose names
			// its requirement reads
			app.world_mut().spawn(
				["thread", "tui", "ssh"]
					.into_iter()
					.fold(
						CrateRegistration::new(
							"beet",
							Version::parse(env!("CARGO_PKG_VERSION")).unwrap(),
						),
						CrateRegistration::with_feature,
					)
					.with_skip_prefix(),
			);
			app.world_mut().run_async_local(async move |world| {
				let resolved =
					entry_build::resolve_entry_path(None, None, &dir).await?;
				entry_build::load_launch(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					false,
					&[],
				)
				.await
				.map(|_| ())
			});
		})
		.await
		.unwrap()
	}

	fn url(&self, path: &str) -> String {
		format!("http://localhost:{}/{path}", self.port)
	}

	/// Show `path` in `page` until its runtime has its thread, which draws the
	/// composer.
	async fn open(&self, page: &Page, path: &str) {
		page.navigate(&self.url(path)).await.unwrap();
		until(page, "document.querySelector('form input') !== null").await;
	}
}

/// Poll until `script` answers true, a tab booting included, a timeout naming
/// what the page shows instead.
async fn until(page: &Page, script: &str) {
	let answered = poll_ext::poll_async_with(
		async || {
			let held = match page.evaluate(script).await {
				Ok(value) => value.as_bool().unwrap_or_default(),
				Err(_) => false,
			};
			Ok(match held {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			})
		},
		Duration::from_secs(40),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await;
	if let Err(err) = answered {
		let shown = page.evaluate("document.body.innerText").await;
		panic!("never `{script}`: {err}\nthe page shows: {shown:?}");
	}
}

/// Until `page` shows `text`.
async fn shows(page: &Page, text: &str) {
	until(page, &format!("document.body.innerText.includes({text:?})")).await;
}

/// Type `text` in the composer of `page` and press its button.
async fn post(page: &Page, text: &str) {
	page.find("form input").await.type_text(text).await.unwrap();
	page.find("form button").await.click().await.unwrap();
}

/// Two tabs on one thread each show what the other posts with no page load,
/// and the served html alone holds it, the rows themselves unreachable.
#[beet::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-thread`"]
async fn two_tabs_share_a_thread() {
	let chat = Chat::new();
	let ann = chat.serve().await;
	let bob = DrivenPage::new().await.unwrap();
	chat.open(&ann, "").await;
	chat.open(&bob, "guest").await;
	for page in [ann.page(), bob.page()] {
		page.evaluate("window.kept = true").await.unwrap();
	}
	post(&ann, "hello from ann").await;
	shows(&bob, "hello from ann").await;
	shows(&ann, "hello from ann").await;
	// the composer empties once it is posted
	until(&ann, "document.querySelector('form input').value === ''").await;
	post(&bob, "hello from bob").await;
	shows(&ann, "hello from bob").await;
	for page in [ann.page(), bob.page()] {
		until(page, "window.kept === true").await;
	}
	// what is served to a tab lists no thread and holds none
	for path in ["threads", "tab/threads", "tab/../threads", "tab"] {
		Request::get(chat.url(path))
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap_or_default()
			.contains("hello from ann")
			.xpect_false();
	}
	bob.kill().await.unwrap();
	ann.kill().await.unwrap();
}

/// An agent the server runs answers in the tab, the view following it down
/// and leaving a reader who scrolled up where they are.
#[beet::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-thread`"]
async fn a_reply_is_followed() {
	let chat = Chat::new();
	let page = chat.serve().await;
	page.set_viewport(800, 400).await.unwrap();
	chat.open(&page, "echo").await;
	let scroller = "[...document.querySelectorAll('body *')].find((node) => node.scrollHeight > node.clientHeight + 1 && getComputedStyle(node).overflowY === 'auto')";
	for index in 0..8 {
		post(&page, &format!("question {index}")).await;
		until(
			&page,
			&format!(
				"document.body.innerText.split('question {index}').length > 2"
			),
		)
		.await;
	}
	until(
		&page,
		&format!("(() => {{ const at = {scroller}; return !!at && at.scrollHeight - at.clientHeight - at.scrollTop <= 2 }})()"),
	)
	.await;
	// a reader who scrolled up stays there as more lands
	page.evaluate(&format!("{scroller}.scrollTop = 40"))
		.await
		.unwrap();
	time_ext::sleep(Duration::from_millis(500)).await;
	post(&page, "one more").await;
	until(
		&page,
		"document.body.textContent.split('one more').length > 2",
	)
	.await;
	time_ext::sleep(Duration::from_millis(500)).await;
	until(&page, &format!("Math.abs({scroller}.scrollTop - 40) <= 2")).await;
	page.kill().await.unwrap();
}

/// A tab outlives its server: what was posted before a restart and after are
/// both shown, with no page load.
#[beet::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-thread`"]
async fn a_tab_outlives_its_server() {
	let chat = Chat::new();
	let mut page = chat.serve().await;
	chat.open(&page, "").await;
	page.evaluate("window.kept = true").await.unwrap();
	post(&page, "before the restart").await;
	shows(&page, "before the restart").await;
	page.stop_server().unwrap();
	// refused while away, the text kept
	time_ext::sleep(Duration::from_secs(1)).await;
	post(&page, "while away").await;
	until(&page, "document.querySelector('[role=alert]') !== null").await;
	until(
		&page,
		"document.querySelector('form input').value === 'while away'",
	)
	.await;
	let again = chat.serve().await;
	poll_ext::poll_async_with(
		async || {
			page.find("form button").await.click().await?;
			time_ext::sleep(Duration::from_millis(500)).await;
			Ok(
				match page
					.evaluate(
						"document.querySelector('form input').value === ''",
					)
					.await?
					.as_bool()?
				{
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				},
			)
		},
		Duration::from_secs(40),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await
	.unwrap();
	shows(&page, "before the restart").await;
	shows(&page, "while away").await;
	// however often it was clicked
	until(
		&page,
		"document.body.innerText.split('while away').length === 2",
	)
	.await;
	until(&page, "window.kept === true").await;
	again.kill().await.unwrap();
	page.kill().await.unwrap();
}

/// A browser that never signed in is shown nothing of a session, its folder
/// naming nobody, and one that did answers its review there: the list and the
/// decisions are the server's islands in the tab's own page, each press posted
/// and back at the window, which holds the answer.
#[beet::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-thread`"]
async fn a_review_is_answered_in_its_sessions_tab() {
	let dir = TempDir::new().unwrap();
	let example = fs_ext::workspace_root().join("examples/thread");
	for folder in ["factory", "factory_sessions", "runtime"] {
		fs_ext::copy_recursive(example.join(folder), dir.join(folder)).unwrap();
	}
	fs_ext::copy(
		example.join("templates/TabShell.bsx"),
		dir.join("templates/TabShell.bsx"),
	)
	.unwrap();
	// each edit is asserted, so the example moving on fails here
	let entry = [
		("feature:factory", "feature:tui".to_string()),
		("examples/thread", dir.to_string()),
		("target/factory_sessions", dir.join("kept").to_string()),
	]
	.into_iter()
	.fold(
		fs_ext::read_to_string(example.join("factory_sessions.bsx")).unwrap(),
		|entry, (from, to)| {
			entry.contains(from).xpect_true();
			entry.replace(from, &to)
		},
	);
	fs_ext::write(dir.join("main.bsx"), entry).unwrap();
	let mut host = BrowserHost::serve_with_plugins(
		FsStore::new(dir.path().clone()),
		"main.bsx",
		"serve",
		|app: &mut App| {
			app.install_types::<(ThreadPlugin, ThreadUiPlugin)>()
				.add_plugins(FactoryPlugin);
		},
	)
	.await;

	// closed to whoever has yet to sign in, the thread, the list and the
	// decisions alike
	host.load("/sessions/r1/roof").await;
	shows(&host, ThreadReaders::CLOSED).await;
	until(
		&host,
		"document.body.innerText.split('No session here is open to you.').length === 3",
	)
	.await;
	for closed in ["What covers it?", "r1, stopped"] {
		until(
			&host,
			&format!(
				"!document.documentElement.outerHTML.includes({closed:?})"
			),
		)
		.await;
	}
	until(
		&host,
		"[...document.querySelectorAll('form:not([action]) input')].every((input) => input.offsetParent === null)",
	)
	.await;

	let login = OperatorLogin {
		path: dir.join("kept/operator.json").to_string().into(),
		..default()
	};
	let link = login.link().unwrap().path_and_query();
	host.load(&link).await;
	host.find("form button").await.click().await.unwrap();
	until(&host, "location.pathname === '/sessions'").await;
	shows(&host, "r1, stopped").await;

	host.load("/sessions/r1/roof").await;
	let composer =
		"document.querySelector('form:not([action]) input') !== null";
	until(&host, composer).await;
	shows(&host, "What covers it?").await;
	host.find("button[name=option][value=b]")
		.await
		.click()
		.await
		.unwrap();
	shows(&host, "● b)").await;
	until(&host, "location.pathname === '/sessions/r1/roof'").await;
	until(&host, composer).await;
	fs_ext::read_to_string(
		dir.join("factory/plans/started/roof/reviews/1-tiles/2-draft.md"),
	)
	.unwrap()
	.xpect_contains("1. b)");
	host.close().await;
}
