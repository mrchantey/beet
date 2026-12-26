//! The guestbook's extension, driven in each browser as its user would: a site
//! shared from the panel, read, replied to and taken back.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_net::prelude::*;
use beet_net::webdriver::*;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// The id Firefox is told to give the extension, which is otherwise random.
const GECKO_UUID: &str = "5a3b4d3e-0000-4000-8000-00000000beef";
pub(super) const SITE: &str = "http://127.0.0.1/*";

#[beet_core::test(timeout_ms = 3_600_000)]
#[ignore = "builds a browser runtime"]
async fn shares_reads_replies_and_takes_back() {
	let out = build("guestbook", "guestbook").await;
	// Windows, where most users unpack one, holds no such name
	for path in ReadDir::files_recursive(&*out).unwrap() {
		path.strip_prefix(&*out)
			.unwrap()
			.to_string_lossy()
			.contains([':', '<', '>', '"', '|', '?', '*'])
			.xpect_false();
	}
	for driver in [Driver::Chromedriver, Driver::Geckodriver] {
		drive(driver, &out).await;
	}
}

/// A reply whose background is stopped once it is sent, before what came of it
/// is known, is found by the next and never sent again.
#[beet_core::test(timeout_ms = 3_600_000)]
#[ignore = "builds a browser runtime"]
async fn sends_a_reply_cut_short_once() {
	let out = build("guestbook", "guestbook").await;
	for driver in [Driver::Chromedriver, Driver::Geckodriver] {
		let book = Book::serve().await;
		let guestbook = Installed::new(driver, &out).await;
		let page = guestbook.open(book.url()).await;
		let panel = guestbook.panel().await;
		panel.click(Installed::share()).await.unwrap();
		until(&panel, "Welcome").await;

		reply_unseen(&panel, &book, "Cut short").await;
		guestbook.kill_background(driver).await;
		book.hides.store(false, Ordering::Relaxed);
		// the thread as it is now, which wakes the next
		page.navigate(&book.url()).await.unwrap();
		until(&panel, "Cut short").await;
		settled(&panel, "Sent").await;
		// and nothing of it is left for the one after to do
		guestbook.kill_background(driver).await;
		page.navigate(&book.url()).await.unwrap();
		until(&panel, "Cut short").await;
		// the tab it was sent in is still open, and asks for nothing
		asleep(&panel, driver).await;
		book.signed().xpect_eq(vec!["Cut short".to_string()]);
		guestbook.driven.kill().await.unwrap();
	}
}

/// What the debugger held as its background died is let go by the next, which
/// would otherwise neither know of it nor be able to take hold of it, and one its
/// user stopped stays so until they start it.
#[beet_core::test(timeout_ms = 3_600_000)]
#[ignore = "builds a browser runtime"]
async fn keeps_the_debugger_as_its_user_left_it() {
	const DRIVER: Driver = Driver::Chromedriver;
	let out = build("guestbook", "guestbook-full").await;
	let book = Book::serve().await;
	let guestbook = Installed::new(DRIVER, &out).await;
	guestbook.open(book.url()).await;
	let panel = guestbook.panel().await;
	panel.click(Installed::share()).await.unwrap();
	until(&panel, "Welcome").await;

	// held for as long as the reply is looked for
	reply_unseen(&panel, &book, "Held").await;
	is_held(&panel).await.xpect_true();
	guestbook.kill_background(DRIVER).await;
	is_held(&panel).await.xpect_true();
	book.hides.store(false, Ordering::Relaxed);
	// asked for anything, the browser starts another
	let woken = async || {
		panel
			.evaluate(
				"chrome.runtime.sendMessage({ method: 'GET', path: '/' })\
				 .then(() => null)",
			)
			.await
			.unwrap();
	};
	woken().await;
	is_held(&panel).await.xpect_false();
	// one with nothing typed in it, what was not answered being kept to send again
	let panel = guestbook.panel().await;
	reply(&panel, "Held again").await;

	// what `Cancel` on the browser's bar, which no driver presses, leaves behind
	panel
		.evaluate(
			"chrome.storage.local.set({ stopped: true }).then(() => null)",
		)
		.await
		.unwrap();
	guestbook.kill_background(DRIVER).await;
	woken().await;
	let stopped = "Start it again";
	let panel = guestbook.panel().await;
	panel.find_text(stopped).await;
	// a page carries on without it
	reply(&panel, "Without it").await;
	panel.click_text(stopped).await.unwrap();
	let shown = async |page: &Page| {
		page.find_text("Sent").await;
		page.evaluate(&format!("document.body.innerText.includes('{stopped}')"))
			.await
			.unwrap()
			.as_bool()
			.unwrap()
	};
	poll_ext::poll_async(async || {
		match shown(&panel).await {
			false => ControlFlow::Break(()),
			true => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap();
	guestbook.kill_background(DRIVER).await;
	shown(&guestbook.panel().await).await.xpect_false();
	guestbook.driven.kill().await.unwrap();
}

/// Whether the debugger holds any of the guestbook's tabs, which any page of the
/// extension may ask.
async fn is_held(panel: &Page) -> bool {
	panel
		.evaluate(&format!(
			"chrome.tabs.query({{ url: '{SITE}' }}).then((tabs) => \
			 Promise.all(tabs.map(({{ id }}) => chrome.debugger.sendCommand(\
			 {{ tabId: id }}, 'Page.getLayoutMetrics').then(() => true, () => \
			 false)))).then((held) => held.includes(true))"
		))
		.await
		.unwrap()
		.as_bool()
		.unwrap()
}

/// Reply from the panel in a book that shows nobody the reply, once it has been
/// sent.
async fn reply_unseen(panel: &Page, book: &Book, text: &str) {
	book.hides.store(true, Ordering::Relaxed);
	type_reply(panel, text).await;
	poll_ext::poll_async(async || {
		match book.signed().iter().any(|signed| signed == text) {
			true => ControlFlow::Break(()),
			false => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap();
}

/// Reply from the panel, waiting for the book to show it.
async fn reply(panel: &Page, text: &str) {
	type_reply(panel, text).await;
	until(panel, text).await;
}

async fn type_reply(panel: &Page, text: &str) {
	panel
		.find("#reply input")
		.await
		.type_text(text)
		.await
		.unwrap();
	panel.click("#reply button").await.unwrap();
}

/// Build the extension of the package at `tests/<dir>` on `runtime`.
pub(super) async fn build(dir: &str, runtime: &str) -> AbsPath {
	let out = AbsPath::new_workspace_rel(format!("target/extension/{runtime}"))
		.unwrap();
	let dir =
		AbsPath::new_workspace_rel(format!("crates/beet_browser/tests/{dir}"))
			.unwrap();
	(AsyncPlugin, InfraPlugin, ExtensionPlugin)
		.into_world()
		.run_async_local_then({
			let out = out.clone();
			let runtime = RuntimeName::parse(runtime).unwrap();
			async move |world| {
				ExtensionBuild::default()
					.with_runtime(runtime)
					.build(&world, &dir, &out)
					.await
			}
		})
		.await
		.unwrap()
		.xprint();
	out
}

/// A browser of its own with the guestbook's extension in it.
pub(super) struct Installed {
	pub driven: DriverSession,
	pub browser: Browser,
	/// The extension's page, which its panel shows.
	panel: String,
	/// Removed as it drops.
	profile: TempDir,
}

impl Installed {
	/// Install `extension`, its browser told what to answer its prompt.
	pub async fn new(driver: Driver, extension: &AbsPath) -> Self {
		ClientProcess::check_installed(driver).await.unwrap();
		Self::launch(driver, extension, TempDir::new().unwrap()).await
	}

	/// Close the browser and start it again as its user does, what it kept with
	/// it. A driver's extension is installed for the one session, so it is again.
	pub async fn restart(self, driver: Driver, extension: &AbsPath) -> Self {
		self.driven.kill().await.unwrap();
		Self::launch(driver, extension, self.profile).await
	}

	async fn launch(
		driver: Driver,
		extension: &AbsPath,
		profile: TempDir,
	) -> Self {
		let (scheme, args) = match driver {
			Driver::Chromedriver => ("chrome-extension", vec![
				"--enable-unsafe-extension-debugging".to_string(),
			]),
			Driver::Geckodriver => {
				let uuids = format!(
					"{{\\\"guestbook@example.org\\\":\\\"{GECKO_UUID}\\\"}}"
				);
				fs_ext::write(
					profile.join("user.js"),
					format!(
						"user_pref(\"extensions.webextensions.uuids\", \"{uuids}\");\n\
						 user_pref(\"extensions.webextOptionalPermissionPrompts\", false);\n\
						 user_pref(\"extensions.webextensions.keepStorageOnUninstall\", true);\n\
						 user_pref(\"extensions.background.idle.timeout\", 3000);\n"
					),
				)
				.unwrap();
				("moz-extension", vec![])
			}
		};
		let driven = DriverSession::launch(
			Client::unique()
				.unwrap()
				.with_driver(driver)
				.with_system_access(true),
			NewSessionOptions::default()
				.with_extra_args(args)
				.with_user_data_dir(profile.path().clone()),
		)
		.await
		.unwrap();
		let session = driven.session().clone();
		let id = session.install_extension(extension).await.unwrap();
		let guestbook = Self {
			browser: Browser::new(BidiBrowser::new(session)),
			panel: format!("{scheme}://{}/panel.html", match driver {
				Driver::Geckodriver => GECKO_UUID,
				Driver::Chromedriver => &id,
			}),
			driven,
			profile,
		};
		if let Driver::Chromedriver = driver {
			// what the prompt would answer, which no driver can press
			guestbook
				.open("chrome://extensions/".into())
				.await
				.evaluate(&format!(
					"chrome.developerPrivate.addHostPermission('{id}', \
					 '{SITE}').then(() => null)"
				))
				.await
				.unwrap();
		}
		guestbook
	}

	/// The button that shares the guestbook's site.
	pub fn share() -> Locator { Locator::css(format!("[data-share='{SITE}']")) }

	pub async fn open(&self, url: String) -> Page {
		let tab = self.browser.open(Url::coerce(url), true).await.unwrap();
		Page::new(BidiPage::new(self.driven.session().clone(), tab.as_str()))
	}

	pub async fn panel(&self) -> Page { self.open(self.panel.clone()).await }

	/// End the background as its browser may at any moment.
	async fn kill_background(&self, driver: Driver) {
		match driver {
			Driver::Chromedriver => self.kill_worker().await,
			Driver::Geckodriver => self.kill_event_page().await,
		}
	}

	/// By a window of Firefox's own, which may ask anything of an extension.
	async fn kill_event_page(&self) {
		let session = self.driven.session();
		let windows = session
			.command(
				"browsingContext.getTree",
				value!({ "moz:scope": "chrome", "maxDepth": 0 }),
			)
			.await
			.unwrap();
		let answer = session
			.command(
				"script.evaluate",
				value!({
					"expression": "WebExtensionPolicy.getByID('guestbook@example.org')\
						.extension.terminateBackground({ disableResetIdleForTest: true })",
					"target": {
						"context": windows["result"]["contexts"][0]["context"].clone()
					},
					"awaitPromise": true
				}),
			)
			.await
			.unwrap();
		answer["result"]["type"].xpect_eq(value!("success"));
	}

	/// This extension's own, a browser having others.
	async fn kill_worker(&self) {
		let origin = self.panel.trim_end_matches("panel.html");
		let send = async |method: &str, params: Value| {
			self.driven
				.session()
				.command(
					"goog:cdp.sendCommand",
					value!({ "method": method, "params": params }),
				)
				.await
				.unwrap()["result"]["result"]
				.clone()
		};
		let targets = send("Target.getTargets", value!({})).await;
		let worker = targets["targetInfos"]
			.as_list()
			.unwrap()
			.iter()
			.find(|target| {
				target["type"] == Value::from("service_worker")
					&& target["url"]
						.as_str()
						.is_ok_and(|url| url.starts_with(origin))
			})
			.unwrap()["targetId"]
			.clone();
		send("Target.closeTarget", value!({ "targetId": worker })).await;
	}
}

async fn drive(driver: Driver, extension: &AbsPath) {
	let served = Book::serve().await;
	let origin = &served.origin;
	let guestbook = Installed::new(driver, extension).await;
	let book = guestbook.open(served.url()).await;
	// a site its user never shares
	let elsewhere = guestbook
		.open(origin.replace("127.0.0.1", "localhost") + "/")
		.await;
	elsewhere.find_text("Not shared").await;
	let panel = guestbook.panel().await;

	// nothing is read before it is shared
	let share = Installed::share();
	panel.find(share.clone()).await;
	kept(&panel).await.xpect_eq(Vec::<String>::new());
	panel.click(share.clone()).await.unwrap();
	until(&panel, "Welcome").await;

	// the site is shared, so only the policy stops the extension writing to it:
	// its entry declares nothing sent
	panel
		.evaluate(&format!(
			"fetch('{origin}/sign?text=Unasked').then(() => 'sent', () => 'refused')"
		))
		.await
		.unwrap()
		.xpect_eq(Value::from("refused"));

	// a reply is signed through a tab of its own, what its user was writing in
	// theirs left as it was
	book.find("#reply input")
		.await
		.type_text("Half a thought")
		.await
		.unwrap();
	reply(&panel, "From the panel").await;
	panel.find_text("Sent").await;
	served.signed().xpect_eq(vec!["From the panel".to_string()]);
	book.evaluate("document.querySelector('#reply input').value")
		.await
		.unwrap()
		.xpect_eq(value!("Half a thought"));

	// the browser stops the background, and the page's next change wakes it
	asleep(&panel, driver).await;
	book.evaluate(
		"document.querySelector('#messages').insertAdjacentHTML('beforeend', \
		 '<li id=\"late\"><b>Ida</b> <q>While it slept</q></li>')",
	)
	.await
	.unwrap();
	until(&panel, "While it slept").await;

	// taken back, its page is asked nothing more though its tab is open, and what
	// was read goes with it
	stored(&panel, "Welcome").await.xpect_true();
	let after = panel
		.evaluate(
			"(globalThis.browser ?? chrome).runtime.sendMessage({ method: 'POST', \
			 path: '/after-taking-back' }).then(({ html }) => html)",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string();
	after
		.matches("took the page's site back")
		.count()
		.xpect_eq(2);
	panel.find(share).await;
	poll_ext::poll_async(async || {
		match !stored(&panel, "Welcome").await && kept(&panel).await.is_empty()
		{
			true => ControlFlow::Break(()),
			false => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap();
	stored(&panel, "Not shared").await.xpect_false();
	guestbook.driven.kill().await.unwrap();
}

/// Wait for the panel to show the one reply it holds as `state`.
async fn settled(panel: &Page, state: &str) {
	let start = Instant::now();
	loop {
		let shown = panel
			.evaluate(
				"[...document.querySelectorAll('#replies span')].map((state) \
				 => state.textContent).join()",
			)
			.await
			.unwrap();
		if shown == Value::from(state) {
			return;
		}
		if start.elapsed() > Duration::from_secs(30) {
			panic!("the panel shows its reply as {shown:?} and never {state}");
		}
		time_ext::sleep_millis(100).await;
	}
}

/// What the panel shows of the book.
async fn kept(panel: &Page) -> Vec<String> {
	panel
		.evaluate(
			"[...document.querySelectorAll('#messages q')].map((said) => \
			 said.textContent)",
		)
		.await
		.unwrap()
		.as_list()
		.unwrap()
		.iter()
		.map(|said| said.as_str().unwrap().to_string())
		.collect()
}

/// Wait for the panel to show a message saying `text`.
pub(super) async fn until(panel: &Page, text: &str) {
	let start = Instant::now();
	while !kept(panel).await.iter().any(|said| said == text) {
		if start.elapsed() > Duration::from_secs(30) {
			panic!(
				"the panel never showed {text:?}: {}",
				panel
					.evaluate("document.documentElement.outerHTML")
					.await
					.unwrap()
			);
		}
		time_ext::sleep_millis(100).await;
	}
}

/// Whether the extension keeps anything saying `text` on its user's disk.
pub(super) async fn stored(panel: &Page, text: &str) -> bool {
	panel
		.evaluate(&format!(
			"(async () => {{
				const result = (request) => new Promise((done, fail) => {{
					request.onsuccess = () => done(request.result);
					request.onerror = () => fail(request.error);
				}});
				for (const {{ name }} of await indexedDB.databases()) {{
					const db = await result(indexedDB.open(name));
					try {{
						for (const store of db.objectStoreNames) {{
							const values = await result(db.transaction(store).objectStore(store).getAll());
							const said = (value) => value instanceof ArrayBuffer || ArrayBuffer.isView(value) ? new TextDecoder().decode(value) : JSON.stringify(value) ?? '';
							if (values.some((value) => said(value).includes({}))) return true;
						}}
					}} finally {{ db.close(); }}
				}}
				return false;
			}})()",
			Value::from(text).to_json_string()
		))
		.await
		.unwrap()
		.as_bool()
		.unwrap()
}

/// Wait for the browser to stop the extension's background.
pub(super) async fn asleep(panel: &Page, driver: Driver) {
	let stopped = match driver {
		Driver::Chromedriver => {
			"chrome.runtime.getContexts({ contextTypes: ['BACKGROUND'] })\
			 .then((running) => running.length === 0)"
		}
		Driver::Geckodriver => "browser.extension.getBackgroundPage() === null",
	};
	let start = Instant::now();
	while !panel.evaluate(stopped).await.unwrap().as_bool().unwrap() {
		if start.elapsed() > Duration::from_secs(120) {
			panic!("{driver:?} never stopped the background");
		}
		time_ext::sleep(Duration::from_secs(1)).await;
	}
}

/// A guestbook served on a loopback port. At `localhost` it is another, nobody's
/// to read.
#[derive(Clone)]
pub(super) struct Book {
	pub origin: String,
	/// What has been signed in it, in order.
	signed: Arc<Mutex<Vec<String>>>,
	/// Whether it shows nobody what is signed.
	hides: Arc<AtomicBool>,
}

impl Book {
	pub async fn serve() -> Self {
		let mut this = Self {
			origin: default(),
			signed: default(),
			hides: default(),
		};
		let book = this.clone();
		this.origin = serve_pages(move |request| book.answer(request)).await;
		this
	}

	/// Where it is read.
	pub fn url(&self) -> String { format!("{}/", self.origin) }

	/// What has been signed in it, in order.
	pub fn signed(&self) -> Vec<String> { self.signed.lock().unwrap().clone() }

	fn answer(&self, request: &Request) -> Response {
		if request.path_string() == "/sign" {
			if let Some(text) = request.get_param("text") {
				self.signed.lock().unwrap().push(text.to_string());
			}
			return Response::see_other("/");
		}
		let elsewhere = request
			.headers()
			.first_raw("host")
			.is_some_and(|host| host.starts_with("localhost"));
		let seed = match elsewhere {
			true => "Not shared",
			false => "Welcome",
		};
		let signed = match self.hides.load(Ordering::Relaxed) {
			true => default(),
			false => self.signed(),
		};
		let messages = core::iter::once(("Ada", seed.to_string()))
			.chain(signed.into_iter().map(|text| ("Visitor", text)))
			.enumerate()
			.map(|(i, (author, text))| GuestbookMessage {
				id: format!("m{i}").into(),
				author: author.into(),
				text,
			})
			.collect::<Vec<_>>();
		Response::ok_body(Guestbook::html(&messages), MediaType::Html)
	}
}

/// Serve what `answer` does on a loopback port, answering its origin.
pub(super) async fn serve_pages(
	answer: impl 'static + Send + Sync + Clone + Fn(&Request) -> Response,
) -> String {
	HttpServer::spawn_test_world(move |app, (mut server, on_spawn)| {
		// a site is shared by its host, which no answer moves
		server.canonical = false;
		app.add_plugins(ServerPlugin)
			.spawn((server, on_spawn, children![exchange_ext::handler(
				move |cx| answer(&cx.input)
			)]));
	})
	.await
	.trim_end_matches('/')
	.to_string()
}
