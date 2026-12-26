//! A browser runtime built from the documents it runs, over the
//! `tests/counter` fixture: its `<Runtime>` writes no features, so a tab
//! boots the floor and what the counter names, and the page answers clicks.
//!
//! ```sh
//! just test-counter-browser
//! ```
beet::test_main!();

use beet::prelude::*;

/// The fixture's directory, the entry's source directory.
const ENTRY_DIR: &str = "tests/counter";
/// The entry, its page, their shell and the runtime `just build-wasm-counter` builds.
const SEEDED: &[&str] = &[
	"main.bsx",
	"counter.bsx",
	"templates/Shell.bsx",
	"runtime/counter/browser/main.wasm",
	"runtime/counter/browser/main.js",
];

#[beet::test(timeout_ms = 120_000)]
#[ignore = "smoketest: needs `just build-wasm-counter` + chromedriver"]
async fn a_derived_runtime_runs_its_documents() {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	let mut host = BrowserHost::serve(store, "main.bsx", "").await;
	host.load("/").await;
	host.wait_for("counted 0").await;
	host.click_text("More").await;
	host.wait_for("counted 1").await;
	host.click_text("More").await;
	host.wait_for("counted 2").await;
	host.click_text("Less").await;
	host.wait_for("counted 1").await;
	host.close().await;
}
