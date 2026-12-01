//! The live-TUI acceptance suite for the on-disk `examples/ui/scene_editor.bsx`
//! entry: the real entry, its page and the editor on a route of its own,
//! booted into an in-process [`ChannelTerminal`] and driven with terminal
//! bytes.
//!
//! This is the scene editor's embodiment gate. Every widget is pinned in its
//! own harness; what only this suite can show is that an *authored* entry
//! assembles them: the editor opened from the page's edit button and from the
//! point and edit gesture, every control editing the page's scene with the
//! live page following in place, the edit written as the scene at its path,
//! and a document the editor creates serving as a route.
//!
//! The store is in-memory, seeded from the on-disk entry through the shared
//! [`TuiHost`], so every write lands in memory.
beet::test_main!();

use beet::prelude::*;
use std::ops::Deref;
use std::ops::DerefMut;

#[path = "tui_host/mod.rs"]
mod tui_host;
use tui_host::TuiHost;

/// The entry document within the examples directory.
const ENTRY: &str = "scene_editor.bsx";
/// The page's document, as the entry names it.
const SCENE: &str = "scene_editor/scene.bsx";
/// The document shell the entry wraps its pages in.
const SHELL: &str = "templates/EditorShell.bsx";
/// The one page of the entry's routes directory.
const ABOUT: &str = "scene_editor/pages/about.md";
/// A viewport wide enough for the editor's four columns and tall enough that
/// no case scrolls.
const SIZE: UVec2 = UVec2::new(220, 60);

/// The booted entry: the shared [`TuiHost`] over the scene editor entry, plus
/// the scene reads and the editor gestures its cases make.
struct SceneHost(TuiHost);

impl Deref for SceneHost {
	type Target = TuiHost;
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl DerefMut for SceneHost {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

impl SceneHost {
	/// Boot the entry over a store holding it, the page and the shell, and
	/// wait for the page to paint.
	async fn new() -> Self {
		let store = TuiHost::seeded_store(&[ENTRY, SCENE, SHELL, ABOUT]).await;
		let mut host = Self(TuiHost::boot(store, ENTRY, SIZE).await);
		host.step_until("carrots");
		host
	}

	/// The open scene's host.
	fn scene(&mut self) -> Entity {
		self.app
			.world_mut()
			.query_filtered::<Entity, With<SceneDocument>>()
			.single(self.app.world())
			.expect("no scene open")
	}

	/// The open scene's document.
	fn document(&mut self) -> Value {
		let scene = self.scene();
		self.app.world().get::<Document>(scene).unwrap().0.clone()
	}

	/// The live entity the page's use built at `key`.
	fn live(&mut self, key: &str) -> Entity {
		let key = EntityKey::parse(key).unwrap();
		self.app
			.world_mut()
			.query::<&Activation>()
			.iter(self.app.world())
			.find(|activation| activation.path.as_str() == SCENE)
			.and_then(|activation| activation.keys.world(&key))
			.unwrap_or_else(|| panic!("entity #{key} is not live"))
	}

	/// The focused element within the editor, the page behind it keeping the
	/// focus it had on its own route.
	fn editor_focus(&mut self) -> Entity {
		self.app
			.world_mut()
			.run_system_once(
				|focused: Query<Entity, With<Focus>>,
				 editors: AncestorQuery<(), With<SceneEditorRoot>>| {
					focused
						.iter()
						.find(|entity| editors.get(*entity).is_ok())
						.expect("nothing focused in the editor")
				},
			)
			.unwrap()
	}

	/// Open the editor through the page's edit button and wait for its tree.
	fn open_editor(&mut self) {
		self.click_text("Edit this page");
		self.step_until("#0 main");
	}

	/// Select the entity whose tree row reads `label`, waiting for its
	/// inspector: the title is the label's second sighting, and the generated
	/// controls bind their values a frame after the form they sit in.
	fn select(&mut self, label: &str) {
		self.click_text(label);
		self.step_until_count(label, 2);
		self.step_until("Add component");
		self.settle(8);
	}

	/// Choose through the picker keyed `key`: open it, type `filter` to refine
	/// its rows, and Enter the first match.
	fn pick(&mut self, key: &str, filter: &str) {
		self.click_control_of(key, 0);
		self.type_text(filter);
		self.press_enter();
	}
}

/// The page boots as its own: the editor is no part of it and nowhere on the
/// screen, and its edit button opens the editor on the page's scene, the
/// tree, the picker and the preview of the page beside the inspector.
#[beet::test]
async fn the_edit_button_opens_the_editor() {
	let mut host = SceneHost::new().await;
	host.folded_frame()
		.xpect_contains("Garden")
		.xpect_contains("carrots")
		// the footer's line for this surface, and not the browser's
		.xpect_contains("Ctrl+C quits")
		.xnot()
		.xpect_contains("edits stay in this browser")
		.xnot()
		.xpect_contains("#0 main");
	host.open_editor();
	host.folded_frame()
		.xpect_contains("├ #0/h1.0 h1")
		.xpect_contains("└ #0/ul.0/li.2/#text.0 \"kale\"")
		.xpect_contains("scene_editor/scene.bsx")
		.xpect_contains("scene_editor.bsx")
		.xpect_contains("Select an entity in the tree");
}

/// Point and edit: arm the gesture, point at the page, and the editor opens
/// on the scene that built what was pointed at, with it selected.
#[beet::test]
async fn point_and_edit_opens_what_it_points_at() {
	let mut host = SceneHost::new().await;
	host.click_text("Point and edit");
	host.settle(4);
	host.click_text("beets");
	host.step_until("#0 main");
	host.settle(4);
	let selected = host
		.app
		.world_mut()
		.query::<&SceneSelection>()
		.single(host.app.world())
		.unwrap()
		.0
		.clone();
	selected.xpect_eq(Some(EntityKey::parse("0/ul.0/li.1/#text.0").unwrap()));
}

/// The editor's loop, through the terminal: select the heading's text and
/// retype it, the live page following mid-keystroke with the caret
/// untouched, add a `Name` through the component picker, reparent the
/// paragraph under the heading through its `ChildOf` picker (a reference
/// lands on blur), then find the page itself edited in place and the edit
/// written as the scene at its path.
#[beet::test]
async fn an_edit_lands_on_the_live_page_and_is_written() {
	let mut host = SceneHost::new().await;
	let text = host.live("0/h1.0/#text.0");
	host.open_editor();

	// a text edit reaches the preview mid-keystroke, the control keeping focus
	host.select("#0/h1.0/#text.0 \"Garden\"");
	host.click_control_of("Value", 0);
	let control = host.editor_focus();
	host.type_text(" Party");
	host.step_until_folded("Garden Party")
		.xpect_contains("#0/h1.0/#text.0 \"Garden Party\"");
	host.editor_focus().xpect_eq(control);
	// the live page's own entity, changed in place
	host.live("0/h1.0/#text.0").xpect_eq(text);
	host.app
		.world()
		.get::<Value>(text)
		.unwrap()
		.as_str()
		.unwrap()
		.xpect_eq("Garden Party");

	// a component added through the picker lands on the live entity
	host.select("#0/h1.0 h1");
	host.pick("Component", "name");
	host.click_text("Add component");
	host.settle(8);
	let heading = host.live("0/h1.0");
	host.app.world().get::<Name>(heading).is_some().xpect_true();

	// a reparent through the `ChildOf` picker writes on blur
	host.select("#0/p.0 p");
	host.pick("ChildOf", "h1");
	host.press_tab();
	host.settle(8);
	let paragraph = host.live("0/p.0");
	host.app
		.world()
		.get::<ChildOf>(paragraph)
		.unwrap()
		.parent()
		.xpect_eq(heading);
	SceneEntities::of(&host.document())
		.unwrap()
		.target(&EntityKey::parse("0/p.0").unwrap(), ChildOf::type_path())
		.xpect_eq(Some(EntityKey::parse("0/h1.0").unwrap()));

	// written as the scene at its path, the package record naming it once
	// the writes in flight have landed
	for _ in 0..8 {
		host.app.update();
		AsyncRunner::settle_async_tasks(host.app.world_mut()).await;
	}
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
}

/// A child added through the inspector is selected as it lands, a row of
/// the tree, and live on the page under its parent.
#[beet::test]
async fn an_added_child_indents_under_its_parent() {
	let mut host = SceneHost::new().await;
	host.open_editor();
	host.select("#0/ul.0 ul");
	host.click_text("Add child");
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
	host.step_until_count(&format!("#{key}"), 2);
	let (list, child) = (host.live("0/ul.0"), host.live(key.as_str()));
	host.app
		.world()
		.get::<ChildOf>(child)
		.unwrap()
		.parent()
		.xpect_eq(list);
}

/// Route creation: a document the editor creates under the routes
/// directory is an authored document, the store change compiling the package
/// again and linking it, so it serves as a route the sidebar links, and
/// following the link shows it.
#[beet::test]
async fn a_created_document_serves_as_a_route() {
	let mut host = SceneHost::new().await;
	host.open_editor();
	let create = host
		.app
		.world_mut()
		.query_filtered::<Entity, With<NewDocument>>()
		.single(host.app.world())
		.unwrap();
	let form = host.app.world().get::<ChildOf>(create).unwrap().parent();
	host.app.world_mut().get_mut::<Document>(form).unwrap().0 =
		value!({ "path": "scene_editor/pages/notes.md" });
	host.click_text("Create");
	// the picker lists it once the package has compiled again
	host.step_until("scene_editor/pages/notes.md");
	// the shell's sidebar links the new route, and following it shows the page
	host.step_until("notes");
	let navigator = host.host;
	host.app
		.world_mut()
		.run_async_local_then(async move |world| {
			Navigator::navigate_to(world.entity(navigator), "/notes").await
		})
		.await
		.unwrap();
	host.step_until_folded("notes");
	host.folded_frame().xnot().xpect_contains("#0 main");
}
