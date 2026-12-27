//! The acceptance suite for the on-disk `examples/ui/dynamic_view.bsx` todo
//! list, every case written once and run on every surface: booted into an
//! in-process terminal and driven with terminal bytes, onto the pixels a window
//! shows and driven with a window's messages, and served as the
//! binary serves it to a real tab, whose page boots the wasm `beet` binary on
//! the same entry and adopts the served page untouched.
//!
//! This is the embodiment gate. Every piece the todo list is made of is unit-tested
//! in its own crate; what only this suite can show is that an *authored*
//! entry assembles them: a seed read out of a store naming a
//! schema-only document as its rows' item, a view and a form generated from
//! what those documents declare, and the scene editor growing the row schema
//! under rows that stay as they were.
//!
//! The store is an in-memory copy of the example ([`ExampleStore`]). An
//! in-process surface runs over it, so its user's records are written to the package's
//! space repo there; a browser writes its own store in front of it, and a
//! reload proves an edit through it.
//!
//! ```sh
//! cargo test --test dynamic_view --features "router style json fs http_server tui pixel tui_server scene testing webdriver compile"
//! just test-dynamic-view-browser   # the browser half too, building beet-ui.wasm and beet-sw.wasm first
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::keyboard::Key;

/// The example's directory, the entry's source directory.
const ENTRY_DIR: &str = "examples/ui";
/// The entry document within it.
const ENTRY: &str = "dynamic_view.bsx";
/// The seed, as the entry names it.
const TODOS: &str = "dynamic_view/todos.json";
/// The schema-only document the rows name as their item.
const ITEM: &str = "dynamic_view/TodoItem.bsx";
/// What a store must hold: the entry, its two documents and the document
/// shell; the browser's also the wasm runtime its page boots.
const SEEDED: &[&str] = &[ENTRY, TODOS, ITEM, "templates/TodoShell.bsx"];
/// The runtimes a browser's page boots, the tab's and its service worker's,
/// as `just build-wasm-ui build-wasm-sw` builds them into the example.
const RUNTIME: &[&str] = &[
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
	"runtime/beet-sw/browser/main.wasm",
	"runtime/beet-sw/browser/main.js",
];

/// The todo list booted into a terminal tall enough that no case scrolls.
async fn terminal() -> TuiHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	TuiHost::boot(BlobStore::new(store), ENTRY, UVec2::new(120, 260)).await
}

/// As the terminal, on pixels.
async fn pixels() -> PixelHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	PixelHost::boot(BlobStore::new(store), ENTRY, UVec2::new(1200, 2600)).await
}

/// The todo list served and its page opened, the runtime booting at once and
/// adopting the served page untouched.
async fn browser() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	let store = ExampleStore::seeded(ENTRY_DIR, &paths).await;
	let mut host = BrowserHost::serve(store, ENTRY, "").await;
	host.load("/").await;
	host.painted_clean("/").await;
	host
}

/// The `row`th todo's label, read out of the seed.
///
/// Every needle a case aims at is derived from this rather than written down,
/// so an author's edit of the seed changes no case.
async fn seeded_label(host: &impl SurfaceHost, row: usize) -> String {
	host.stored(TODOS)
		.await
		.value
		.read_field(&[FieldSegment::index(row), "label".into()])
		.unwrap()
}

/// The todo list boots: the seed is read out of the store, the row schema
/// out of the document of fields beside it, and the view generated from the pair
/// paints a column per field and a row per todo.
async fn boots_and_paints_the_rows(mut host: impl SurfaceHost) {
	let (first, second) =
		(seeded_label(&host, 0).await, seeded_label(&host, 1).await);
	host.wait_for(&first).await;
	// the columns are the row schema's own fields, named by nothing in the
	// entry (read back humanised, since a key is an identifier and a header
	// is not)
	host.wait_for("Label").await;
	host.wait_for("Done").await;
	host.wait_for(&second).await;
	host.close().await;
}

/// Editing a row through the generated form reaches the view bound to the
/// same field, and a reload reads it back: the edit is the user's, a record
/// laid over the seed in the user's repo, and the seed is left as it
/// was on either surface.
async fn an_edit_reaches_the_view_and_survives_a_reload<H: SurfaceHost>(
	mut host: H,
) {
	let seeded = host.stored(TODOS).await.value;
	let label = seeded_label(&host, 0).await;
	let edited = format!("{label} and eggs");
	host.wait_for(&label).await;
	host.click_control(&label).await;
	host.type_text(" and eggs").await;
	// the read-only view is bound to the same field, so it reflows
	host.wait_for(&edited).await;
	host.reload().await;
	host.wait_for(&edited).await;
	host.stored(TODOS).await.value.xpect_eq(seeded);
	host.close().await;
}

/// A row's control keeps its focus and caret while an append lands beside it
/// from outside the form (the add button activated by script, which moves no
/// focus): the rows are reconciled by key, so only the new row is built and
/// the one being typed into is the same element before and after.
async fn an_append_leaves_a_focused_control_alone<H: SurfaceHost>(mut host: H) {
	let label = seeded_label(&host, 0).await;
	host.wait_for(&label).await;
	host.click_control(&label).await;
	host.type_text(" and").await;
	// a terminal paints the caret after the typed text, in the focused
	// control alone
	let typed = format!("{label} and\u{258f}");
	if H::KIND == SurfaceKind::Terminal {
		host.wait_for(&typed).await;
	}
	let control = host.focused().await;
	let rows = host.count_tag("tr").await;

	host.activate("Add item").await;
	host.wait_for_tags("tr", rows + 1).await;
	// the control is the same element, still focused, its caret untouched
	host.focused().await.xpect_eq(control);
	if H::KIND == SurfaceKind::Terminal {
		host.shows(&typed).await.xpect_true();
	}
	// ...so typing carries on where it left off: the view's cell reads the
	// whole label, and a terminal's caret still trails the text
	host.type_text(" eggs").await;
	host.wait_for(&format!("{label} and eggs")).await;
	if H::KIND == SurfaceKind::Terminal {
		host.wait_for("eggs\u{258f}").await;
	}
	host.close().await;
}

/// Clicking the add button follows the normal focus rules: the click blurs
/// the control and focuses the button, and the button survives the append it
/// caused, so pressing Enter appends again with nothing re-focused.
async fn the_add_button_survives_its_own_append<H: SurfaceHost>(mut host: H) {
	let label = seeded_label(&host, 0).await;
	host.wait_for(&label).await;
	host.click_control(&label).await;
	let control = host.focused().await;
	let rows = host.count_tag("tr").await;

	host.click_text("Add item").await;
	host.wait_for_tags("tr", rows + 1).await;
	let button = host.focused().await;
	button.xpect_not_eq(control);
	if H::KIND == SurfaceKind::Browser {
		format!("{button:?}").xpect_contains("Add item");
	}

	// Enter activates the focused button: the same one, still focused
	host.press(Key::Enter).await;
	host.wait_for_tags("tr", rows + 2).await;
	host.focused().await.xpect_eq(button);
	host.close().await;
}

/// A click takes the focus where it lands and `Tab` moves on from there, on
/// every surface through the same controls in the same order: from the first
/// row's label past its box to the button that removes the row.
async fn tab_moves_on_from_a_click(mut host: impl SurfaceHost) {
	let (first, second) =
		(seeded_label(&host, 0).await, seeded_label(&host, 1).await);
	host.wait_for(&first).await;
	host.click_control(&first).await;
	let clicked = host.focused().await;
	host.press(Key::Tab).await;
	(host.focused().await == clicked).xpect_false();
	host.press(Key::Tab).await;
	host.press(Key::Enter).await;
	host.wait_for_absence(&first).await;
	host.shows(&second).await.xpect_true();
	host.close().await;
}

/// The row schema is a scene like any other: the page's edit button opens
/// the scene editor on it, its fields the rows of the editor's tree.
async fn the_row_schema_opens_in_the_editor(mut host: impl SurfaceHost) {
	let label = seeded_label(&host, 0).await;
	host.wait_for(&label).await;
	// the editor is no part of the page
	host.shows("Add component").await.xpect_false();
	host.click_text("Edit the row schema").await;
	host.wait_for("StringField").await;
	host.wait_for("BoolField").await;
	host.close().await;
}

/// The acceptance loop: in the scene editor, add a child to the row schema's
/// root, make it a `BoolField` and name it, and back on the page the table
/// has an extra column and the form an extra control, both generated from
/// the schema that just changed and neither because anything here knows what
/// a todo is. Every field holds a value, so the rows are left as they were
/// and read the new field's zero, and a reload shows the column still.
async fn adding_a_field_grows_the_table_and_survives_a_reload<
	H: SurfaceHost,
>(
	mut host: H,
) {
	// the seeded rows, so the survival assertion below says "unchanged"
	// rather than restating the seed
	let rows = host.stored(TODOS).await.value;
	let (first, second) =
		(seeded_label(&host, 0).await, seeded_label(&host, 1).await);
	host.wait_for(&first).await;
	host.click_text("Edit the row schema").await;
	host.wait_for("BoolField").await;

	// a child of the root is a top-level field, selected as it lands
	host.click_text("#0").await;
	host.wait_for("Add child").await;
	host.click_text("Add child").await;
	host.wait_for("Add component").await;
	host.choose_of("Component", "BoolField").await;
	host.click_text("Add component").await;
	// unnamed among named fields it does not fold, an edit written all the
	// same until the name lands
	host.wait_for("Name").await;
	host.click_control_of("Name", 0).await;
	host.type_text("difficult").await;
	host.press(Key::Tab).await;

	// back on the page, the header is the key made readable
	host.back().await;
	host.wait_for("Difficult").await;
	// ...and every row survived it, untouched in the store
	host.wait_for(&first).await;
	host.wait_for(&second).await;
	host.stored(TODOS).await.value.xpect_eq(rows);
	host.reload().await;
	host.wait_for("Difficult").await;
	host.allow_faults("so the package keeps the meta its source compiles to");
	host.close().await;
}

/// ...and shrink it: removing a field of the row schema in the scene editor
/// takes its column and its control with it, one document edited, while the
/// rows, each still holding the key in the store, read on through a reload.
async fn removing_a_field_shrinks_the_table_and_the_rows_still_read<
	H: SurfaceHost,
>(
	mut host: H,
) {
	let rows = host.stored(TODOS).await.value;
	let (first, second) =
		(seeded_label(&host, 0).await, seeded_label(&host, 1).await);
	host.wait_for(&first).await;
	host.wait_for("Done").await;
	host.click_text("Edit the row schema").await;
	// its row in the tree, since the component picker names every component
	host.wait_for("/BoolField.").await;

	host.click_text("/BoolField.").await;
	host.wait_for("Add child").await;
	host.click_text("Remove").await;
	host.wait_for_absence("/BoolField.").await;

	// back on the page the column is gone and every row reads
	host.back().await;
	host.wait_for(&first).await;
	host.wait_for(&second).await;
	host.wait_for_absence("Done").await;
	host.reload().await;
	host.wait_for(&first).await;
	host.wait_for(&second).await;
	host.wait_for_absence("Done").await;
	// the seed is the author's, its rows holding the key still, as a tab warns
	host.stored(TODOS).await.value.xpect_eq(rows);
	host.allow_faults(".done`, which its schema does not declare");
	host.close().await;
}

on_every_surface!(
	boots_and_paints_the_rows,
	an_edit_reaches_the_view_and_survives_a_reload,
	an_append_leaves_a_focused_control_alone,
	the_add_button_survives_its_own_append,
	tab_moves_on_from_a_click,
	the_row_schema_opens_in_the_editor,
	adding_a_field_grows_the_table_and_survives_a_reload,
	removing_a_field_shrinks_the_table_and_the_rows_still_read,
);
