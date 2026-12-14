//! The acceptance suite for records, over the `tests/records` fixture: one
//! counter document placed twice on a page, each instance holding an inline
//! record of its own, named by its place, and a user's todos, a seeded
//! collection of named records, each kept on the user's device in the
//! `UserTableStore` the package designates, beside the patches a user lays
//! over the entry's theme, by hand or through its inspector, the whole
//! space reset or synced with the `SyncTableStore` that stands for the
//! user's other devices. Every case runs on both surfaces: booted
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
const SEEDED: &[&str] = &[
	ENTRY,
	"counters.bsx",
	"Counter.bsx",
	"todos.bsx",
	"theme.bsx",
	"seeds/todos.json",
	"templates/Shell.bsx",
];
/// The user's records, every table in one file of the device's store.
const STORED: &str = ".records/@root.json";
/// The tables the user's space syncs with, in the package store.
const SYNCED: &str = ".sync/@root.json";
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

/// The todos page, its seed's one todo shown.
async fn todos(host: &mut impl SurfaceHost) {
	host.goto("/todos").await;
	host.wait_for("plant done false").await;
}

/// The user's todos are created, ticked and listed across a reload, the
/// seed's todo copied once by the first write.
async fn todos_are_created_ticked_and_listed(mut host: impl SurfaceHost) {
	todos(&mut host).await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.click_text("Tick plant").await;
	host.wait_for("plant done true").await;
	host.reload().await;
	host.wait_for("plant done true").await;
	host.wait_for("water done false").await;
	host.count_text("plant done").await.xpect_eq(1);
	host.close().await;
}

/// A collection its user emptied stays empty across a reload and a later
/// write: the seed is never read again once copied.
async fn an_emptied_collection_stays_empty(mut host: impl SurfaceHost) {
	todos(&mut host).await;
	host.click_text("Remove plant").await;
	host.wait_for_absence("plant done").await;
	host.reload().await;
	host.wait_for("Add water").await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.shows("plant done").await.xpect_false();
	host.close().await;
}

/// Resetting my space shows the package's records again, the seed's todo
/// read anew, across a reload.
async fn a_reset_space_shows_the_seed_again(mut host: impl SurfaceHost) {
	todos(&mut host).await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.click_text("Tick plant").await;
	host.wait_for("plant done true").await;
	host.click_text("Reset my space").await;
	host.wait_for("plant done false").await;
	host.wait_for_absence("water done").await;
	host.reload().await;
	host.wait_for("plant done false").await;
	host.shows("water done").await.xpect_false();
	host.close().await;
}

/// What one device writes reaches another by a sync, and stays there
/// across a reload.
async fn todos_sync_between_devices(mut host: impl DeviceHost) {
	todos(&mut host).await;
	host.click_text("Add water").await;
	host.wait_for("water done false").await;
	host.click_text("Tick plant").await;
	host.wait_for("plant done true").await;
	host.click_text("Sync my space").await;
	// water is the last record pushed, so the push is whole
	synced(&mut host, "water").await;
	host.forget_device().await;
	host.wait_for("plant done false").await;
	host.shows("water done").await.xpect_false();
	host.click_text("Sync my space").await;
	host.wait_for("water done false").await;
	host.wait_for("plant done true").await;
	host.reload().await;
	host.wait_for("plant done true").await;
	host.wait_for("water done false").await;
	host.close().await;
}

/// Wait for the tables the fixture's space syncs with to hold `text`.
async fn synced(host: &mut impl DeviceHost, text: &str) {
	let path = fwd_path!(SYNCED);
	poll_ext::poll_async_with(
		async || {
			host.step().await;
			let held = match host.package_store().get(&path).await {
				Ok(bytes) => String::from_utf8_lossy(&bytes).contains(text),
				Err(_) => false,
			};
			match held {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			}
			.xok()
		},
		Duration::from_secs(30),
		poll_ext::DEFAULT_INTERVAL,
	)
	.await
	.unwrap();
	host.claim_absent_upstream();
}

/// A user's patch to the entry's theme, kept on their device, repaints
/// the page on the next session and the session after it.
async fn a_users_theme_patch_repaints_the_page(mut host: impl DeviceHost) {
	host.wait_for("beets counted 0").await;
	let authored = host.color_of("beets counted 0").await;
	host.put_patch(
		PatchRecord::parse(
			// the entry's `<Router>`, its theme the pages' nearest
			"main.bsx#0/CallOnReady.0/Router.0/org.beet.ui#theme",
			// a blue seed, whose neutrals the text wears are plainly unlike
			// the author's crimson
			PatchOp::Set(value!({
				"color": { "Srgba": { "red": 0.0, "green": 0.0, "blue": 1.0, "alpha": 1.0 } }
			})),
		)
		.unwrap(),
	)
	.await;
	host.reload().await;
	host.wait_for("beets counted 0").await;
	let patched = host.wait_for_recolor("beets counted 0", authored).await;
	host.reload().await;
	host.wait_for("beets counted 0").await;
	host.wait_for_recolor("beets counted 0", authored)
		.await
		.xpect_eq(patched);
	host.close().await;
}

/// The entry's seed color as the theme page's inspector shows it.
const AUTHORED: &str = "#9c1f4a";

/// A key changed in the inspector recolors the page live and survives a
/// reload, its reset shows the author's key again, and so does the reset
/// of the whole.
async fn the_inspector_recolors_the_page(mut host: impl SurfaceHost) {
	host.goto("/theme").await;
	host.wait_for("Applies to").await;
	let authored = host.color_of("themed text").await;
	host.set_color(AUTHORED, "#0000ff").await;
	let patched = host.wait_for_recolor("themed text", authored).await;
	host.reload().await;
	host.wait_for("Applies to").await;
	host.wait_for_recolor("themed text", authored)
		.await
		.xpect_eq(patched);
	host.click_text("Reset color").await;
	host.wait_for_recolor("themed text", patched)
		.await
		.xpect_eq(authored);
	host.set_color(AUTHORED, "#0000ff").await;
	host.wait_for_recolor("themed text", authored).await;
	host.click_text("Reset all").await;
	host.wait_for_recolor("themed text", patched)
		.await
		.xpect_eq(authored);
	host.close().await;
}

on_every_surface!(
	two_counters_hold_two_counts,
	todos_are_created_ticked_and_listed,
	an_emptied_collection_stays_empty,
	a_users_theme_patch_repaints_the_page,
	a_reset_space_shows_the_seed_again,
	todos_sync_between_devices,
	the_inspector_recolors_the_page,
);

/// A surface whose device store a case writes as another session on the
/// same device would, the next reload reading what it wrote.
trait DeviceHost: SurfaceHost {
	/// Lay `patch` in my space on this device, written as the runtime's
	/// [`Records`] writes it into the fixture's `.records` tables.
	async fn put_patch(&mut self, patch: PatchRecord) {
		let tables = BlobStore::temp();
		Records::user(JsonTableStore::over(tables.clone()).unwrap())
			.put_patch(patch)
			.await
			.unwrap();
		for (path, body) in tables.get_all().await.unwrap() {
			self.put_device(&format!(".records/{path}"), body.to_vec())
				.await;
		}
	}
	/// Write `body` at `path` in the device's store.
	async fn put_device(&mut self, path: &str, body: Vec<u8>);
	/// Become another of the user's devices, holding nothing of theirs,
	/// the current page loaded afresh.
	async fn forget_device(&mut self);
	/// The store the fixture is served from.
	fn package_store(&self) -> &BlobStore;
	/// Let the runtime's work run, between two looks at a store.
	async fn step(&mut self);
	/// Claim what a first sync's reads of tables not yet written were
	/// refused: a tab sees each as a 404, a terminal sees nothing.
	fn claim_absent_upstream(&mut self) {}
}

impl DeviceHost for TuiHost {
	/// A terminal's device store is the package store it boots from.
	async fn put_device(&mut self, path: &str, body: Vec<u8>) {
		self.store
			.insert(&FwdPath::new(path).unwrap(), body)
			.await
			.unwrap();
	}
	async fn forget_device(&mut self) {
		self.settle_tasks().await;
		self.store
			.remove_folder(&fwd_path!(".records"))
			.await
			.unwrap();
		self.reload().await;
	}
	fn package_store(&self) -> &BlobStore { &self.store }
	async fn step(&mut self) {
		self.settle_tasks().await;
		self.settle(1);
	}
}

impl DeviceHost for BrowserHost {
	/// A tab's device store is its `<LocalStorageStore store_name="records">`.
	async fn put_device(&mut self, path: &str, body: Vec<u8>) {
		self.evaluate(&format!(
			"localStorage.setItem({key:?}, btoa(String.fromCharCode(...{bytes:?})))",
			key = format!("store:records:{path}"),
			bytes = body,
		))
		.await
		.unwrap();
	}
	/// A tab forgets the device's store once the page that wrote it is
	/// gone, so nothing it had in flight lands after.
	async fn forget_device(&mut self) {
		self.reload().await;
		self.evaluate(
			"Object.keys(localStorage)\
			 .filter(key => key.startsWith('store:records:'))\
			 .forEach(key => localStorage.removeItem(key))",
		)
		.await
		.unwrap();
		self.reload().await;
	}
	fn package_store(&self) -> &BlobStore { &self.store }
	/// A tab runs on its own.
	async fn step(&mut self) {}
	fn claim_absent_upstream(&mut self) {
		self.failed_responses()
			.into_iter()
			.filter(|response| {
				!(response.starts_with("404 ") && response.contains("/sync/"))
			})
			.collect::<Vec<_>>()
			.xpect_empty();
	}
}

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
			.exists(&fwd_path!(STORED))
			.await
			.unwrap()
			.xpect_false();
		host.close().await;
	}

	/// A stored todo its fields refuse is shown as its default and marked,
	/// its bytes untouched across a reload, and gone by its reset.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn an_invalid_todo_is_marked_until_reset() {
		let planted = r#"{"org.beet.beetmania.todo":{"3lf2a7kq3xc2a":{"$type":"org.beet.beetmania.todo","title":"plant","done":"yes"}}}"#;
		let store =
			BlobStore::new(ExampleStore::seeded(ENTRY_DIR, SEEDED).await);
		store.insert(&fwd_path!(STORED), planted).await.unwrap();
		let stored = async |host: &TuiHost| {
			host.store
				.get(&fwd_path!(STORED))
				.await
				.unwrap()
				.xmap(|bytes| String::from_utf8_lossy(&bytes).to_string())
		};
		let mut host = TuiHost::boot(store, ENTRY, UVec2::new(100, 40)).await;
		host.goto("/todos").await;
		host.wait_for("[invalid]").await;
		host.shows("plant done").await.xpect_false();
		host.reload().await;
		host.wait_for("[invalid]").await;
		stored(&host).await.xpect_eq(planted);
		host.click_text("Reset").await;
		host.wait_for_absence("[invalid]").await;
		host.shows("done").await.xpect_false();
		stored(&host).await.xnot().xpect_contains("3lf2a7kq3xc2a");
		host.close().await;
	}

	/// The seed is shown with nothing stored, and the first write stores
	/// the seed's todo beside the new one, with the mark that it was copied.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn the_first_write_copies_the_seed_once() {
		let mut host = terminal().await;
		todos(&mut host).await;
		host.store
			.exists(&fwd_path!(STORED))
			.await
			.unwrap()
			.xpect_false();
		host.click_text("Add water").await;
		host.wait_for("water done false").await;
		let stored = host
			.store
			.get(&fwd_path!(STORED))
			.await
			.unwrap()
			.xmap(|bytes| Value::parse_json(&String::from_utf8_lossy(&bytes)))
			.unwrap();
		stored["org.beet.beetmania.todo"]
			.as_map()
			.unwrap()
			.len()
			.xpect_eq(2);
		stored["org.beet.core.seeded"]
			.as_map()
			.unwrap()
			.contains_key("org.beet.beetmania.todo")
			.xpect_true();
		host.close().await;
	}
}
