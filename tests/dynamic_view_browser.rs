//! The browser acceptance suite for the on-disk `examples/ui/dynamic_view.bsx`
//! todo app, the twin of `dynamic_view_tui.rs` case for case: the served page
//! boots the wasm `beet` binary on the same entry it was rendered by, adopting
//! the served page untouched, and every control edits its documents in the
//! tab, each edit written into the browser's own store and read back in front
//! of the published one by a full reload.
//!
//! Each case is a terminal case's twin, the mapping recorded in the editor
//! report's suites table (`.agents/reports/editor.md`).
//!
//! Needs the wasm runtime and a browser on PATH:
//!
//! ```sh
//! just test-dynamic-view-browser   # builds beet-ui.wasm, then runs this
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
const ENTRY: &str = "dynamic_view.bsx";
/// The data document, as the entry names it.
const TODOS: &str = "dynamic_view/todos.json";
/// What the entry's store must hold: the entry, its two documents, the
/// document shell, and the wasm runtime its page boots.
const SEEDED: &[&str] = &[
	ENTRY,
	TODOS,
	"dynamic_view/schema.json",
	"templates/TodoShell.bsx",
	"wasm/beet-ui.wasm",
	"wasm/beet-ui.js",
];

/// The served app in a driven tab, booted and adopted.
struct TodoHost(BrowserHost);

impl Deref for TodoHost {
	type Target = BrowserHost;
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl DerefMut for TodoHost {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

impl TodoHost {
	/// Serve the example and open the page, the runtime booting at once and
	/// adopting the served page untouched.
	async fn new() -> Self {
		let store = BrowserHost::seeded_store(ENTRY_DIR, SEEDED).await;
		let mut host = Self(BrowserHost::serve(store, ENTRY, "").await);
		host.goto("/").await;
		host.painted_clean("/").await;
		host
	}

	/// The `row`th todo's label, read out of the published document, so a
	/// needle never restates the example's living state.
	async fn seeded_label(&self, row: usize) -> String {
		Document::new(self.stored(TODOS).await.value)
			.get_field(&[FieldSegment::index(row), "label".into()])
			.unwrap()
	}

	/// How many rows the view's table shows.
	async fn row_count(&self) -> usize {
		self.evaluate_value(
			"document.querySelectorAll('table tbody tr').length",
		)
		.await
		.unwrap()
		.as_u64()
		.unwrap() as usize
	}

	/// The form's label control of the `row`th todo.
	async fn label_control(&self, row: usize) -> WebElement {
		self.find_all("form input[type=\"text\"]")
			.await
			.into_iter()
			.nth(row)
			.expect("no label control")
	}

	/// The name of the focused element, or its text where it has none.
	async fn focused(&self) -> String {
		self.evaluate_value(
			"document.activeElement.name || document.activeElement.textContent",
		)
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
	}

	/// Close the tab and the served app.
	async fn kill(self) { self.0.kill().await }

	/// Wait until the view shows `rows` rows.
	async fn rows_become(&self, rows: usize) {
		poll_ext::poll_async(async || match self.row_count().await == rows {
			true => Ok(ControlFlow::Break(())),
			false => Ok(ControlFlow::Continue(())),
		})
		.await
		.unwrap_or_else(|err| {
			panic!("the view never showed {rows} rows: {err}")
		});
	}
}

/// The app boots: the data document is read through the published store, the
/// row schema beside it, and the view paints a column per field and a row per
/// todo, the world adopting the served page untouched.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn boots_and_paints_the_rows() {
	let host = TodoHost::new().await;
	let (first, second) =
		(host.seeded_label(0).await, host.seeded_label(1).await);
	host.find_text("Label").await;
	host.find_text("Done").await;
	host.find_text(&first).await;
	host.find_text(&second).await;
	host.kill().await;
}

/// Editing a row through the generated form reaches the view bound to the
/// same field, and the browser's own store: a full reload reads the edit back
/// in front of the published document, which the server still holds as it was.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn an_edit_reaches_the_view_and_survives_a_reload() {
	let mut host = TodoHost::new().await;
	let label = host.seeded_label(0).await;
	let edited = format!("{label} and eggs");
	host.label_control(0)
		.await
		.type_text(" and eggs")
		.await
		.unwrap();
	host.find("table").await.xpect_contains_text(&edited).await;
	// a full reload: the world boots from the browser's store first
	host.goto("/").await;
	host.painted("/").await;
	host.find("table").await.xpect_contains_text(&edited).await;
	host.seeded_label(0).await.xpect_eq(label);
	host.kill().await;
}

/// A row's control keeps its focus and caret while an append lands beside it
/// from outside the control (the add button pressed by script, which moves no
/// focus): the rows reconcile by key, so the one being typed into is the
/// same element before and after.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn an_append_leaves_a_focused_control_alone() {
	let host = TodoHost::new().await;
	let control = host.label_control(0).await;
	control.type_text(" and").await.unwrap();
	let focused = host.focused().await;
	let rows = host.row_count().await;
	host.evaluate(
		"[...document.querySelectorAll('button')].find((button) => button.textContent.includes('Add item')).click()",
	)
	.await
	.unwrap();
	host.rows_become(rows + 1).await;
	host.focused().await.xpect_eq(focused);
	control.type_text(" eggs").await.unwrap();
	let label = host.seeded_label(0).await;
	host.find("table")
		.await
		.xpect_contains_text(&format!("{label} and eggs"))
		.await;
	host.kill().await;
}

/// Clicking the add button focuses it and appends, and the button survives
/// the append it caused: Enter on it appends again, the focus unmoved.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn the_add_button_survives_its_own_append() {
	let host = TodoHost::new().await;
	let rows = host.row_count().await;
	host.click_text("Add item").await.unwrap();
	host.rows_become(rows + 1).await;
	let button = host.focused().await;
	button.as_str().xpect_contains("Add item");
	host.press(Key::Enter).await.unwrap();
	host.rows_become(rows + 2).await;
	host.focused().await.xpect_eq(button);
	host.kill().await;
}

/// Edit mode is opt-in: the schema editor ships with the app but stays behind
/// a closed disclosure until something opens it.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn edit_mode_is_opt_in() {
	let host = TodoHost::new().await;
	host.xpect_no_selector("details[open]").await;
	host.click_text("Edit schema").await.unwrap();
	host.find_text("Add to Fields").await;
	host.find_text("StructSchema").await;
	host.kill().await;
}

/// The acceptance loop in the tab: open edit mode, add a bool field to the
/// row schema, and the table grows a column, both documents written into the
/// browser's store, so a full reload shows the column still.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "smoketest: needs `just build-wasm-ui` + chromedriver"]
async fn adding_a_field_grows_the_table_and_survives_a_reload() {
	let mut host = TodoHost::new().await;
	let first = host.seeded_label(0).await;
	host.click_text("Edit schema").await.unwrap();
	host.click_text("Add to Fields").await.unwrap();
	// the appended field's key control, the last field's; a key lands on blur
	let key = poll_ext::poll_async(async || {
		Ok(
			match host
				.page
				.try_find_all("details input[name$='.key']")
				.await?
			{
				keys if keys.len() == 3 => ControlFlow::Break(keys[2].clone()),
				_ => ControlFlow::Continue(()),
			},
		)
	})
	.await
	.unwrap();
	key.type_text("is_really_difficult").await.unwrap();
	host.press(Key::Tab).await.unwrap();
	// typed through the variant select the meta-schema generated: the last
	// field's, the one just appended
	let selects = host.find_all("details select").await;
	selects.last().unwrap().type_ahead("Bool").await.unwrap();
	host.find_text("Is really difficult").await;
	host.find_text(&first).await;
	host.goto("/").await;
	host.painted("/").await;
	host.find_text("Is really difficult").await;
	host.kill().await;
}
