//! An extension's user signing in to their own account, driven in each browser:
//! signed in by its window, still so once the browser restarts, and what a shared
//! site holds kept out of their account throughout.
use super::guestbook_test::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::webdriver::*;

/// The user's provider, which lends the names beneath its own.
const PROVIDER: &str = "pds.example";
/// The user's handle, lent by their provider.
const HANDLE: &str = "beetlover.pds.example";
/// The site whose client the extension is.
const HOMEPAGE: &str = "https://garden.example";

#[beet_core::test(timeout_ms = 3_600_000)]
#[ignore = "builds a browser runtime"]
async fn signs_in_and_stays_so() {
	let out = build("sign_in", "guestbook-sign-in").await;
	let background = out.join("background.js");
	let script = fs_ext::read_to_string(&background).unwrap();
	for driver in [Driver::Chromedriver, Driver::Geckodriver] {
		let did = Did::parse(EmulatorPds::TEST_DID).unwrap();
		let pds = TestPds::spawn_apart(did.clone()).await;
		pds.set_handle(&did, HANDLE).await;
		let book = Book::serve().await;
		fs_ext::write(
			&background,
			format!("{}{script}", stand_in(&pds, &book.origin)),
		)
		.unwrap();
		drive(driver, &out, &pds, &book).await;
	}
}

async fn drive(driver: Driver, out: &AbsPath, pds: &TestPds, served: &Book) {
	let garden = Installed::new(driver, out).await;
	let book = garden.open(served.url()).await;
	let panel = garden.panel().await;
	let redirect = panel
		.evaluate("(globalThis.browser ?? chrome).identity.getRedirectURL()")
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string();
	pds.publish_client(OAuthPublic::metadata(
		HOMEPAGE,
		"Garden",
		AtprotoOAuth::ATPROTO,
		&[redirect.into()],
	));

	// a visitor reads a site
	panel.click(Installed::share()).await.unwrap();
	until(&panel, "Welcome").await;

	// turned down, and told so
	submit(&panel).await;
	consent(&garden, &panel, "Deny").await;
	shows(&panel, "access_denied").await;

	// longer in the window than an idle background is let live
	submit(&panel).await;
	time_ext::sleep(match driver {
		Driver::Chromedriver => Duration::from_secs(40),
		// which the test has its browser stop in 3
		Driver::Geckodriver => Duration::from_secs(8),
	})
	.await;
	consent(&garden, &panel, "Approve").await;
	shows(&panel, "Signed in as").await;
	shows(&panel, HANDLE).await;

	// it asked for nothing of theirs, and what was read is where it was
	pds.seen()
		.scopes
		.iter()
		.all(|scope| scope == AtprotoOAuth::ATPROTO)
		.xpect_true();
	until(&panel, "Welcome").await;

	sends_only_what_is_declared(&panel, &book, served).await;
	reaches_any_provider(&panel).await;

	// what a visitor had read goes as its site is taken back signed in
	stored(&panel, "Welcome").await.xpect_true();
	panel.click_text("Take back").await.unwrap();
	poll_ext::poll_async(async || {
		match stored(&panel, "Welcome").await {
			false => ControlFlow::Break(()),
			true => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap();

	// the background's next start knows them, and so does the browser's
	asleep(&panel, driver).await;
	shows(&garden.panel().await, HANDLE).await;
	let garden = garden.restart(driver, out).await;
	let panel = garden.panel().await;
	shows(&panel, HANDLE).await;
	// nothing was written to their account, public or not
	pds.host
		.rows()
		.partition(pds.did.as_str())
		.unwrap()
		.table::<HostedRecord>()
		.get_all()
		.await
		.unwrap()
		.len()
		.xpect_eq(0);

	panel.click_text("Sign out").await.unwrap();
	shows(&panel, "Sign in").await;
	pds.seen().revocations.xpect_eq(1);
	garden.driven.kill().await.unwrap();
}

/// With the browser letting any https host through, the runtime alone holds what
/// was read to the hosts declared, whoever asks.
async fn sends_only_what_is_declared(panel: &Page, book: &Page, served: &Book) {
	let forward = async |route: &str, to: &str, undeclared: bool| {
		panel
			.evaluate(&format!(
				"(globalThis.browser ?? chrome).runtime.sendMessage({{
					method: 'POST',
					path: '{route}?to=' + encodeURIComponent('{to}') + '&undeclared={undeclared}',
				}}).then(({{ html }}) => html)"
			))
			.await
			.unwrap()
			.as_str()
			.unwrap()
			.to_string()
	};
	// by the route's own check, or by the runtime's as anything leaves it
	let refused = async |route: &str, to: &str, undeclared: bool, by: &str| {
		forward(route, to, undeclared).await.xpect_contains(by);
	};
	let (route, runtime) = ("is not declared", "this runtime sends nothing to");
	let elsewhere = "https://elsewhere.example";
	// a route sending past its own check, one held to it, and a scene declaring
	// a host the build never saw
	refused("/forward", elsewhere, true, runtime).await;
	refused("/forward", elsewhere, false, route).await;
	refused("/elsewhere/forward", elsewhere, false, runtime).await;
	refused("/elsewhere/forward", elsewhere, true, runtime).await;
	// in the clear, even to a host declared
	refused("/forward", "http://model.example", true, runtime).await;
	refused("/forward", "http://model.example", false, route).await;

	// the site's own script, asking the extension to
	let id = panel
		.evaluate("(globalThis.browser ?? chrome).runtime.id")
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string();
	let extension = panel
		.evaluate("location.origin")
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string();
	book.evaluate(&format!(
		"(async () => {{
			const path = '/forward?undeclared=true&to=' + encodeURIComponent('{elsewhere}');
			const message = {{ method: 'POST', path }};
			const api = globalThis.browser ?? globalThis.chrome;
			const asked = await Promise.allSettled([
				(async () => api.runtime.sendMessage('{id}', message))(),
				(async () => api.runtime.sendMessage(message))(),
				fetch('{extension}' + path, {{ method: 'POST' }}),
			]);
			postMessage(message, '*');
			return asked.map(({{ status, value }}) => value === undefined ? 'rejected' : status);
		}})()"
	))
	.await
	.unwrap()
	.xpect_eq(value!(["rejected", "rejected", "rejected"]));

	// http is refused by the browser itself, which holds the panel's pages too
	panel
		.evaluate(&format!(
			"fetch('{}/sign?text=Clear').then(() => 'sent', () => 'refused')",
			served.origin.replace("127.0.0.1", "localhost")
		))
		.await
		.unwrap()
		.xpect_eq(Value::from("refused"));
	served.signed().xpect_empty();

	// and what is declared arrives, so each of these would have
	forward("/forward", "https://model.example", false).await;
	poll_ext::poll_async(async || {
		match served.signed().as_slice() {
			[text] if text == "Welcome" => ControlFlow::Break(()),
			_ => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap();
}

/// The browser's own policy stops no address over https, a user's server being
/// wherever they chose, and any in the clear. Neither host is there to answer, so
/// what the browser says it stopped tells one from the other.
async fn reaches_any_provider(panel: &Page) {
	for (scheme, stopped) in [("https", false), ("http", true)] {
		panel
			.evaluate(&format!(
				"(async () => {{
					let stopped = false;
					document.addEventListener('securitypolicyviolation', () => {{ stopped = true; }}, {{ once: true }});
					await fetch('{scheme}://provider.invalid/').catch(() => {{}});
					await new Promise((done) => setTimeout(done, 100));
					return stopped;
				}})()"
			))
			.await
			.unwrap()
			.xpect_eq(Value::from(stopped));
	}
}

/// Type the user's handle and submit it.
async fn submit(panel: &Page) {
	panel
		.find("input[name='account']")
		.await
		.type_text(HANDLE)
		.await
		.unwrap();
	panel.click_text("Sign in").await.unwrap();
}

/// Answer the user's own server in the window the browser shows it in.
async fn consent(garden: &Installed, panel: &Page, answer: &str) {
	let session = garden.driven.session();
	let start = Instant::now();
	let window = loop {
		let tree = session
			.command("browsingContext.getTree", value!({}))
			.await
			.unwrap();
		let found = tree["result"]["contexts"]
			.as_list()
			.unwrap()
			.iter()
			.find(|window| {
				window["url"].as_str().unwrap().contains("/oauth/authorize")
			})
			.map(|window| window["context"].as_str().unwrap().to_string());
		if let Some(found) = found {
			break Page::new(BidiPage::new(session.clone(), found));
		}
		if start.elapsed() > Duration::from_secs(30) {
			panic!(
				"no window asked for consent: {tree:?}, and the panel says {}",
				text(panel).await
			);
		}
		time_ext::sleep_millis(100).await;
	};
	window.find_text(answer).await;
	// the window closes as it is answered, which a driver may call a failure
	window.click_text(answer).await.ok();
}

/// What `page` shows.
async fn text(page: &Page) -> String {
	page.evaluate("document.body.innerText")
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
}

/// Wait until `page` shows `needle`.
async fn shows(page: &Page, needle: &str) {
	let start = Instant::now();
	loop {
		let text = text(page).await;
		if text.contains(needle) {
			return;
		}
		if start.elapsed() > Duration::from_secs(60) {
			panic!("the panel never showed {needle:?}: {text}");
		}
		time_ext::sleep_millis(100).await;
	}
}

/// What stands in for the network past this machine in the background: the PLC
/// directory, the user's provider, and the site at `origin` for the hosts what
/// was read is sent to. No other host answers.
fn stand_in(pds: &TestPds, origin: &str) -> String {
	format!(
		"const real = globalThis.fetch;
globalThis.fetch = (input, init) => {{
	const url = input.url ?? String(input);
	for (const [service, local] of [['https://{PROVIDER}', '{pds}'], ['{plc}', '{directory}'],
		['https://model.example', '{origin}'], ['https://elsewhere.example', '{origin}'],
		['http://model.example', '{origin}']]) {{
		if (url.startsWith(service)) return real(local + url.slice(service.length), init);
	}}
	if (/^https:/.test(url)) return Promise.reject(new TypeError('Failed to fetch'));
	return real(input, init);
}};
",
		plc = DidResolver::PLC_DIRECTORY,
		pds = pds.url,
		directory = pds.plc.url,
	)
}
