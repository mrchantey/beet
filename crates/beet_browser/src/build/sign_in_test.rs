//! An extension's user signing in to their own account, driven in each browser:
//! signed in by its window, still so once the browser restarts, and what a shared
//! site holds kept out of their account throughout.
use super::guestbook_test::*;
use crate::prelude::*;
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
		fs_ext::write(&background, format!("{}{script}", stand_in(&pds)))
			.unwrap();
		drive(driver, &out, &pds).await;
	}
}

async fn drive(driver: Driver, out: &AbsPath, pds: &TestPds) {
	let (origin, _) = serve();
	let garden = Installed::new(driver, out).await;
	garden.open(format!("{origin}/")).await;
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
	let account = account_page(&garden).await;
	submit(&account).await;
	consent(&garden, "Deny").await;
	shows(&account, "access_denied").await;

	// longer in the window than an idle background is let live
	submit(&account).await;
	time_ext::sleep(Duration::from_secs(8)).await;
	consent(&garden, "Approve").await;
	shows(&account, "Signed in as").await;
	shows(&account, HANDLE).await;

	// it asked for nothing of theirs, and what was read is where it was
	pds.seen()
		.scopes
		.iter()
		.all(|scope| scope == AtprotoOAuth::ATPROTO)
		.xpect_true();
	until(&garden.panel().await, "Welcome").await;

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
	shows(&account_page(&garden).await, HANDLE).await;
	let garden = garden.restart(driver, out).await;
	let account = account_page(&garden).await;
	shows(&account, HANDLE).await;
	TableStore::new(PdsTableStore::new(
		pds.repo(&pds.did).await.public().unwrap(),
	))
	.tables()
	.await
	.unwrap()
	.xpect_empty();

	account.click_text("Sign out").await.unwrap();
	shows(&account, "Sign in").await;
	pds.seen().revocations.xpect_eq(1);
	garden.driven.kill().await.unwrap();
}

/// The panel at who the user is.
async fn account_page(garden: &Installed) -> Page {
	let page = garden.panel().await;
	page.evaluate(
		"(() => {
			const link = document.createElement('a');
			link.href = '/account';
			document.body.append(link);
			link.click();
		})()",
	)
	.await
	.unwrap();
	page.find("form[action^='/account'], [role='alert']").await;
	page
}

/// Type the user's handle and submit it.
async fn submit(account: &Page) {
	account
		.find("input[name='account']")
		.await
		.type_text(HANDLE)
		.await
		.unwrap();
	account.click_text("Sign in").await.unwrap();
}

/// Answer the user's own server in the window the browser shows it in.
async fn consent(garden: &Installed, answer: &str) {
	let session = garden.driven.session();
	let window = poll_ext::poll_async(async || {
		let tree = session
			.command("browsingContext.getTree", value!({}))
			.await?;
		for window in tree["contexts"].as_list()? {
			let page = Page::new(BidiPage::new(
				session.clone(),
				window["context"].as_str()?,
			));
			if window["url"].as_str()?.contains("/oauth/authorize") {
				return ControlFlow::Break(page).xok();
			}
		}
		ControlFlow::Continue(()).xok()
	})
	.await
	.unwrap();
	window.find_text(answer).await;
	// the window closes as it is answered, which a driver may call a failure
	window.click_text(answer).await.ok();
}

/// Wait until `page` shows `needle`.
async fn shows(page: &Page, needle: &str) {
	let start = Instant::now();
	loop {
		let text = page
			.evaluate("document.body.innerText")
			.await
			.unwrap()
			.as_str()
			.unwrap()
			.to_string();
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
/// directory and the user's provider. No other host answers.
fn stand_in(pds: &TestPds) -> String {
	format!(
		"const real = globalThis.fetch;
globalThis.fetch = (input, init) => {{
	const url = input.url ?? String(input);
	for (const [service, local] of [['https://{PROVIDER}', '{pds}'], ['{plc}', '{directory}']]) {{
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
