//! The acceptance suite for the on-disk `examples/ui/scene_editor.bsx` entry:
//! the page, and the editor on a route of its own whose url names what it
//! opens. Every case each surface can express is written once and run in an
//! in-process terminal, on pixels and in a real tab; beside them sit the cases only one
//! can, the world's own entities in a terminal, and in a browser the boot on
//! intent, its invisible adoption, the tab's in-world links, and the page
//! loads its service worker answers from the browser's own store: a returning
//! editor's, a page only the tab holds, a new build's and an offline one.
//!
//! This is the scene editor's embodiment gate. Every widget is pinned in its
//! own harness; what only this suite can show is that an *authored* entry
//! assembles them: the editor opened from the page's edit button, the point
//! and edit gesture and its url, every control editing the page's scene with
//! the live page following in place, the edit written as patches over the
//! scene at its path and kept until discarded, and a document the editor
//! creates serving as a route.
//!
//! The store is an in-memory copy of the example ([`ExampleStore`]): a
//! terminal writes its edits into the copy's compiled form, a browser into
//! its own store in front of it.
//!
//! ```sh
//! cargo test --test scene_editor --features "router style json fs http_server tui pixel tui_server scene testing webdriver compile"
//! just test-scene-editor-browser   # the browser half too, building beet-ui.wasm and beet-sw.wasm first
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::keyboard::Key;

/// The example's directory, the entry's source directory.
const ENTRY_DIR: &str = "examples/ui";
/// The entry document within it.
const ENTRY: &str = "scene_editor.bsx";
/// The page's document, as the entry names it.
const SCENE: &str = "scene_editor/scene.bsx";
/// What a store must hold: the entry, the page, the routes folder's page
/// and the document shell.
const SEEDED: &[&str] = &[
	ENTRY,
	SCENE,
	"scene_editor/pages/about.md",
	"templates/EditorShell.bsx",
];
/// The runtimes a browser's page boots, the tab's and its service worker's,
/// as `just build-wasm-ui build-wasm-sw` builds them into the example.
const RUNTIME: &[&str] = &[
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
	"runtime/beet-sw/browser/main.wasm",
	"runtime/beet-sw/browser/main.js",
];
/// The key the browser's store keeps its edited state under, as the page
/// names its package store.
const REPLICA_MARK: &str = "beet:replica:http:package";

/// The page booted into a terminal wide enough for the editor's four
/// columns and tall enough that no case scrolls.
async fn terminal() -> TuiHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	let mut host =
		TuiHost::boot(BlobStore::new(store), ENTRY, UVec2::new(220, 60)).await;
	host.wait_for("carrots").await;
	host
}

/// As the terminal, on pixels.
async fn pixels() -> PixelHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	let mut host =
		PixelHost::boot(BlobStore::new(store), ENTRY, UVec2::new(1600, 1000))
			.await;
	host.wait_for("carrots").await;
	host
}

/// The page served and opened in a tab wide enough for the editor's columns
/// and the shell's sidebar: inert, its wasm loading only once someone
/// reaches for an edit button.
async fn browser() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	let store = ExampleStore::seeded(ENTRY_DIR, &paths).await;
	let mut host = BrowserHost::serve(store, ENTRY, "").await;
	host.set_viewport(1600, 1000).await.unwrap();
	host.goto("/").await;
	host.wait_for("Garden").await;
	host
}

/// The editor's url opening `document` with `entity` selected, as its route
/// spells it.
fn editor_url(entity: Option<&str>) -> String {
	let url = Url::from("/edit").with_param("document", SCENE);
	match entity {
		Some(entity) => url.with_param("entity", entity),
		None => url,
	}
	.path_and_query()
}

/// Open the editor through the page's edit button and wait for its tree.
async fn open_editor(host: &mut impl SurfaceHost) {
	host.click_text("Edit this page").await;
	host.wait_for("#0 main").await;
}

/// Select the entity whose tree row reads `label`, waiting for the
/// inspector's title to name it too and its form beneath.
async fn select(host: &mut impl SurfaceHost, label: &str) {
	host.click_text(label).await;
	host.wait_for_count(label, 2).await;
	host.wait_for("Add component").await;
}

// ── Every surface ───────────────────────────────────────────────────────────

/// The page boots as its own: the editor is no part of it and nowhere on the
/// screen, and its edit button opens the editor on the page's scene, its
/// tree, its picker and the preview beside the inspector, at the editor's
/// url for the scene.
async fn the_edit_button_opens_the_editor<H: SurfaceHost>(mut host: H) {
	host.wait_for("Garden").await;
	host.wait_for("carrots").await;
	// the footer's line for this surface, and not the other's
	let (ours, theirs) = match H::KIND {
		SurfaceKind::Terminal => ("Ctrl+C quits", "edits stay on this device"),
		SurfaceKind::Pixels | SurfaceKind::Browser => {
			("edits stay on this device", "Ctrl+C quits")
		}
	};
	host.shows(ours).await.xpect_true();
	host.shows(theirs).await.xpect_false();
	host.shows("#0 main").await.xpect_false();
	open_editor(&mut host).await;
	host.wait_for("├ #0/h1.0 h1").await;
	host.wait_for("└ #0/ul.0/li.2/#text.0 \"kale\"").await;
	host.wait_for(SCENE).await;
	host.wait_for("scene_editor.bsx").await;
	host.wait_for("Select an entity in the tree").await;
	host.location().await.xpect_eq(editor_url(None));
	host.close().await;
}

/// The editor opens what its url names, the scene and the entity selected in
/// it, so a reload reopens the same target and Back leaves it; a url naming
/// no document shows the picker alone. Reached with no edit button, it is live:
/// a row selects.
async fn the_editor_opens_by_its_url(mut host: impl SurfaceHost) {
	let url = editor_url(Some("0/h1.0"));
	host.goto(&url).await;
	// the selected entity's row and the inspector's title
	host.wait_for_count("#0/h1.0 h1", 2).await;
	host.reload().await;
	host.wait_for_count("#0/h1.0 h1", 2).await;
	host.location().await.xpect_eq(url);
	select(&mut host, "#0/ul.0/li.2/#text.0 \"kale\"").await;
	host.back().await;
	host.location().await.xpect_eq("/");
	host.wait_for_absence("#0 main").await;
	host.wait_for("carrots").await;

	host.goto("/edit").await;
	host.wait_for(SCENE).await;
	host.shows("#0 main").await.xpect_false();
	host.close().await;
}

/// The layout every page is shown in, the editor's own among them, opens as any
/// document does: previewed by an instance of its own, never the live one, which
/// holds the editor and would show it inside itself.
async fn the_editors_own_layout_opens(mut host: impl SurfaceHost) {
	open_editor(&mut host).await;
	host.click_text("templates/EditorShell.bsx").await;
	host.wait_for("#0 PageShell").await;
	host.wait_for("#0/RouteSidebar.0 RouteSidebar").await;
	// its instance has no request to lay a sidebar out for
	host.allow_faults("no request is being rendered");
	// and leaves the page as it was
	host.back().await;
	host.wait_for("#0 main").await;
	host.wait_for("carrots").await;
	host.close().await;
}

/// Point and edit: arm the gesture, point at the page, and the editor opens
/// on the scene that built what was pointed at with it selected, at its url:
/// a terminal's or a window's click lands on the item's text, a tab's on its
/// element. Back
/// returns to the page.
async fn point_and_edit_opens_what_it_points_at<H: SurfaceHost>(mut host: H) {
	host.click_text("Point and edit").await;
	host.click_text("beets").await;
	let (pointed, label) = match H::KIND {
		SurfaceKind::Terminal | SurfaceKind::Pixels => {
			("0/ul.0/li.1/#text.0", "#0/ul.0/li.1/#text.0 \"beets\"")
		}
		SurfaceKind::Browser => ("0/ul.0/li.1", "#0/ul.0/li.1 li"),
	};
	host.wait_for_count(label, 2).await;
	host.location().await.xpect_eq(editor_url(Some(pointed)));
	host.back().await;
	host.location().await.xpect_eq("/");
	host.wait_for_absence("#0 main").await;
	host.wait_for("carrots").await;
	host.close().await;
}

/// The editor's loop: retype the heading's text with the preview following
/// mid-keystroke and the control keeping its focus, add a `Name` through the
/// component picker, reparent the paragraph under the heading through its
/// `ChildOf` picker (a reference lands on blur), then load it all again as
/// the next session and find every edit came back.
async fn the_edit_loop_survives_a_reload(mut host: impl SurfaceHost) {
	open_editor(&mut host).await;

	select(&mut host, "#0/h1.0/#text.0 \"Garden\"").await;
	host.click_control("Garden").await;
	let control = host.focused().await;
	host.type_text(" Party").await;
	host.wait_for("#0/h1.0/#text.0 \"Garden Party\"").await;
	host.focused().await.xpect_eq(control);

	// a component added through the picker lands on the heading, a card
	// more, each removable
	select(&mut host, "#0/h1.0 h1").await;
	let removable = host.count_text("Remove").await;
	host.choose_of("Component", "Name").await;
	host.click_text("Add component").await;
	host.wait_for_count("Remove", removable + 1).await;

	// a reparent through the `ChildOf` picker writes on blur, so the
	// paragraph's row moves under the heading's
	select(&mut host, "#0/p.0 p").await;
	host.choose_of("ChildOf", "#0/h1").await;
	host.press(Key::Tab).await;
	host.wait_for("│ └ #0/p.0 p").await;

	// the next session reads every edit back, the editor reopened by its url
	host.reload().await;
	host.wait_for("#0/h1.0/#text.0 \"Garden Party\"").await;
	host.wait_for("│ └ #0/p.0 p").await;
	host.close().await;
}

/// An edit discarded through the editor restores what the page's source
/// compiles to: the scene reopens as compiled and the live page follows, and
/// the next session reads the compiled page.
async fn a_discarded_edit_restores_the_source(mut host: impl SurfaceHost) {
	open_editor(&mut host).await;
	select(&mut host, "#0/h1.0/#text.0 \"Garden\"").await;
	host.click_control("Garden").await;
	host.type_text("!").await;
	host.wait_for("#0/h1.0/#text.0 \"Garden!\"").await;
	host.click_text("Discard edit").await;
	host.wait_for("#0/h1.0/#text.0 \"Garden\"").await;
	host.wait_for_absence("Garden!").await;
	host.wait_for_absence("Discard edit").await;
	host.reload().await;
	host.wait_for("#0/h1.0/#text.0 \"Garden\"").await;
	host.shows("Garden!").await.xpect_false();
	host.close().await;
}

/// Route creation: a document the editor creates under the routes folder
/// compiles where the surface writes, serves as a route the shell's sidebar
/// links, and following the link shows it in world, with no page load.
async fn a_created_document_serves_as_a_route(mut host: impl SurfaceHost) {
	open_editor(&mut host).await;
	host.click_control_of("New document", 0).await;
	host.type_text("scene_editor/pages/notes.md").await;
	host.click_text("Create").await;
	// the picker lists it once the package has compiled again
	host.wait_for("scene_editor/pages/notes.md").await;
	host.click_link("notes").await;
	host.wait_for_absence("#0 main").await;
	host.location().await.xpect_eq("/notes");
	host.close().await;
}

on_every_surface!(
	the_edit_button_opens_the_editor,
	the_editor_opens_by_its_url,
	the_editors_own_layout_opens,
	point_and_edit_opens_what_it_points_at,
	the_edit_loop_survives_a_reload,
	a_discarded_edit_restores_the_source,
	a_created_document_serves_as_a_route,
);

// ── Beside another process ──────────────────────────────────────────────────

/// The example on disk in `dir`, its form compiled and its package claimed by
/// another process until the answer drops. Another process is another open
/// file here, which is what the kernel tells apart.
async fn served_elsewhere(dir: &TempDir) -> (BlobStore, std::fs::File) {
	let store = BlobStore::new(FsStore::new(dir.path().clone()));
	let example = BlobStore::new(ExampleStore::disk(ENTRY_DIR));
	for path in SEEDED {
		let path = FwdPath::new(*path).unwrap();
		let bytes = example.get(&path).await.unwrap();
		store.insert(&path, bytes).await.unwrap();
	}
	let mut first =
		TuiHost::boot(store.clone(), ENTRY, UVec2::new(220, 60)).await;
	first.wait_for("carrots").await;
	first.close().await;
	let path = dir.path().join(".beet/pds.serving");
	fs_ext::write(&path, "7").unwrap();
	let server = std::fs::File::open(&path).unwrap();
	server.try_lock().unwrap();
	(store, server)
}

/// An edit of a package another process serves goes back to what is saved, the
/// editor saying which process has it, and one made once that ends is kept.
async fn a_refused_edit_goes_back(
	mut host: impl SurfaceHost,
	server: std::fs::File,
) {
	host.wait_for("carrots").await;
	open_editor(&mut host).await;
	select(&mut host, "#0/h1.0/#text.0 \"Garden\"").await;
	host.click_control("Garden").await;
	host.type_text("!").await;
	host.wait_for("Edit not kept: another process (pid 7)")
		.await;
	host.wait_for("#0/h1.0/#text.0 \"Garden\"").await;
	host.wait_for_absence("Garden!").await;
	host.shows("Discard edit").await.xpect_false();

	drop(server);
	host.click_control("Garden").await;
	host.type_text("!").await;
	host.wait_for("Discard edit").await;
	host.wait_for_absence("Edit not kept").await;
	host.wait_for("#0/h1.0/#text.0 \"Garden!\"").await;
	host.reload().await;
	host.wait_for("#0/h1.0/#text.0 \"Garden!\"").await;
	host.close().await;
}

#[beet_core::test(timeout_ms = 120_000)]
async fn a_refused_edit_goes_back_in_a_terminal() {
	let dir = TempDir::new().unwrap();
	let (store, server) = served_elsewhere(&dir).await;
	let host = TuiHost::boot(store, ENTRY, UVec2::new(220, 60)).await;
	a_refused_edit_goes_back(host, server).await;
}

/// On the pixels a window presents.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_refused_edit_goes_back_in_a_window() {
	let dir = TempDir::new().unwrap();
	let (store, server) = served_elsewhere(&dir).await;
	let host = PixelHost::boot(store, ENTRY, UVec2::new(1600, 1000)).await;
	a_refused_edit_goes_back(host, server).await;
}

/// A refused edit beside a newer one goes to the scene the other process saved,
/// still saying that it was not kept.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_refused_edit_is_said_over_a_newer_scene() {
	let dir = TempDir::new().unwrap();
	let (store, server) = served_elsewhere(&dir).await;
	server.unlock().unwrap();
	let size = UVec2::new(220, 60);
	let mut first = TuiHost::boot(store.clone(), ENTRY, size).await;
	let mut second = TuiHost::boot(store, ENTRY, size).await;
	for host in [&mut first, &mut second] {
		host.wait_for("carrots").await;
		open_editor(host).await;
		select(host, "#0/h1.0/#text.0 \"Garden\"").await;
		host.click_control("Garden").await;
	}
	first.type_text("!").await;
	first.wait_for("Discard edit").await;
	first.close().await;

	server.try_lock().unwrap();
	second.type_text("?").await;
	second.wait_for("#0/h1.0/#text.0 \"Garden!\"").await;
	second.wait_for("Edit not kept").await;
	second.close().await;
}

// ── The terminal alone ──────────────────────────────────────────────────────

/// The live entity the page's use built at `key`.
fn live(host: &mut TuiHost, key: &str) -> Entity {
	let key = EntityKey::parse(key).unwrap();
	host.app
		.world_mut()
		.query::<&Activation>()
		.iter(host.app.world())
		.find(|activation| activation.path.as_str() == SCENE)
		.and_then(|activation| activation.keys.world(&key))
		.unwrap_or_else(|| panic!("entity #{key} is not live"))
}

/// The open scene's document.
fn document(host: &mut TuiHost) -> Value {
	let scene = host
		.app
		.world_mut()
		.query_filtered::<Entity, With<SceneDocument>>()
		.single(host.app.world())
		.expect("no scene open");
	host.app.world().get::<Record>(scene).unwrap().value.clone()
}

/// Every edit lands on the page's own entities in place, never a rebuilt
/// copy: the heading's text entity retyped, a `Name` on the heading, the
/// paragraph's `ChildOf` the heading, and the edit written as patches over
/// the scene at its path, the package showing it once the writes in flight
/// have landed.
#[beet_core::test(timeout_ms = 120_000)]
async fn an_edit_lands_on_the_live_entities() {
	let mut host = terminal().await;
	let text = live(&mut host, "0/h1.0/#text.0");
	open_editor(&mut host).await;
	select(&mut host, "#0/h1.0/#text.0 \"Garden\"").await;
	host.click_control("Garden").await;
	host.type_text(" Party").await;
	host.wait_for("Garden Party").await;
	live(&mut host, "0/h1.0/#text.0").xpect_eq(text);
	host.app
		.world()
		.get::<Value>(text)
		.unwrap()
		.as_str()
		.unwrap()
		.xpect_eq("Garden Party");

	select(&mut host, "#0/h1.0 h1").await;
	host.choose_of("Component", "Name").await;
	host.click_text("Add component").await;
	host.settle(8);
	let heading = live(&mut host, "0/h1.0");
	host.app.world().get::<Name>(heading).is_some().xpect_true();

	select(&mut host, "#0/p.0 p").await;
	host.choose_of("ChildOf", "#0/h1").await;
	host.press(Key::Tab).await;
	let paragraph = live(&mut host, "0/p.0");
	host.app
		.world()
		.get::<ChildOf>(paragraph)
		.unwrap()
		.parent()
		.xpect_eq(heading);
	SceneEntities::of(&document(&mut host))
		.unwrap()
		.target(&EntityKey::parse("0/p.0").unwrap(), &DefId::of::<ChildOf>())
		.xpect_eq(Some(EntityKey::parse("0/h1.0").unwrap()));

	host.settle_tasks().await;
	let edited = host
		.app
		.world_mut()
		.query::<&SceneDocument>()
		.single(host.app.world())
		.unwrap()
		.cid()
		.clone();
	let root = host
		.app
		.world_mut()
		.query_filtered::<Entity, (With<LinkedPackage>, With<SourceCompile>)>()
		.single(host.app.world())
		.unwrap();
	let linked = host.app.world().get::<LinkedPackage>(root).unwrap().clone();
	let written = linked.reread().await.unwrap().unwrap_or(linked);
	written
		.package()
		.scene(&DocPath::from(FwdPath::new(SCENE).unwrap()))
		.unwrap()
		.1
		.xpect_eq(edited);
	written
		.package()
		.patches()
		.of(&FwdPath::new(SCENE).unwrap())
		.is_empty()
		.xpect_false();
}

/// A child added through the inspector is selected as it lands, a row of
/// the tree, and live on the page under its parent.
#[beet_core::test(timeout_ms = 120_000)]
async fn an_added_child_indents_under_its_parent() {
	let mut host = terminal().await;
	open_editor(&mut host).await;
	select(&mut host, "#0/ul.0 ul").await;
	host.click_text("Add child").await;
	host.settle(8);
	let key = host
		.app
		.world_mut()
		.query::<&SceneSelection>()
		.single(host.app.world())
		.unwrap()
		.0
		.clone()
		.unwrap();
	// the row and the inspector's title
	host.wait_for_count(&format!("#{key}"), 2).await;
	let (list, child) =
		(live(&mut host, "0/ul.0"), live(&mut host, key.as_str()));
	host.app
		.world()
		.get::<ChildOf>(child)
		.unwrap()
		.parent()
		.xpect_eq(list);
}

// ── The browser alone ───────────────────────────────────────────────────────

/// Wait until the browser's store holds a write of its own.
async fn marked(host: &BrowserHost) {
	BrowserHost::poll_work(async || match host.is_marked(REPLICA_MARK).await {
		true => Ok(ControlFlow::Break(())),
		false => Ok(ControlFlow::Continue(())),
	})
	.await
	.unwrap_or_else(|err| panic!("nothing written locally: {err}"));
}

/// Wait until the editor has written the edits made so far into the
/// browser's store: a write lands off a task after its edit, one in flight
/// at a time, so after the last edit the next write to land is the last,
/// and a reload before it would read an earlier one.
async fn written(host: &mut BrowserHost) {
	let landed = host.log.matches("written as").count();
	host.console_until("written as").await;
	let deadline = Instant::now() + Duration::from_secs(10);
	while host.log.matches("written as").count() <= landed
		&& Instant::now() < deadline
	{
		host.drain();
		time_ext::sleep(Duration::from_millis(100)).await;
	}
	// a write the last one found already in flight
	time_ext::sleep(Duration::from_millis(1500)).await;
	host.drain();
}

/// The edit button is the intent that boots the entry in the tab: the world
/// adopts the page untouched, the click replays, and the editor previews
/// the live page itself. A first boot reads upstream and writes nothing.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn the_edit_button_boots_on_intent() {
	let mut host = browser().await;
	open_editor(&mut host).await;
	host.painted_clean("/").await;
	host.find(".scene-preview")
		.await
		.xpect_contains_text("carrots")
		.await;
	host.is_marked(REPLICA_MARK).await.xpect_false();
	host.close().await;
}

/// Booting is invisible: the served page and the page the world paints are
/// the same document, pixel for pixel and node for node.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn booting_is_invisible() {
	let mut host = browser().await;
	let before = host.screenshot().await.unwrap();
	let html_before = host.evaluate("document.body.innerHTML").await.unwrap();
	// the intent without the gesture, so the page is exactly as served when
	// the world adopts it
	host.evaluate(&format!(
		"document.querySelector('[{}]').dispatchEvent(new Event('toggle'))",
		PreBoot::INTENT
	))
	.await
	.unwrap();
	host.painted_clean("/").await;
	let after = host.screenshot().await.unwrap();
	let html_after = host.evaluate("document.body.innerHTML").await.unwrap();
	html_after.xpect_eq(html_before);
	(after == before).xpect_true();
	host.close().await;
}

/// The page served with the origin's service worker controlling the tab,
/// so every later navigation is the worker's.
async fn browser_with_worker() -> BrowserHost {
	let mut host = browser().await;
	host.worker_ready().await;
	host
}

/// Edit the page's heading to `Garden!` through the editor, booting the tab
/// on the edit button, and wait until the edit is written into the
/// browser's store.
async fn edit_the_heading(host: &mut BrowserHost) {
	open_editor(host).await;
	select(host, "#0/h1.0/#text.0 \"Garden\"").await;
	host.click_control("Garden").await;
	host.type_text("!").await;
	host.find(".scene-preview h1")
		.await
		.xpect_text("Garden!")
		.await;
	marked(host).await;
	written(host).await;
}

/// Boot the tab's runtime without a gesture, as the edit button's intent
/// does, and wait for it to adopt `path`'s served page untouched.
async fn boot_clean(host: &mut BrowserHost, path: &str) {
	host.evaluate(&format!(
		"document.querySelector('[{}]').dispatchEvent(new Event('toggle'))",
		PreBoot::INTENT
	))
	.await
	.unwrap();
	host.painted_clean(path).await;
}

/// The status the tab's page load was answered with.
async fn load_status(host: &BrowserHost) -> u64 {
	host.evaluate(
		"performance.getEntriesByType('navigation')[0].responseStatus",
	)
	.await
	.unwrap()
	.as_u64()
	.unwrap()
}

/// Whether the origin answered a request for `path` since the last take.
fn reached_origin(host: &mut BrowserHost, path: &str) -> bool {
	host.origin_requests().iter().any(|request| request == path)
}

/// A returning editor is served their edit: the worker, whose world was
/// built behind an earlier page load, follows the tab's write, so the next
/// load of the page shows it before any runtime boots, no request for it
/// reaching the origin, and the tab's runtime adopts that page untouched.
/// What the worker does not serve as a page still reaches the network: the
/// package mount, a route only the server has.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_returning_editor_is_served_their_edit() {
	let mut host = browser_with_worker().await;
	// a first visit's load, the worker's world warming behind it
	host.goto("/").await;
	edit_the_heading(&mut host).await;
	host.origin_requests();
	host.load("/").await;
	host.find("h1").await.xpect_text("Garden!").await;
	host.xpect_no_selector("script[type=module]").await;
	reached_origin(&mut host, "/").xpect_false();
	// under the policy the origin answers a page with
	host.evaluate(
		"new Promise((resolve) => { \
		 document.addEventListener('securitypolicyviolation', \
		 (ev) => resolve(ev.effectiveDirective), { once: true }); \
		 const script = document.createElement('script'); \
		 script.textContent = 'globalThis.ran = 1'; \
		 document.head.append(script); script.remove(); })",
	)
	.await
	.unwrap()
	.xpect_eq(value!("script-src-elem"));
	host.evaluate("globalThis.ran === undefined")
		.await
		.unwrap()
		.xpect_eq(value!(true));
	host.claim_faults("the page's policy refused script-src-elem");
	boot_clean(&mut host, "/").await;
	host.find("h1").await.xpect_text("Garden!").await;

	host.origin_requests();
	host.evaluate(
		"fetch('/package/scene_editor/scene.bsx').then((res) => res.status)",
	)
	.await
	.unwrap()
	.xpect_eq(value!(200));
	reached_origin(&mut host, "/package/scene_editor/scene.bsx").xpect_true();
	host.load("/status").await;
	reached_origin(&mut host, "/status").xpect_true();
	host.close().await;
}

/// A page only the tab holds is a page: a document the editor creates is
/// served by the worker with a `200` on a typed url and a reload of it, no
/// request for it reaching the origin, which has never heard of it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_created_page_is_served_by_the_worker() {
	let mut host = browser_with_worker().await;
	open_editor(&mut host).await;
	host.click_control_of("New document", 0).await;
	host.type_text("scene_editor/pages/notes.md").await;
	host.click_text("Create").await;
	host.wait_for("scene_editor/pages/notes.md").await;
	marked(&host).await;
	host.quiesce().await;
	host.origin_requests();
	host.load("/notes").await;
	load_status(&host).await.xpect_eq(200);
	host.shows("Not Found").await.xpect_false();
	host.reload().await;
	load_status(&host).await.xpect_eq(200);
	host.shows("Not Found").await.xpect_false();
	reached_origin(&mut host, "/notes").xpect_false();
	host.close().await;
}

/// A first visitor waits on no cold worker: with no write of their own, the
/// worker answers their navigation through the browser's preload, which
/// reaches the origin.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_first_visitor_is_answered_by_the_preload() {
	let mut host = browser_with_worker().await;
	host.evaluate(
		"navigator.serviceWorker.ready.then((registration) => registration.navigationPreload.getState()).then((state) => state.enabled)",
	)
	.await
	.unwrap()
	.xpect_eq(value!(true));
	host.origin_requests();
	host.load("/").await;
	host.wait_for("Garden").await;
	reached_origin(&mut host, "/").xpect_true();
	host.is_marked(REPLICA_MARK).await.xpect_false();
	host.close().await;
}

/// A new build installs a new worker, which claims the tab once active and,
/// booting cold on the next navigation, answers it from the browser's
/// store: the script names its build by the cid the package record holds,
/// so a build the package compiles changes the script the browser checks.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_new_build_replaces_the_worker() {
	let mut host = browser_with_worker().await;
	edit_the_heading(&mut host).await;
	// the same build with an empty custom section appended: valid wasm, new
	// bytes
	let wasm = fwd_path!("runtime/beet-sw/browser/main.wasm");
	let mut bytes = host.store.get(&wasm).await.unwrap().to_vec();
	bytes.extend_from_slice(&[0, 5, 4, b'n', b'e', b'x', b't']);
	// the watched package compiles the new build, so its record names the
	// new bytes and the served runtime follows it
	host.store.insert(&wasm, bytes).await.unwrap();
	host.evaluate(
		"globalThis.beetWorkerChanged = false; navigator.serviceWorker.addEventListener('controllerchange', () => { globalThis.beetWorkerChanged = true; })",
	)
	.await
	.unwrap();
	// asked again each time, since the check that finds the script unchanged
	// ran before the package compiled the build
	BrowserHost::poll_work(async || {
		Ok(
			match host
				.evaluate(
					"navigator.serviceWorker.ready.then((registration) => registration.update()).catch(() => {}).then(() => globalThis.beetWorkerChanged)",
				)
				.await?
				.as_bool()
				.unwrap_or_default()
			{
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			},
		)
	})
	.await
	.unwrap_or_else(|err| panic!("no new worker claimed the tab: {err}"));
	host.origin_requests();
	host.load("/").await;
	host.find("h1").await.xpect_text("Garden!").await;
	reached_origin(&mut host, "/").xpect_false();
	host.close().await;
}

/// A stopped worker boots on the next navigation and answers it: a browser
/// stops a worker idle for thirty seconds, its world gone with it, so the
/// navigation waits while it builds again from the browser's store, the
/// edit there, and never reaches the origin.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_stopped_worker_boots_on_the_next_navigation() {
	let mut host = browser_with_worker().await;
	edit_the_heading(&mut host).await;
	host.load("/").await;
	host.find("h1").await.xpect_text("Garden!").await;
	// past the browser's idle timeout, so the worker is stopped
	time_ext::sleep(Duration::from_secs(45)).await;
	host.origin_requests();
	host.load("/").await;
	host.find("h1").await.xpect_text("Garden!").await;
	reached_origin(&mut host, "/").xpect_false();
	host.close().await;
}

/// A page visited serves with the network off, through the worker as
/// online, from what the browser's store and blob cache hold; a page whose
/// scene was never fetched fails naming what it could not read, served as
/// the error page rather than hanging.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui build-wasm-sw` + chromedriver"]
async fn a_visited_page_serves_offline() {
	let mut host = browser_with_worker().await;
	host.origin_requests();
	host.goto("/").await;
	// the worker renders the page behind the network's answer, reading the
	// package through the origin
	BrowserHost::poll_work(async || {
		Ok(
			match host
				.origin_requests()
				.iter()
				.any(|request| request.starts_with("/package/.beet/"))
			{
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			},
		)
	})
	.await
	.unwrap_or_else(|err| panic!("the worker never warmed: {err}"));
	host.quiesce().await;
	host.stop_server();
	host.load("/").await;
	host.wait_for("carrots").await;
	host.find("h1").await.xpect_text("Garden").await;
	// never visited, so its scene was never fetched: the read fails as any
	// does, the worker's log naming the blob, and the page is the error page
	host.load("/about").await;
	load_status(&host).await.xpect_greater_than(499);
	host.shows("About").await.xpect_false();
	host.claim_faults("holds no blob")
		.join("\n")
		.xpect_contains("scene_editor/pages/about.md");
	host.failed_responses();
	host.close().await;
}

/// A booted tab follows an internal link in world: no page load, so a mark
/// the page's window carries survives and no request for the page reaches
/// the origin, and Back returns in world too.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn an_internal_link_is_followed_in_world() {
	let mut host = browser().await;
	open_editor(&mut host).await;
	host.painted_clean("/").await;
	host.evaluate("globalThis.beetUnloaded = false")
		.await
		.unwrap();
	host.requested();
	host.click_link("About").await;
	host.wait_for_absence("#0 main").await;
	host.location().await.xpect_eq("/about");
	host.evaluate("globalThis.beetUnloaded")
		.await
		.unwrap()
		.xpect_eq(Value::Bool(false));
	host.requested()
		.into_iter()
		.filter(|url| url.ends_with("/about"))
		.collect::<Vec<_>>()
		.xpect_empty();
	host.back().await;
	host.wait_for("#0 main").await;
	host.location().await.xpect_eq(editor_url(None));
	host.evaluate("globalThis.beetUnloaded")
		.await
		.unwrap()
		.xpect_eq(Value::Bool(false));
	host.close().await;
}

/// Every other link keeps the browser's behavior: a click with a modifier
/// key, and a link elsewhere, to a file, opening another browsing context or
/// downloading, each keeps its default action, which only an internal link's
/// plain click is denied. A probe on the window, after the page's own
/// listeners, records whether the default was prevented and then prevents it
/// itself, so no case leaves the page.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn other_links_keep_the_browser_behavior() {
	let mut host = browser().await;
	open_editor(&mut host).await;
	host.painted_clean("/").await;
	host.evaluate(
		"globalThis.beetPrevented = []; addEventListener('click', (ev) => { beetPrevented.push(ev.defaultPrevented); ev.preventDefault(); })",
	)
	.await
	.unwrap();
	// each probe clicks the sidebar's `About` link, a link the world
	// painted, as `attributes` make it, with `modifier` held
	let probe = async |host: &BrowserHost, attributes: &str, modifier: &str| {
		host.evaluate(&format!(
			"(() => {{ const link = [...document.querySelectorAll('a')].find((link) => link.textContent.trim() === 'About'); \
			const saved = link.getAttribute('href'); {attributes}; \
			link.dispatchEvent(new MouseEvent('click', {{ bubbles: true, cancelable: true, button: 0, {modifier} }})); \
			link.setAttribute('href', saved); link.removeAttribute('target'); link.removeAttribute('download'); }})()"
		))
		.await
		.unwrap();
		host.evaluate("beetPrevented.pop()")
			.await
			.unwrap()
			.as_bool()
			.unwrap()
	};
	probe(&host, "", "").await.xpect_true();
	probe(&host, "", "ctrlKey: true").await.xpect_false();
	probe(&host, "", "metaKey: true").await.xpect_false();
	probe(&host, "", "shiftKey: true").await.xpect_false();
	probe(
		&host,
		"link.setAttribute('href', 'https://example.com/elsewhere')",
		"",
	)
	.await
	.xpect_false();
	probe(
		&host,
		"link.setAttribute('href', '/package/scene_editor/scene.bsx')",
		"",
	)
	.await
	.xpect_false();
	probe(&host, "link.setAttribute('target', '_blank')", "")
		.await
		.xpect_false();
	probe(&host, "link.setAttribute('download', '')", "")
		.await
		.xpect_false();
	// an anchor a page script added has no entity behind it, so it is the
	// browser's too
	host.evaluate(
		"(() => { const link = document.createElement('a'); link.setAttribute('href', '/about'); document.body.append(link); \
		link.dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true, button: 0 })); link.remove(); })()",
	)
	.await
	.unwrap();
	host.evaluate("beetPrevented.pop()")
		.await
		.unwrap()
		.as_bool()
		.unwrap()
		.xpect_false();
	// the internal link the world prevented was followed in world, landing
	// a frame or more after its click
	host.wait_for_absence("#0 main").await;
	host.location().await.xpect_eq("/about");
	host.close().await;
}

/// Where a site has an editor and no service worker, its server answers a page
/// without the edits its reader's browser holds, so the page's policy lacks a
/// host an edit added: the tab says so and holds to the policy it was served
/// with, having the browser load another page needing that host, which the
/// server allows it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn an_edited_page_keeps_the_policy_it_was_served_with() {
	const PLAIN: &str = "scene_editor/pages/plain.bsx";
	const EDITED: &str = "https://a.example.org";
	const MARKED: &str = "globalThis.followedInPlace === true";
	let memory =
		ExampleStore::seeded(ENTRY_DIR, &[SEEDED, RUNTIME].concat()).await;
	let store = BlobStore::new(memory.clone());
	let edit = async |path: &str, old: &str, new: &str| {
		let path = FwdPath::new(path).unwrap();
		let text = store.get(&path).await.unwrap();
		let text = std::str::from_utf8(&text).unwrap();
		text.matches(old).count().xpect_eq(1);
		store.insert(&path, text.replace(old, new)).await.unwrap();
	};
	edit(
		ENTRY,
		"BootPolicy::Intent)",
		r#"BootPolicy::Intent, AllowedHostsPolicy, AllowedHosts{hosts:["a.example.or", "a.example.org"]})"#,
	)
	.await;
	edit(
		ENTRY,
		r#"<ServiceWorker runtime="beet-sw" package="/package" entry="scene_editor.bsx" offline=true/>"#,
		"",
	)
	.await;
	edit(
		"templates/EditorShell.bsx",
		r#"<ServiceWorkerScript slot="head"/>"#,
		"",
	)
	.await;
	for (path, page) in [
		(
			PLAIN,
			r#"<main><h1>Plain</h1><img src="https://a.example.or"/></main>"#,
		),
		(
			"scene_editor/pages/other.bsx",
			r#"<main><h1>Other</h1><img src="https://a.example.org/other.png"/></main>"#,
		),
	] {
		store
			.insert(&FwdPath::new(path).unwrap(), page)
			.await
			.unwrap();
	}
	let mut host = BrowserHost::serve(memory, ENTRY, "").await;
	host.set_viewport(1600, 1000).await.unwrap();

	// the picture moved to another host the site allows, by one key, so no half
	// typed host compiles on the way
	let editor = Url::from("/edit")
		.with_param("document", PLAIN)
		.path_and_query();
	host.goto(&editor).await;
	host.painted(&editor).await;
	select(&mut host, "#0/img.0/@src @src").await;
	host.click_control("https://a.example.or").await;
	host.type_text("g").await;
	marked(&host).await;
	written(&mut host).await;

	// the server knows nothing of it
	host.load("/plain").await;
	host.page_policy().await.xnot().xpect_contains(EDITED);
	host.evaluate("globalThis.followedInPlace = true")
		.await
		.unwrap();
	host.boot().await.xpect_true();
	host.painted("/plain").await;
	host.wait_until(&format!(
		"!!document.querySelector('img[src=\"{EDITED}\"]')"
	))
	.await;
	host.claim_faults("needs hosts it was not served with");
	host.claim_faults(
		"the page's policy refused img-src https://a.example.org",
	);
	host.wait_until(MARKED).await;

	host.follow("/other").await;
	host.wait_until(&format!("location.pathname === '/other' && !({MARKED})"))
		.await;
	host.page_policy().await.xpect_contains(EDITED);
	host.close().await;
}
