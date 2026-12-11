//! The acceptance suite for records, over the `tests/records` fixture: one
//! counter document placed twice on a page, each instance holding an inline
//! record of its own, named by its place and kept on the user's device in the
//! `UserTableStore` the package designates. Every case runs on both surfaces: booted
//! into an in-process terminal, where the device's store is the package
//! store a reboot reads again, and served as the binary serves it to a real
//! tab, whose runtime keeps the records in the browser's storage.
//!
//! ```sh
//! just test-records           # the terminal half
//! just test-records-browser   # the browser half too, building the fixture's runtime first
//! ```
beet::test_main!();

use beet::prelude::*;

/// The fixture's directory, the entry's source directory.
const ENTRY_DIR: &str = "tests/records";
/// The entry document within it.
const ENTRY: &str = "main.bsx";
/// What a store must hold: the entry and its documents; the browser's also
/// the runtime its page boots.
const SEEDED: &[&str] =
	&[ENTRY, "counters.bsx", "Counter.bsx", "templates/Shell.bsx"];
/// The runtime a browser's page boots, as `just build-wasm-records` builds it
/// into the fixture.
const RUNTIME: &[&str] = &[
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
];

/// The fixture booted into a terminal tall enough that no case scrolls.
async fn terminal() -> TuiHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	TuiHost::boot(BlobStore::new(store), ENTRY, UVec2::new(100, 40)).await
}

/// The fixture served and its page opened, the runtime booting at once.
async fn browser() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	let store = ExampleStore::seeded(ENTRY_DIR, &paths).await;
	let mut host = BrowserHost::serve(store, ENTRY, "").await;
	host.load("/").await;
	host
}

/// One document placed twice holds two counts, each surviving a reload,
/// the next session of the same user.
async fn two_counters_hold_two_counts(mut host: impl SurfaceHost) {
	host.wait_for("beets counted 0").await;
	host.wait_for("carrots counted 0").await;
	host.click_text("More beets").await;
	host.wait_for("beets counted 1").await;
	host.click_text("More beets").await;
	host.click_text("More carrots").await;
	host.wait_for("beets counted 2").await;
	host.wait_for("carrots counted 1").await;
	host.reload().await;
	host.wait_for("beets counted 2").await;
	host.wait_for("carrots counted 1").await;
	host.close().await;
}

on_every_surface!(two_counters_hold_two_counts);

/// What only a terminal shows: the world holding the records.
mod terminal_only {
	use super::*;

	/// Each count is named by its place in the page the route activated,
	/// and nothing is stored until its user writes.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn each_count_is_named_by_its_place() {
		let mut host = terminal().await;
		host.wait_for("carrots counted 0").await;
		let mut ids = host
			.app
			.world_mut()
			.query_once::<(&Record, &LayeredRecord)>()
			.iter()
			.map(|(record, _)| record.id.as_ref().unwrap().to_string())
			.collect::<Vec<_>>();
		ids.sort();
		ids.xpect_eq(vec![
			"counters.bsx#0/Instance.0>0/org.beet.core#value".to_string(),
			"counters.bsx#0/Instance.1>0/org.beet.core#value".to_string(),
		]);
		host.store
			.exists(&fwd_path!(".records/@root.json"))
			.await
			.unwrap()
			.xpect_false();
		host.close().await;
	}
}
