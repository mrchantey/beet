//! The acceptance suite for the on-disk `examples/ui/dynamic_view.bsx` todo
//! app, every case written once and run on both surfaces: booted into an
//! in-process terminal and driven with terminal bytes, and served as the
//! binary serves it to a real tab, whose page boots the wasm `beet` binary on
//! the same entry and adopts the served page untouched.
//!
//! This is the embodiment gate. Every piece the app is made of is unit-tested
//! in its own crate; what only this suite can show is that an *authored*
//! entry assembles them: a schema document and a data document read out of a
//! store, a view and a form generated from what those documents declare, and
//! edit mode evolving the schema and the rows together.
//!
//! The store is an in-memory copy of the example ([`ExampleStore`]). A
//! terminal runs over it, so its edits write it; a browser writes its own
//! store in front of it, and a reload proves an edit through it.
//!
//! ```sh
//! cargo test --test dynamic_view --features "router style json fs http_server tui tui_server scene testing webdriver compile"
//! just test-dynamic-view-browser   # the browser half too, building beet-ui.wasm and beet-sw.wasm first
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::keyboard::Key;

/// The example's directory, the entry's source directory.
const ENTRY_DIR: &str = "examples/ui";
/// The entry document within it.
const ENTRY: &str = "dynamic_view.bsx";
/// The data document, as the entry names it.
const TODOS: &str = "dynamic_view/todos.json";
/// The schema document, as the entry names it.
const SCHEMA: &str = "dynamic_view/schema.json";
/// What a store must hold: the entry, its two documents and the document
/// shell; the browser's also the wasm runtime its page boots.
const SEEDED: &[&str] = &[ENTRY, TODOS, SCHEMA, "templates/TodoShell.bsx"];
/// The runtimes a browser's page boots, the tab's and its service worker's,
/// as `just build-wasm-ui build-wasm-sw` builds them into the example.
const RUNTIME: &[&str] = &[
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
	"runtime/beet-sw/browser/main.wasm",
	"runtime/beet-sw/browser/main.js",
];

/// The app booted into a terminal tall enough that no case scrolls.
async fn terminal() -> TuiHost {
	let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
	TuiHost::boot(store, ENTRY, UVec2::new(120, 260)).await
}

/// The app served and its page opened, the runtime booting at once and
/// adopting the served page untouched.
async fn browser() -> BrowserHost {
	let paths = [SEEDED, RUNTIME].concat();
	let store = ExampleStore::seeded(ENTRY_DIR, &paths).await;
	let mut host = BrowserHost::serve(store, ENTRY, "").await;
	host.load("/").await;
	host.painted_clean("/").await;
	host
}

/// The `row`th todo's label, read out of the published document.
///
/// Every needle a case aims at is derived from this rather than written down,
/// because the two JSON documents are the example's living state: running the
/// example rewrites them, so an assertion naming "buy milk" fails on any tree
/// where someone has used the app.
async fn seeded_label(host: &impl SurfaceHost, row: usize) -> String {
	Document::new(host.stored(TODOS).await.value)
		.get_field(&[FieldSegment::index(row), "label".into()])
		.unwrap()
}

/// The app boots: the data document is read out of the store, the row schema
/// out of the schema document beside it, and the view generated from the pair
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
/// same field and the store the surface writes, and a reload reads it back:
/// a terminal writes the published document, a browser its own store in
/// front of it, the published one left as it was.
async fn an_edit_reaches_the_view_and_survives_a_reload<H: SurfaceHost>(
	mut host: H,
) {
	// what the document held before the edit, so every assertion below
	// states what the edit changed rather than restating the living document
	let mut expected = Document::new(host.stored(TODOS).await.value);
	let label = seeded_label(&host, 0).await;
	let edited = format!("{label} and eggs");
	host.wait_for(&label).await;
	host.click_control(&label).await;
	host.type_text(" and eggs").await;
	// the read-only view is bound to the same field, so it reflows
	host.wait_for(&edited).await;
	if H::KIND == SurfaceKind::Terminal {
		*expected
			.get_field_mut(&[FieldSegment::index(0), "label".into()])
			.unwrap() = Value::new(edited.clone());
	}
	host.stored(TODOS).await.value.xpect_eq(expected.0);
	host.reload().await;
	host.wait_for(&edited).await;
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

/// Edit mode is opt-in: the schema editor ships with the app but stays behind
/// a closed disclosure until something opens it.
async fn edit_mode_is_opt_in(mut host: impl SurfaceHost) {
	let label = seeded_label(&host, 0).await;
	host.wait_for(&label).await;
	// closed: the meta-schema form's own controls are not on the page
	host.shows("Add to Fields").await.xpect_false();
	host.click_text("Edit schema").await;
	// open: the meta-schema form is
	host.wait_for("Add to Fields").await;
	host.wait_for("StructSchema").await;
	host.close().await;
}

/// The acceptance loop: open edit mode, add a bool field to the *row schema*,
/// and the table has an extra column and the form an extra control, both
/// because they are generated from the schema that just changed, and neither
/// because anything here knows what a todo is. Each edit is its own commit,
/// the key landing when its control is left and the kind as it is picked,
/// and a reload shows the column still.
async fn adding_a_field_grows_the_table_and_survives_a_reload<
	H: SurfaceHost,
>(
	mut host: H,
) {
	// the living rows, so the survival assertion below says "unchanged"
	// rather than restating a document the example rewrites
	let rows = host.stored(TODOS).await.value;
	let (first, second) =
		(seeded_label(&host, 0).await, seeded_label(&host, 1).await);
	host.wait_for(&first).await;
	host.click_text("Edit schema").await;
	host.wait_for("Add to Fields").await;

	// each collection's add button names it, so the row schema's `fields`
	// list is addressed by name; it appends the field schema's own zero, an
	// optional `Any` field the rows already satisfy, so the commit accepts it
	host.click_text("Add to Fields").await;
	// name the field in the control the appended row generated, the third
	// `Key`; a key lands on blur, so the column is not there while typed...
	host.click_control_of("Key", 2).await;
	host.type_text("is_really_difficult").await;
	host.shows("Is really difficult").await.xpect_false();
	// ...and type it through the variant select the meta-schema's own enum
	// generated: reaching for the select is the blur that lands the key, and
	// the pick lands as it is made
	host.choose("Any", "Bool").await;

	// the header is the key made readable, a different string from the one
	// still in the `key` control, so it is evidence the column exists...
	host.wait_for("Is really difficult").await;
	// ...and every row survived it, bound a frame after the layout
	host.wait_for(&first).await;
	host.wait_for(&second).await;

	if H::KIND == SurfaceKind::Terminal {
		// the commit is transactional across the pair, and both halves
		// persisted
		host.stored(SCHEMA)
			.await
			.to_schema()
			.unwrap()
			.get_field_schema(&FieldPath::new(["is_really_difficult"]))
			.unwrap()
			.into_owned()
			.xpect_eq(ValueSchema::Bool(default()));
		// an optional field needs no backfill, so the commit leaves every row
		// as it was; the form generated from the new schema then rests each
		// row's new checkbox at `false`, the boolean an untouched box is
		let mut stored = host.stored(TODOS).await.value;
		for row in stored.as_list_mut().unwrap() {
			if let Some(rested) =
				row.as_map_mut().unwrap().remove("is_really_difficult")
			{
				rested.xpect_eq(Value::Bool(false));
			}
		}
		stored.xpect_eq(rows);
	}
	host.reload().await;
	host.wait_for("Is really difficult").await;
	host.close().await;
}

on_every_surface!(
	boots_and_paints_the_rows,
	an_edit_reaches_the_view_and_survives_a_reload,
	an_append_leaves_a_focused_control_alone,
	the_add_button_survives_its_own_append,
	edit_mode_is_opt_in,
	adding_a_field_grows_the_table_and_survives_a_reload,
);
