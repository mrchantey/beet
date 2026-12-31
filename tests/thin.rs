//! The acceptance suite for the thin web runtime, over the `tests/thin`
//! fixture: pages whose every value a script can show and every click a script
//! can answer, served as the binary serves them to a real tab, which shows its
//! user's records and writes them with no wasm asked for. The same documents
//! under a full runtime, in a tab of the same browser, write what the thin pages
//! show and show what they write.
//!
//! ```sh
//! just test-thin-browser   # building the fixture's runtimes first
//! ```
beet::test_main!();

use beet::net::prelude::webdriver::NewSessionOptions;
use beet::prelude::*;

/// What a store must hold: the entry, its documents and both runtimes.
const SEEDED: &[&str] = &[
	"main.bsx",
	"garden.bsx",
	"moved.bsx",
	"files/moved.js",
	"prose.bsx",
	"scripts.bsx",
	"live.bsx",
	"shows.bsx",
	"alone.bsx",
	"theme.bsx",
	"templates/Shell.bsx",
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
	"runtime/beet-thin/thin-web/main.js",
];

/// The fixture served to a browser launched with `opts`.
async fn serve(opts: NewSessionOptions) -> BrowserHost {
	let store = ExampleStore::seeded("tests/thin", SEEDED).await;
	BrowserHost::serve_with(store, "main.bsx", "", opts).await
}

/// The fixture in a tab whose user has planted a beet, prefers carrots and
/// looks fancy, all written by a full runtime, then left on the thin page.
async fn returning() -> BrowserHost {
	let mut host = serve(default()).await;
	host.load("/full").await;
	host.painted("/full").await;
	host.click_text("Plant").await;
	host.wait_for("planted 1 of 10 beets").await;
	host.click_text("Prefer carrots").await;
	host.click_text("Look fancy").await;
	host.wait_until("Object.keys(localStorage).length === 2")
		.await;
	host.quiesce().await;
	host.requested();
	host.load("/").await;
	host
}

/// Whether the page asked for any wasm since the last take.
fn fetched_wasm(host: &mut BrowserHost) -> bool {
	host.requested().iter().any(|url| url.contains(".wasm"))
}

/// Everything a returning user's page shows of theirs, in the tab's document.
const SHOWN: &str = "document.documentElement.className === 'fancy' \
	&& document.querySelector('main a').title === 'carrots' \
	&& document.querySelector('main p').textContent === 'planted 1 of 10 beets'";

/// What a user left is on the page they come back to, in a text, an attribute
/// and a class, and no wasm is asked for it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_returning_user_is_shown_their_values() {
	let mut host = returning().await;
	host.wait_until(SHOWN).await;
	host.load("/prose").await;
	host.wait_until("document.documentElement.className === 'fancy'")
		.await;
	host.quiesce().await;
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// A link whose user's address would run a script goes nowhere, on the page a
/// full runtime paints and on the one a script shows it in.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_link_that_runs_a_script_goes_nowhere() {
	const LINK: &str = "[...document.querySelectorAll('main a')] \
		.find((link) => link.textContent === 'their site')";
	let mut host = serve(default()).await;
	for path in ["/full", "/"] {
		host.load(path).await;
		if path == "/full" {
			host.painted(path).await;
			host.click_text("Name a script").await;
		}
		host.wait_until(&format!("!{LINK}.hasAttribute('href')"))
			.await;
		host.evaluate(&format!("({LINK}.click(), document.title === '1')"))
			.await
			.unwrap()
			.xpect_eq(Value::Bool(false));
		host.quiesce().await;
		host.evaluate("document.title === '1'")
			.await
			.unwrap()
			.xpect_eq(Value::Bool(false));
		// the full runtime says what it left out
		if path == "/full" {
			host.claim_faults("would run a script");
			host.requested();
		}
	}
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// No frame of a page arriving slowly shows another value than the user's, on
/// the root or below it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn no_frame_shows_the_default() {
	let host = returning().await;
	// the page written into a frame as a slow network would deliver it, cut
	// after the text and again before its end
	host.evaluate(
		r#"(async () => {
			const html = await (await fetch("/")).text();
			const wait = () => new Promise((done) => setTimeout(done, 200));
			const frame = document.createElement("iframe");
			document.body.append(frame);
			const page = frame.contentDocument;
			const seen = new Set();
			const tick = () => {
				const text = page.querySelector("main p")?.textContent;
				if (text) seen.add(`${page.documentElement.className}: ${text}`);
				frame.contentWindow?.requestAnimationFrame(tick);
			};
			page.open();
			tick();
			const cut = html.indexOf("a titled link");
			for (const part of [html.slice(0, cut), html.slice(cut)]) {
				page.write(part);
				await wait();
			}
			page.close();
			await wait();
			return [...seen].join("\n");
		})()"#,
	)
	.await
	.unwrap()
	.to_string()
	.xpect_eq("fancy: planted 1 of 10 beets");
	host.close().await;
}

/// A write in another tab is shown as it lands.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn follows_another_tab() {
	let host = returning().await;
	host.wait_until(SHOWN).await;
	host.evaluate(
		r#"(() => {
			const frame = document.createElement("iframe");
			frame.src = "/full";
			document.body.append(frame);
			return true;
		})()"#,
	)
	.await
	.unwrap();
	let other = "document.querySelector('iframe').contentDocument";
	host.wait_until(&format!(
		"!!{other}?.querySelector('main p') \
			 && {other}.querySelector('main p').textContent.includes('1 of') \
			 && !{other}.defaultView.{}",
		PreBoot::GLOBAL
	))
	.await;
	host.evaluate(&format!(
		"[...{other}.querySelectorAll('button')] \
		 .find((button) => button.textContent === 'Plant').click()"
	))
	.await
	.unwrap();
	host.wait_until(
		"document.querySelector('main p').textContent === 'planted 2 of 10 beets'",
	)
	.await;
	host.close().await;
}

/// A browser that lost its replica shows the user's values all the same, and
/// has a replica again.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_lost_replica_is_repaired() {
	let mut host = returning().await;
	host.wait_until(SHOWN).await;
	host.evaluate("localStorage.clear()").await.unwrap();
	host.load("/").await;
	host.wait_until(SHOWN).await;
	host.wait_until("Object.keys(localStorage).length === 2")
		.await;
	host.quiesce().await;
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// A page its own script changed under a value is left to a full runtime.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_changed_page_boots_a_full_runtime() {
	let mut host = returning().await;
	host.quiesce().await;
	fetched_wasm(&mut host).xpect_false();
	host.load("/moved").await;
	host.painted("/moved").await;
	fetched_wasm(&mut host).xpect_true();
	host.close().await;
}

/// With scripts disabled the page is what its author wrote.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn without_scripts_the_defaults_show() {
	let mut host =
		serve(NewSessionOptions::default().with_extra_args(vec![
			"--blink-settings=scriptEnabled=false".into(),
		]))
		.await;
	host.load("/").await;
	host.wait_for("planted 0 of 10 beets").await;
	host.close().await;
}

/// The page at `path` in a tab whose user has written nothing.
async fn fresh(path: &str) -> BrowserHost {
	let mut host = serve(default()).await;
	host.load(path).await;
	host.quiesce().await;
	host
}

/// Wait for the page to say `text`.
async fn wait_says(host: &BrowserHost, text: &str) {
	host.wait_until(&format!(
		"document.querySelector('main').textContent.includes({text:?})"
	))
	.await;
}

/// Whether the page says `text` now.
async fn says(host: &BrowserHost, text: &str) -> bool {
	host.evaluate(&format!(
		"document.querySelector('main').textContent.includes({text:?})"
	))
	.await
	.unwrap()
	.as_bool()
	.unwrap()
}

/// Click the button saying `label` in `document`, as many `times` as fit in one
/// turn of the page.
async fn click(host: &BrowserHost, document: &str, label: &str, times: usize) {
	host.evaluate(&format!(
		"(() => {{ const button = [...{document}.querySelectorAll('button')] \
		 .find((button) => button.textContent === {label:?}); \
		 for (let i = 0; i < {times}; i++) button.click(); return true; }})()"
	))
	.await
	.unwrap();
}

/// The page at `path` in frame `name` beside the page, another tab of the same
/// browser, once its script has read the store.
async fn beside(host: &BrowserHost, name: &str, path: &str) -> String {
	host.evaluate(&format!(
		"new Promise((done) => {{ const frame = document.createElement('iframe'); \
		 frame.name = {name:?}; frame.onload = () => done(true); \
		 frame.src = {path:?}; document.body.append(frame); }})"
	))
	.await
	.unwrap();
	format!("document.querySelector('iframe[name={name}]').contentDocument")
}

/// The counter counts, keeps its count across a load, and marks nothing a
/// worker would fetch a runtime for, with no wasm asked for in any of it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn counts_with_no_wasm() {
	let mut host = fresh("/scripts").await;
	click(&host, "document", "Plant", 1).await;
	wait_says(&host, "planted 1 beets").await;
	host.load("/scripts").await;
	wait_says(&host, "planted 1 beets").await;
	// made in one turn, the second waits for the first
	click(&host, "document", "Plant", 2).await;
	wait_says(&host, "planted 3 beets").await;
	host.is_marked(RecordsMark::NAME).await.xpect_false();
	host.quiesce().await;
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// A key an element claims clicks it, wherever it is pressed but where the
/// browser takes it, with no wasm asked for.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_claimed_key_clicks_with_no_wasm() {
	let mut host = fresh("/scripts").await;
	let press = async |target: &str, held: &str| {
		host.evaluate(&format!(
			"{target}.dispatchEvent(new KeyboardEvent('keydown', \
			 {{ key: 'Enter', bubbles: true, cancelable: true, {held} }}))"
		))
		.await
		.unwrap()
		.as_bool()
		.unwrap()
	};
	// answered, so what the browser would do is prevented
	press("document.body", "").await.xpect_false();
	wait_says(&host, "planted 1 beets").await;
	press("document.body", "shiftKey: true").await.xpect_true();
	press("document.querySelector('button')", "")
		.await
		.xpect_true();
	press("document.body", "").await.xpect_false();
	wait_says(&host, "planted 2 beets").await;
	host.quiesce().await;
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// A click made before the page's own script has arrived is answered once it
/// has.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn answers_a_click_made_early() {
	let mut host = fresh("/scripts").await;
	// the head's scripts and the nodes, the module not yet run
	host.evaluate(
		r#"(async () => {
			const html = await (await fetch("/scripts")).text();
			const frame = document.createElement("iframe");
			document.body.append(frame);
			const page = frame.contentDocument;
			page.open();
			page.write(html);
			[...page.querySelectorAll("button")]
				.find((button) => button.textContent === "Plant").click();
			page.close();
			return true;
		})()"#,
	)
	.await
	.unwrap();
	wait_says(&host, "planted 1 beets").await;
	host.quiesce().await;
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// A tab on either runtime follows what a thin one writes.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn another_tab_follows_a_thin_write() {
	let host = fresh("/").await;
	let thin = beside(&host, "thin", "/").await;
	let full = beside(&host, "full", "/full").await;
	host.wait_until(&format!("!{full}.defaultView.{}", PreBoot::GLOBAL))
		.await;
	click(&host, "document", "Plant", 1).await;
	for document in [thin, full] {
		host.wait_until(&format!(
			"{document}.querySelector('main p').textContent \
				 === 'planted 1 of 10 beets'"
		))
		.await;
	}
	host.close().await;
}

/// An account signed in keeps its records apart from a visitor's of the same
/// browser: a thin page shows and writes the ones a full runtime opened last,
/// and follows another being opened.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_thin_page_keeps_accounts_apart() {
	let mut host = fresh("/").await;
	let planted = async |host: &BrowserHost, count: usize| {
		host.wait_until(&format!(
			"document.querySelector('main p').textContent \
				 === 'planted {count} of 10 beets'"
		))
		.await;
	};
	click(&host, "document", "Plant", 1).await;
	planted(&host, 1).await;
	open(&host, Some(LOVER)).await;
	planted(&host, 0).await;
	click(&host, "document", "Plant", 3).await;
	planted(&host, 3).await;
	host.load("/").await;
	planted(&host, 3).await;
	open(&host, None).await;
	planted(&host, 1).await;
	// a full runtime with nobody signed in opens the visitor's
	open(&host, Some(LOVER)).await;
	host.load("/full").await;
	host.painted("/full").await;
	planted(&host, 1).await;
	host.load("/").await;
	planted(&host, 1).await;
	host.close().await;
}

/// The account a case signs in.
const LOVER: &str = "did:plc:xfhml5eyathkdgloyiresv4d";

/// Open `account`'s records and settings, a visitor's for `None`, as a full
/// runtime signing them in or out does.
async fn open(host: &BrowserHost, account: Option<&str>) {
	let edits = ["beet-test-thin", HomeTableStore::DEVICE_DB]
		.map(|database| {
			let item = format!("{}{database}", PaintReplica::PARTITION);
			match account {
				Some(did) => format!("localStorage.setItem({item:?}, {did:?})"),
				None => format!("localStorage.removeItem({item:?})"),
			}
		})
		.join("; ");
	host.evaluate(&format!(
		"(() => {{ {edits}; \
		 new BroadcastChannel({:?}).postMessage({:?}); return true; }})()",
		RecordsChannel::NAME,
		WebChannel::WRITTEN,
	))
	.await
	.unwrap();
}

/// An account signed in is shown its own settings and never a visitor's of the
/// same browser, in any frame, the page's own default where the browser holds
/// none of the account's yet, and signed out the visitor's are shown again.
///
/// REGRESSION: a page showed a visitor's settings to whoever was signed in.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn an_account_is_shown_its_own_settings() {
	let mut host = fresh("/theme").await;
	let choose =
		async |host: &BrowserHost, account: Option<&str>, scheme: &str| {
			write_beside(
				host,
				HomeTableStore::DEVICE_DB,
				&JsonTableStore::file_name(
					account.map(|id| PartitionId::parse(id).unwrap()).as_ref(),
				),
				&format!(
					"() => JSON.stringify({{ 'org.beet.ui.theme': \
				 {{ self: {{ scheme: {scheme:?} }} }} }})"
				),
			)
			.await;
			wait_says(host, &format!("scheme {scheme}")).await;
		};
	choose(&host, None, "Light").await;
	frames(&host, "/theme").await.xpect_eq("scheme Light");
	open(&host, Some(LOVER)).await;
	wait_says(&host, "scheme null").await;
	frames(&host, "/theme").await.xpect_eq("scheme null");
	choose(&host, Some(LOVER), "Dark").await;
	frames(&host, "/theme").await.xpect_eq("scheme Dark");
	open(&host, None).await;
	wait_says(&host, "scheme Light").await;
	frames(&host, "/theme").await.xpect_eq("scheme Light");
	fetched_wasm(&mut host).xpect_false();
	// a full runtime with nobody signed in opens the visitor's
	open(&host, Some(LOVER)).await;
	host.load("/theme-full").await;
	host.painted("/theme-full").await;
	host.load("/theme").await;
	wait_says(&host, "scheme Light").await;
	host.close().await;
}

/// Each text the first paragraph of the page at `path` shows as the page
/// arrives, and once its scripts have read the store, a line each.
async fn frames(host: &BrowserHost, path: &str) -> String {
	host.evaluate(&format!(
		r#"(async () => {{
			const html = await (await fetch({path:?})).text();
			const frame = document.createElement("iframe");
			document.body.append(frame);
			const page = frame.contentDocument;
			const seen = new Set();
			const tick = () => {{
				const text = page.querySelector("main p")?.textContent;
				if (text) seen.add(text);
				frame.contentWindow?.requestAnimationFrame(tick);
			}};
			page.open();
			tick();
			page.write(html);
			page.close();
			await new Promise((done) => setTimeout(done, 500));
			frame.remove();
			return [...seen].join("\n");
		}})()"#
	))
	.await
	.unwrap()
	.to_string()
}

/// Two tabs writing at once lose nothing of each other's.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn two_tabs_writing_at_once_lose_nothing() {
	let host = fresh("/").await;
	let other = beside(&host, "other", "/").await;
	host.wait_until("document.querySelector('main') !== null")
		.await;
	host.evaluate(&format!(
		"(() => {{ const click = (page, label) => \
		 [...page.querySelectorAll('button')] \
		 .find((button) => button.textContent === label).click(); \
		 for (let i = 0; i < 5; i++) {{ click(document, 'Plant'); \
		 click({other}, 'Prefer carrots'); }} return true; }})()"
	))
	.await
	.unwrap();
	let shown = |document: &str| {
		format!(
			"{document}.querySelector('main p').textContent \
			 === 'planted 5 of 10 beets' \
			 && {document}.querySelector('main a').title === 'carrots'"
		)
	};
	host.wait_until(&shown("document")).await;
	host.wait_until(&shown(&other)).await;
	host.close().await;
}

/// A write its script may not make is refused where the script can catch it, in
/// the words a full runtime uses.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_refused_write_is_catchable() {
	let mut host = fresh("/scripts").await;
	host.evaluate("(console.log = (line) => { document.title = line; }, true)")
		.await
		.unwrap();
	click(&host, "document", "Steal", 1).await;
	host.wait_until(
		"document.title.includes('script may not write `org.beet.core#record`')",
	)
	.await;
	wait_says(&host, "last none").await;
	host.quiesce().await;
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// A script that never ends is stopped at its limit, the page live meanwhile and
/// the next click answered. One that throws stores nothing it wrote.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_failed_script_costs_its_own_click() {
	let mut host = fresh("/scripts").await;
	host.evaluate(
		"(() => { window.ticks = 0; setInterval(() => window.ticks++, 20); \
		 return true; })()",
	)
	.await
	.unwrap();
	for label in ["Dig forever", "Drop", "Plant"] {
		click(&host, "document", label, 1).await;
	}
	wait_says(&host, "planted 1 beets").await;
	wait_says(&host, "last none").await;
	// none at all where the script held the page's thread
	host.wait_until("window.ticks > 5").await;
	host.quiesce().await;
	host.claim_faults("script timed out").len().xpect_eq(1);
	host.claim_faults("dropped").len().xpect_eq(1);
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// One click reaches the script of each element it is in, outwards, each seeing
/// what the one before it wrote.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_click_reaches_outwards() {
	let host = fresh("/scripts").await;
	click(&host, "document", "Nest", 1).await;
	wait_says(&host, "last inner, outer").await;
	host.close().await;
}

/// A call only a full runtime answers boots one, which answers the click from
/// its start: what the script wrote before the call is written once and what it
/// spawned is there once.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_call_beyond_it_boots_a_full_runtime() {
	let mut host = fresh("/scripts").await;
	fetched_wasm(&mut host).xpect_false();
	click(&host, "document", "Dig a bed", 1).await;
	// waiting behind the one the runtime boots for
	click(&host, "document", "Plant", 1).await;
	host.painted("/scripts").await;
	fetched_wasm(&mut host).xpect_true();
	wait_says(&host, "planted 2 beets, last 1 bed").await;
	host.quiesce().await;
	says(&host, "planted 2 beets, last 1 bed")
		.await
		.xpect_true();
	host.close().await;
}

/// A handler a sandboxed script writes onto an element is left out of the page,
/// so the script reaches nothing the sandbox walls off.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_script_writes_no_handler() {
	let mut host = fresh("/scripts").await;
	click(&host, "document", "Write a handler", 1).await;
	host.painted("/scripts").await;
	wait_says(&host, "last handled").await;
	host.quiesce().await;
	host.evaluate(
		"(document.querySelector('#handler').click(), \
		 !document.querySelector('#handler').hasAttribute('onclick') \
		 && document.title !== '1')",
	)
	.await
	.unwrap()
	.xpect_eq(Value::Bool(true));
	host.claim_faults("would run a script");
	host.close().await;
}

/// A write to a field something else on the page follows is stored, then boots
/// the runtime which shows it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_write_no_script_shows_boots_a_full_runtime() {
	let mut host = fresh("/shows").await;
	fetched_wasm(&mut host).xpect_false();
	says(&host, "The bed is planted").await.xpect_false();
	click(&host, "document", "Plant", 1).await;
	wait_says(&host, "planted 1 beets").await;
	host.painted("/shows").await;
	wait_says(&host, "The bed is planted").await;
	says(&host, "planted 1 beets").await.xpect_true();
	host.close().await;
}

/// A package shipping no full runtime counts all the same, and refuses a call
/// beyond a script's page by name, storing nothing its script wrote.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_package_with_no_full_runtime_refuses_the_call() {
	let store = ExampleStore::seeded("tests/thin", SEEDED).await;
	let mut host = BrowserHost::serve(store, "alone.bsx", "").await;
	host.load("/scripts").await;
	host.quiesce().await;
	host.evaluate(
		"(console.error = (...said) => { document.title = said.join(' '); }, true)",
	)
	.await
	.unwrap();
	click(&host, "document", "Dig a bed", 1).await;
	host.wait_until(
		"document.title.includes('needs a full runtime, and this package ships \
		 none for the browser')",
	)
	.await;
	click(&host, "document", "Plant", 1).await;
	wait_says(&host, "planted 1 beets, last none").await;
	host.close().await;
}

/// A click made while a full runtime boots is answered once, by the script
/// serving the page or by the world that adopts it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_click_made_while_booting_is_answered_once() {
	let mut host = serve(default()).await;
	host.load("/full").await;
	// one at each look at the page, through its whole boot
	let clicks = Store::<usize>::default();
	host.painted_with("/full", async |page| {
		page.evaluate(
			"([...document.querySelectorAll('button')] \
			 .find((button) => button.textContent === 'Plant').click(), true)",
		)
		.await
		.unwrap();
		clicks.set(clicks.get() + 1);
	})
	.await;
	let clicks = clicks.get();
	wait_says(&host, &format!("planted {clicks} of 10 beets")).await;
	host.quiesce().await;
	says(&host, &format!("planted {clicks} of 10 beets"))
		.await
		.xpect_true();
	host.close().await;
}

/// A full runtime adopts a page a thin one ran and wrote on as it stands, an
/// island the server filled beside it, once someone reaches for what boots it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_page_it_wrote_on_is_adopted_clean() {
	let mut host = fresh("/live").await;
	wait_says(&host, "It is beet season").await;
	click(&host, "document", "Plant", 2).await;
	wait_says(&host, "planted 2 beets").await;
	fetched_wasm(&mut host).xpect_false();
	// the intent without the gesture, so the editor is not what answers next
	host.evaluate(&format!(
		"document.querySelector('[{}]').dispatchEvent(new Event('toggle'))",
		PreBoot::INTENT
	))
	.await
	.unwrap();
	host.painted_clean("/live").await;
	click(&host, "document", "Plant", 1).await;
	wait_says(&host, "planted 3 beets").await;
	host.close().await;
}

/// The user's file as the tab keeps it, null where nothing is kept, the time of
/// each write left out.
async fn stored(host: &BrowserHost) -> Value {
	host.evaluate(&format!(
		"new Promise((done, fail) => {{ \
		 const open = indexedDB.open('beet-test-thin'); \
		 open.onerror = () => fail(open.error); \
		 open.onsuccess = () => {{ \
		 const get = open.result.transaction({blobs:?}).objectStore({blobs:?}) \
		 .get('.records/{file}'); \
		 get.onerror = () => fail(get.error); \
		 get.onsuccess = () => {{ open.result.close(); \
		 done(get.result ? new TextDecoder().decode(get.result) \
		 .replace(/\"written\": \"[^\"]*\"/g, '') : null); }}; }}; }})",
		blobs = IndexedDbProtocol::OBJECT_STORE,
		file = JsonTableStore::file_name(None),
	))
	.await
	.unwrap()
}

/// Change the text of the file `file` of `database` to what the script function
/// `func` makes of it, `undefined` where nothing is kept, then tell every
/// runtime of the origin, as another tab would.
async fn write_beside(
	host: &BrowserHost,
	database: &str,
	file: &str,
	func: &str,
) {
	host.evaluate(&format!(
		"new Promise((done, fail) => {{ \
		 const open = indexedDB.open({database:?}, {version}); \
		 open.onupgradeneeded = () => open.result.createObjectStore({blobs:?}); \
		 open.onerror = () => fail(open.error); \
		 open.onsuccess = () => {{ \
		 const change = open.result.transaction({blobs:?}, 'readwrite'); \
		 const store = change.objectStore({blobs:?}); \
		 const get = store.get({file:?}); \
		 get.onsuccess = () => store.put(new TextEncoder().encode(({func})( \
		 get.result && new TextDecoder().decode(get.result))), {file:?}); \
		 change.onabort = () => fail(change.error); \
		 change.oncomplete = () => {{ open.result.close(); \
		 new BroadcastChannel({channel:?}).postMessage({written:?}); \
		 done(true); }}; }}; }})",
		version = IndexedDbProtocol::VERSION,
		blobs = IndexedDbProtocol::OBJECT_STORE,
		channel = RecordsChannel::NAME,
		written = WebChannel::WRITTEN,
	))
	.await
	.unwrap();
}

/// REGRESSION: a patch a script cannot hold, or that is no `set`, showed the
/// default in place of the user's own value, and said nothing.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_patch_that_did_not_read_changes_nothing_shown() {
	let mut host = fresh("/scripts").await;
	click(&host, "document", "Plant", 2).await;
	wait_says(&host, "planted 2 beets").await;
	host.evaluate(
		"(() => { window.said = ''; const { error } = console; \
		 console.error = (...args) => { window.said += args.join(' '); \
		 error(...args); }; return true; })()",
	)
	.await
	.unwrap();
	write_beside(
		&host,
		"beet-test-thin",
		&format!(".records/{}", JsonTableStore::file_name(None)),
		"(text) => text.replace(/: 2$/m, ': 9007199254740993')",
	)
	.await;
	host.wait_until("window.said.includes('did not read')")
		.await;
	says(&host, "planted 2 beets").await.xpect_true();
	host.quiesce().await;
	host.claim_faults("did not read").len().xpect_eq(1);
	host.close().await;
}

/// REGRESSION: a click whose write was stored stayed on the queue where the
/// page then failed to read, so a full runtime answered it a second time.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_stored_click_is_answered_whatever_reads_after() {
	let mut host = fresh("/theme").await;
	write_beside(
		&host,
		HomeTableStore::DEVICE_DB,
		&JsonTableStore::file_name(None),
		"() => 'no json'",
	)
	.await;
	click(&host, "document", "Light", 1).await;
	host.wait_until(&format!(
		"globalThis.{}.queue.length === 0",
		PreBoot::GLOBAL
	))
	.await;
	stored(&host)
		.await
		.to_string()
		.xpect_contains("org.beet.ui#theme");
	host.quiesce().await;
	host.claim_faults("JSON").is_empty().xpect_false();
	fetched_wasm(&mut host).xpect_false();
	host.close().await;
}

/// One script setting and unsetting its user's theme leaves the same file
/// whichever runtime answers it, a thin one with no wasm asked for.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-thin` + chromedriver"]
async fn a_theme_is_set_alike_by_either_runtime() {
	let mut left = Vec::new();
	for path in ["/theme", "/theme-full"] {
		let mut host = serve(default()).await;
		host.load(path).await;
		let is_full = path == "/theme-full";
		if is_full {
			host.painted(path).await;
		}
		host.quiesce().await;
		// the author's own is no choice of the user's
		says(&host, "Dark").await.xpect_false();
		click(&host, "document", "Light", 1).await;
		wait_says(&host, "scheme Light").await;
		host.quiesce().await;
		let set = stored(&host).await;
		set.to_string().xpect_contains("org.beet.ui#theme");
		click(&host, "document", "Auto", 1).await;
		wait_says(&host, "scheme null").await;
		host.quiesce().await;
		left.push((set, stored(&host).await));
		fetched_wasm(&mut host).xpect_eq(is_full);
		host.close().await;
	}
	left[0].clone().xpect_eq(left[1].clone());
}
