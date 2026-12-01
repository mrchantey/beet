//! The browser acceptance suite for the on-disk `examples/ui/scene_editor.bsx`
//! entry, the twin of `scene_editor_tui.rs`: the served page boots the wasm
//! `beet` binary on the same entry it was rendered by, and the editor edits
//! the page's scene in the tab.
//!
//! This is the scene editor's embodiment gate on the web. Every widget is
//! pinned in its own harness and the DOM sink and input path under
//! `#[beet_core::test(browser)]`; what only this suite can show is that an
//! *authored* entry assembles them in a real browser: the tab boots the entry
//! through the published store when someone reaches for an edit button, the
//! editor opens on its own route, every control edits the scene with the live
//! page following in place, each edit is written into the browser's own
//! store, a reload reproduces the edited page from it, and a document the
//! editor creates compiles in the tab and serves as a route.
//!
//! The page is a launch description whose wasm loads on intent (an edit
//! button), so a visitor who only reads it loads nothing. When the world
//! arrives it adopts the served page node for node rather than repainting it,
//! and a returning editor, whose edits the served page cannot show, never
//! sees the published text: their page is hidden until the world paints.
//!
//! The example is served the way `beet --entry=examples/ui/scene_editor.bsx`
//! serves it, from an in-memory copy of the entry, its documents, its shell
//! and the wasm runtime (the shared [`BrowserHost`]). Needs the wasm runtime
//! and a browser on PATH:
//!
//! ```sh
//! just test-scene-editor-browser   # builds beet-ui.wasm, then runs this
//! ```
beet::test_main!();

mod browser_host;
use browser_host::*;

use beet::net::prelude::webdriver::*;
use beet::prelude::*;
use bevy::input::keyboard::Key;
use std::ops::Deref;
use std::ops::DerefMut;

/// The example's directory, the entry's source directory.
const ENTRY_DIR: &str = "examples/ui";
/// The entry document within it.
const ENTRY: &str = "scene_editor.bsx";
/// What the entry's store must hold: the entry, the page, the routes
/// directory's page, the document shell, and the wasm runtime its page boots
/// (through the `wasm/` links to the build output).
const SEEDED: &[&str] = &[
	ENTRY,
	"scene_editor/scene.bsx",
	"scene_editor/pages/about.md",
	"templates/EditorShell.bsx",
	"wasm/beet-ui.wasm",
	"wasm/beet-ui.js",
];
/// The local-storage bit the browser's store sets on its first write, as the
/// page names its package store.
const FORK_MARK: &str = "beet:fork:http:package";
/// A tab wide enough for the editor's four columns and the shell's sidebar,
/// which collapses below `SIDEBAR_BREAKPOINT_PX`.
const VIEWPORT: (u32, u32) = (1600, 1000);

/// The served page in a driven tab: the shared [`BrowserHost`] over the scene
/// editor entry, plus the editor gestures its cases make.
struct SceneHost(BrowserHost);

impl Deref for SceneHost {
	type Target = BrowserHost;
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl DerefMut for SceneHost {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

impl SceneHost {
	/// Serve the example over a store holding what [`SEEDED`] names, and
	/// open the page: served, inert, the wasm not yet asked for.
	async fn new() -> Self {
		let store = BrowserHost::seeded_store(ENTRY_DIR, SEEDED).await;
		let mut host = Self(BrowserHost::serve(store, ENTRY, "").await);
		host.page
			.set_viewport(VIEWPORT.0, VIEWPORT.1)
			.await
			.unwrap();
		host.goto("/").await;
		host.find_text("Garden").await;
		host
	}

	/// Load the page again: the next session. A browser holding edits boots
	/// at once behind a hidden body; wait for the paint that reveals it.
	async fn reload(&mut self) {
		self.goto("/").await;
		self.painted("/").await;
	}

	/// Reach for the edit button, the intent that loads the wasm on a first
	/// visit, and wait for the editor's tree on its route.
	async fn open_editor(&mut self) {
		self.click_text("Edit this page").await.unwrap();
		self.find_row("#0 main").await;
	}

	/// The first element matching `selector` whose text contains `needle`,
	/// polled fresh each time since a generation replaces its rows.
	async fn find_containing(
		&self,
		selector: &str,
		needle: &str,
	) -> WebElement {
		let page = &self.page;
		poll_ext::poll_async(async || {
			for element in page.try_find_all(selector).await? {
				let text = element.text_content().await?.unwrap_or_default();
				if fold(text).contains(needle) {
					return Ok(ControlFlow::Break(element));
				}
			}
			Ok(ControlFlow::Continue(()))
		})
		.await
		.unwrap_or_else(|err| {
			panic!("no `{selector}` containing {needle:?}: {err}")
		})
	}

	/// The tree row whose label contains `label`.
	async fn find_row(&self, label: &str) -> WebElement {
		self.find_containing(".scene-tree-row", label).await
	}

	/// Select the entity whose tree row reads `label`, waiting for its
	/// inspector's title to name it.
	async fn select(&mut self, label: &str) {
		self.find_row(label).await.click().await.unwrap();
		self.find_containing(".scene-inspector-title", label).await;
	}

	/// The selector of the inspector's control for the component `key`, by
	/// the form name the control carries.
	fn control(key: &str) -> String {
		format!(".scene-inspector [name$=\"::{key}\"]")
	}

	/// The inspector's component picker: the one select the form leaves
	/// unnamed, so a key still being chosen is never submitted.
	const COMPONENT_PICKER: &str = ".scene-inspector select:not([name])";

	/// Choose through the picker at `selector` by typing `prefix`.
	async fn pick(&self, selector: &str, prefix: &str) {
		self.find(selector).await.type_ahead(prefix).await.unwrap();
	}

	/// The control holding the keyboard focus and where its caret sits.
	async fn caret(&self) -> (String, u64) {
		let caret = self
			.evaluate_value(
				"[document.activeElement.name, document.activeElement.selectionStart]",
			)
			.await
			.unwrap();
		(
			caret[0].as_str().unwrap_or_default().to_string(),
			caret[1].as_u64().unwrap_or_default(),
		)
	}

	/// The footer's lines as the page shows them, the surface fork applied.
	async fn footer_lines(&self) -> Vec<String> {
		self.evaluate_value(
			"[...document.querySelectorAll('footer span')]
				.filter((span) => getComputedStyle(span).display !== 'none')
				.map((span) => span.textContent)",
		)
		.await
		.unwrap()
		.as_list()
		.unwrap()
		.iter()
		.map(|line| line.as_str().unwrap().to_string())
		.collect()
	}

	/// Whether the browser's store holds a write of its own.
	async fn is_marked(&self) -> bool {
		self.evaluate_value(&format!("localStorage.getItem({FORK_MARK:?})"))
			.await
			.unwrap()
			.as_str()
			.ok() == Some("1")
	}

	/// Wait until the browser's store holds a write of its own: an edit is
	/// written off a task after the edit that made it.
	async fn marked(&self) {
		poll_ext::poll_async(async || match self.is_marked().await {
			true => Ok(ControlFlow::Break(())),
			false => Ok(ControlFlow::Continue(())),
		})
		.await
		.unwrap_or_else(|err| panic!("nothing written locally: {err}"));
	}

	/// Wait until the editor has written the edits made so far into the
	/// browser's store: a write lands off a task after its edit, one in
	/// flight at a time, so after the last edit the next write to land is
	/// the last, and a reload before it would read an earlier one.
	async fn written(&mut self) {
		let landed = self.log.matches("written as").count();
		self.console_until_with("written as", async |_| {}).await;
		let deadline = Instant::now() + Duration::from_secs(10);
		while self.log.matches("written as").count() <= landed
			&& Instant::now() < deadline
		{
			self.drain();
			time_ext::sleep(Duration::from_millis(100)).await;
		}
		// a write the last one found already in flight
		time_ext::sleep(Duration::from_millis(1500)).await;
		self.drain();
	}

	/// Close the tab and the served app, failing on anything either
	/// reported.
	async fn kill(self) { self.0.kill().await }
}

/// No-break spaces folded to spaces, so a tree needle reads as the terminal
/// paints it.
fn fold(text: String) -> String { text.replace('\u{a0}', " ") }

/// The page paints as served, inert, and the edit button is the intent that
/// boots the entry in the tab: the world adopts the page untouched, the
/// click replays, and the editor opens on its route over the page's scene,
/// the page previewed beside it. A first boot reads upstream and writes
/// nothing.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn the_edit_button_opens_the_editor() {
	let mut host = SceneHost::new().await;
	host.find_text("carrots").await;
	host.footer_lines().await.xpect_eq(vec![
		"Tab moves · Enter activates · ↑↓ scrolls · edits stay in this browser"
			.to_string(),
	]);
	host.open_editor().await;
	host.find_row("├ #0/h1.0 h1").await;
	host.find_row("└ #0/ul.0/li.2/#text.0 \"kale\"").await;
	host.find_text("Select an entity in the tree").await;
	host.find_containing(".document-picker-row", "scene_editor/scene.bsx")
		.await;
	// the preview is the live page itself
	host.find_containing(".scene-preview", "carrots").await;
	host.is_marked().await.xpect_false();
	host.kill().await;
}

/// The editor's loop, through trusted input in the tab: retype the heading
/// and watch the preview follow mid-keystroke with the caret untouched, add
/// a `Name`, reparent the paragraph under the heading (a reference lands on
/// blur), then reload the page and find every edit came back from the
/// browser's own store, the published page untouched.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn the_edit_loop_survives_a_reload() {
	let mut host = SceneHost::new().await;
	host.open_editor().await;

	host.select("#0/h1.0/#text.0 \"Garden\"").await;
	let value = SceneHost::control("Value");
	let control = host.find(&value).await;
	control.xpect_value("Garden").await;
	let name = control.get_attribute("name").await.unwrap().unwrap();
	control.type_text(" Party").await.unwrap();
	host.find(".scene-preview h1")
		.await
		.xpect_text("Garden Party")
		.await;
	host.find_row("#0/h1.0/#text.0 \"Garden Party\"").await;
	host.caret()
		.await
		.xpect_eq((name, "Garden Party".len() as u64));
	host.marked().await;

	// a component added through the picker lands on the live entity
	host.select("#0/h1.0 h1").await;
	host.pick(SceneHost::COMPONENT_PICKER, "Name").await;
	host.click_text("Add component").await.unwrap();
	host.find(&SceneHost::control("Name")).await;

	// a reparent through the `ChildOf` picker writes on blur
	host.select("#0/p.0 p").await;
	host.pick(&SceneHost::control("ChildOf"), "#0/h1").await;
	host.press(Key::Tab).await.unwrap();
	host.find(".scene-preview h1 > p").await;
	host.written().await;

	// the next session boots the edited page from the browser's store
	host.reload().await;
	host.find("h1")
		.await
		.xpect_contains_text("Garden Party")
		.await;
	host.find("h1 > p").await;
	host.kill().await;
}

/// Point and edit: arm the gesture, point at the page, and the editor opens
/// on the scene that built what was pointed at, with it selected: the list
/// item, since a tab's click targets the element, never its text. The tab's
/// history follows the in-world navigation, so the address reads the
/// editor's route and Back returns to the page.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn point_and_edit_opens_what_it_points_at() {
	let mut host = SceneHost::new().await;
	host.click_text("Point and edit").await.unwrap();
	host.painted_clean("/").await;
	host.click_text("beets").await.unwrap();
	host.find_containing(".scene-inspector-title", "#0/ul.0/li.1 li")
		.await;
	host.evaluate_value("location.pathname")
		.await
		.unwrap()
		.xpect_eq(Value::from("/edit"));
	host.evaluate("history.back()").await.unwrap();
	host.xpect_no_selector(".scene-editor").await;
	host.find_text("carrots").await;
	host.kill().await;
}

/// Route creation in the tab: a document the editor creates under the
/// routes directory compiles into the browser's own store, serves as a
/// route the shell's sidebar links, and following the link shows it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn a_created_document_serves_as_a_route() {
	let mut host = SceneHost::new().await;
	host.open_editor().await;
	host.find(".document-picker-new input")
		.await
		.type_text("scene_editor/pages/notes.md")
		.await
		.unwrap();
	host.click_text("Create").await.unwrap();
	host.find_containing(".document-picker-row", "scene_editor/pages/notes.md")
		.await;
	host.find_containing(".sidebar-link", "notes")
		.await
		.click()
		.await
		.unwrap();
	host.find("h1").await.xpect_text("notes").await;
	// a browser follows a link with a page load, and the server never held
	// the page: its 404 boots the runtime, which serves the page from the
	// browser's store
	let [failed] = host.failed_responses().try_into().unwrap();
	failed.xpect_starts_with("404").xpect_ends_with("/notes");
	host.kill().await;
}

/// Booting is invisible: the served page and the page the world paints are
/// the same document, pixel for pixel and node for node.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn booting_is_invisible() {
	let mut host = SceneHost::new().await;
	let before = host.screenshot().await.unwrap();
	let html_before = host
		.evaluate_value("document.body.innerHTML")
		.await
		.unwrap();
	// the intent without the gesture, so the page is exactly as served when
	// the world adopts it
	host.evaluate(
		"document.querySelector('[data-beet-boot]').dispatchEvent(new Event('toggle'))",
	)
	.await
	.unwrap();
	host.painted_clean("/").await;
	let after = host.screenshot().await.unwrap();
	let html_after = host
		.evaluate_value("document.body.innerHTML")
		.await
		.unwrap();
	html_after.xpect_eq(html_before);
	(after == before).xpect_true();
	host.kill().await;
}

/// A returning editor never sees the published text: an edit writes into
/// the browser's store and marks the browser, and the next load hides the
/// served body and boots at once, revealing the page only once its world has
/// painted the edit over it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn a_returning_editor_never_sees_the_published_text() {
	let mut host = SceneHost::new().await;
	host.open_editor().await;
	host.select("#0/h1.0/#text.0 \"Garden\"").await;
	host.find(&SceneHost::control("Value"))
		.await
		.type_text("!")
		.await
		.unwrap();
	host.find(".scene-preview h1")
		.await
		.xpect_text("Garden!")
		.await;
	host.marked().await;
	host.written().await;
	// the next load: hidden, and booting without a gesture
	host.goto("/").await;
	let mut samples = 0;
	host.painted_with("/", async |page| {
		let sample = page
			.evaluate_value(
				"[getComputedStyle(document.body).visibility, document.querySelector('h1').textContent]",
			)
			.await
			.unwrap();
		let (visibility, heading) = (
			sample[0].as_str().unwrap().to_string(),
			sample[1].as_str().unwrap().to_string(),
		);
		samples += 1;
		(visibility == "hidden" || heading == "Garden!").xpect_true();
	})
	.await;
	samples.xpect_greater_than(0);
	host.find("h1").await.xpect_text("Garden!").await;
	host.evaluate_value("getComputedStyle(document.body).visibility")
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.xpect_eq("visible");
	host.xpect_no_selector(&format!("#{}", PreBoot::STYLE_ID))
		.await;
	host.kill().await;
}
