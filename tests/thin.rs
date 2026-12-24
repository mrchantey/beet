//! The acceptance suite for the thin web runtime, over the `tests/thin`
//! fixture: pages whose every value a script can show, served as the binary
//! serves them to a real tab, which shows its user's records with no wasm
//! asked for. The same documents under a full runtime, in a tab of the same
//! browser, write what the thin pages show.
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
	"prose.bsx",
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
	wait_until(&host, "Object.keys(localStorage).length === 2").await;
	host.quiesce().await;
	host.requested();
	host.load("/").await;
	host
}

/// Wait for the script expression `expr` to hold in the tab.
async fn wait_until(host: &BrowserHost, expr: &str) {
	BrowserHost::poll_work(async || {
		match host.evaluate(expr).await?.as_bool()? {
			true => ControlFlow::Break(()),
			false => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap_or_else(|err| panic!("`{expr}` never held: {err}"));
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
	wait_until(&host, SHOWN).await;
	host.load("/prose").await;
	wait_until(&host, "document.documentElement.className === 'fancy'").await;
	host.quiesce().await;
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
	wait_until(&host, SHOWN).await;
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
	wait_until(
		&host,
		&format!(
			"!!{other}?.querySelector('main p') \
			 && {other}.querySelector('main p').textContent.includes('1 of') \
			 && !{other}.defaultView.{}",
			PreBoot::GLOBAL
		),
	)
	.await;
	host.evaluate(&format!(
		"[...{other}.querySelectorAll('button')] \
		 .find((button) => button.textContent === 'Plant').click()"
	))
	.await
	.unwrap();
	wait_until(
		&host,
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
	wait_until(&host, SHOWN).await;
	host.evaluate("localStorage.clear()").await.unwrap();
	host.load("/").await;
	wait_until(&host, SHOWN).await;
	wait_until(&host, "Object.keys(localStorage).length === 2").await;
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
	let mut host = serve(NewSessionOptions::default().with_extra_args(vec![
		"--blink-settings=scriptEnabled=false".into(),
	]))
	.await;
	host.load("/").await;
	host.wait_for("planted 0 of 10 beets").await;
	host.close().await;
}
